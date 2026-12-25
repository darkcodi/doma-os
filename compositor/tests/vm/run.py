#!/usr/bin/env python3
"""Runs tests/drm.rs on real display drivers, in a small virtual machine without a disk.

    cargo test -p doma-compositor --test drm --no-run     # prints the path of the program
    compositor/tests/vm/run.py target/debug/deps/drm-… [name of a test]

The machine has this computer's kernel, reads /usr from it and nothing else, and has no network. Its displays belong to
virtio-gpu, and vkms adds more. It needs QEMU and /dev/kvm, and no rights: nothing here touches this computer's own displays or
devices. A test in the machine can ask QEMU for something, such as a picture of the display or a key press, by writing a file.
The Nix VM test does the same with its own driver.
"""

import argparse
import itertools
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time

MODULES = ["virtio_pci", "9p", "9pnet_virtio"]
# The first one is number 0. The rules for devices name them.
GROUPS = ["root", "tty", "input", "video", "render", "kvm", "audio", "disk", "cdrom", "dialout", "tape", "lp", "users"]
TOOLS = ["bash", "ln", "mount", "mkdir", "modprobe", "switch_root"]

FIRST = """#!/usr/bin/bash
export PATH=/usr/bin:/usr/sbin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
modprobe -a virtio_pci 9pnet_virtio 9p
mount -t tmpfs root /new
mkdir -p /new/{usr,nix,work,out,proc,sys,dev,run,tmp,etc,var,root,home}
for name in bin lib lib64 sbin; do ln -s usr/$name /new/$name; done
options=trans=virtio,version=9p2000.L,msize=262144,cache=loose
mount -t 9p -o $options,ro usr /new/usr
mount -t 9p -o $options,ro work /new/work
[ -n "$HAS_NIX" ] && mount -t 9p -o $options,ro nix /new/nix
mount -t 9p -o trans=virtio,version=9p2000.L,msize=262144,cache=none out /new/out
exec switch_root /new /usr/bin/bash /work/second
"""

SECOND = """#!/usr/bin/bash
export PATH=/usr/bin:/usr/sbin HOME=/root LANG=C.UTF-8
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
mkdir -p /dev/pts /dev/shm; mount -t devpts pts /dev/pts; mount -t tmpfs shm /dev/shm
mount -t configfs config /sys/kernel/config; mount -t debugfs debug /sys/kernel/debug
cp /work/etc/* /etc/
mkdir -p /run/user/0 /run/udev; chmod 700 /run/user/0
export XDG_RUNTIME_DIR=/run/user/0
modprobe -a virtio_gpu virtio_input evdev uinput vkms 2>/dev/null
/usr/lib/systemd/systemd-udevd --daemon
udevadm trigger --action=add; udevadm settle --timeout=20
chvt 1 2>/dev/null
SEATD=$(ls -d /nix/store/*seatd*/bin/seatd /usr/bin/seatd /usr/sbin/seatd 2>/dev/null | head -1)
if [ -n "$SEATD" ]; then "$SEATD" -g root -l error & sleep 0.3; export LIBSEAT_BACKEND=seatd; else export LIBSEAT_BACKEND=noop; fi
export DOMA_TEST_DISPLAYS=yes RUST_BACKTRACE=1
cd /tmp
# Each test has a process of its own, so that one that hangs or crashes leaves the displays to the next one.
code=0
for test in $(/work/program --list --ignored 2>/dev/null | sed -n 's/: test$//p' | grep -e "$(cat /work/arguments)"); do
  timeout -k 5 90 /work/program --ignored --exact --nocapture "$test" >> /out/words 2>&1 || code=1
done
echo $code > /out/code
sync
echo o > /proc/sysrq-trigger
sleep 60
"""


def libraries(program):
    words = subprocess.run(["ldd", program], capture_output=True, text=True).stdout.split()
    return {word for word in words if word.startswith("/")}


def first_disk(folder, kernel, has_nix):
    """What the machine starts with: just enough to reach the shared folders."""
    root = os.path.join(folder, "first")
    for name in ["proc", "sys", "dev", "run", "new", "usr/bin", "usr/sbin", "usr/lib64", "tmp"]:
        os.makedirs(os.path.join(root, name))
    os.symlink("usr/lib64", os.path.join(root, "lib64"))
    os.symlink("usr/lib", os.path.join(root, "lib"))
    found = set()
    for tool in TOOLS:
        path = shutil.which(tool, path="/usr/bin:/usr/sbin")
        target = os.path.join(root, "usr/bin", tool)
        shutil.copy(os.path.realpath(path), target)
        # Not the rights of its owner, who would be nobody there.
        os.chmod(target, 0o755)
        found |= libraries(path)
    for library in found:
        shutil.copy(os.path.realpath(library), os.path.join(root, "usr/lib64", os.path.basename(library)))
    modules = f"usr/lib/modules/{kernel}"
    os.makedirs(os.path.join(root, modules))
    for name in os.listdir("/" + modules):
        if name.startswith("modules."):
            shutil.copy(os.path.join("/", modules, name), os.path.join(root, modules, name))
    for module in MODULES:
        listed = subprocess.run(
            ["modprobe", "-S", kernel, "--show-depends", module], capture_output=True, text=True, check=True
        ).stdout
        for line in listed.splitlines():
            if line.startswith("insmod "):
                path = os.path.realpath(line.split()[1])
                target = os.path.join(root, path.lstrip("/"))
                os.makedirs(os.path.dirname(target), exist_ok=True)
                shutil.copy(path, target)
    init = os.path.join(root, "init")
    with open(init, "w") as file:
        file.write(FIRST.replace("$HAS_NIX", "yes" if has_nix else ""))
    os.chmod(init, 0o755)
    names = subprocess.run(["find", ".", "-print0"], cwd=root, capture_output=True, check=True).stdout
    disk = os.path.join(folder, "first.cpio")
    with open(disk, "wb") as file:
        subprocess.run(["cpio", "-0", "-o", "-H", "newc", "-R", "0:0", "--quiet"], cwd=root, input=names, stdout=file, check=True)
    return disk


class Monitor:
    """Speaks to QEMU."""

    def __init__(self, path):
        self.socket = socket.socket(socket.AF_UNIX)
        for _ in range(200):
            try:
                self.socket.connect(path)
                break
            except OSError:
                time.sleep(0.05)
        self.lines = self.socket.makefile("r")
        self.lines.readline()
        self.ask({"execute": "qmp_capabilities"})

    def ask(self, request):
        self.socket.sendall(json.dumps(request).encode() + b"\n")
        for line in self.lines:
            answer = json.loads(line)
            if "return" in answer or "error" in answer:
                return answer
        return {"error": "the machine is off"}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("program")
    parser.add_argument("name", nargs="?", default="", help="only tests with this in their name")
    parser.add_argument("--seatd", help="a folder with nix/store/…-seatd, for changing consoles")
    parser.add_argument("--cards", type=int, default=1, help="how many graphics cards")
    parser.add_argument("--device", default="virtio-gpu-pci,xres=1280,yres=800", help="what kind they are")
    parser.add_argument("--keep", help="where to leave what came out")
    parser.add_argument("--time", type=int, default=300, help="seconds until it is stopped")
    options = parser.parse_args()

    kernel = os.uname().release
    folder = tempfile.mkdtemp(prefix="doma-vm-")
    out = options.keep or os.path.join(folder, "out")
    work = os.path.join(folder, "work")
    os.makedirs(out, exist_ok=True)
    os.makedirs(os.path.join(work, "etc"))
    for name in os.listdir(out):
        os.remove(os.path.join(out, name))
    shutil.copy(options.program, os.path.join(work, "program"))
    for name, content in {
        "second": SECOND,
        "arguments": options.name,
        "etc/passwd": "root:x:0:0:root:/root:/bin/bash\n",
        "etc/group": "".join(f"{name}:x:{number}:\n" for number, name in enumerate(GROUPS)),
    }.items():
        with open(os.path.join(work, name), "w") as file:
            file.write(content)
    for name in ["/etc/ld.so.cache", "/etc/udev/hwdb.bin"]:
        if os.path.exists(name):
            shutil.copy(name, os.path.join(work, "etc", os.path.basename(name)))

    ports = itertools.count(1)

    def plug(device):
        # A device in a port of its own can say that it remembers everything while the machine sleeps. The drivers of the
        # shared folders and of the display would otherwise come back to a device that knows nothing any more.
        number = next(ports)
        keeps = ",x-pcie-pm-no-soft-reset=on" if device.startswith("virtio-") else ""
        port = f"pcie-root-port,id=port{number},chassis={number},slot={number}"
        return ["-device", port, "-device", f"{device},bus=port{number}{keeps}"]

    def share(tag, path, readonly=True):
        flags = ",readonly=on" if readonly else ""
        folder = f"local,id={tag},path={path},security_model=none,multidevs=remap{flags}"
        return ["-fsdev", folder, *plug(f"virtio-9p-pci,fsdev={tag},mount_tag={tag}")]

    monitor = os.path.join(folder, "monitor")
    command = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-m", "1536", "-smp", "2", "-nodefaults", "-no-reboot"]
    command += ["-machine", "q35", "-display", "none", "-vga", "none", "-nic", "none", "-no-user-config"]
    command += ["-kernel", f"/lib/modules/{kernel}/vmlinuz", "-initrd", first_disk(folder, kernel, bool(options.seatd))]
    command += ["-append", "console=ttyS0 quiet selinux=0 audit=0 panic=-1 vkms.create_default_dev=0"]
    command += ["-serial", "file:" + os.path.join(out, "console"), "-qmp", f"unix:{monitor},server=on,wait=off"]
    for card in range(options.cards):
        command += plug(f"{options.device},id=card{card}")
    command += plug("virtio-keyboard-pci") + plug("virtio-mouse-pci")
    command += share("usr", "/usr") + share("work", work) + share("out", out, readonly=False)
    if options.seatd:
        command += share("nix", os.path.join(options.seatd, "nix"))

    machine = subprocess.Popen(command)
    try:
        speak = Monitor(monitor)
        end = time.monotonic() + options.time
        # The machine asks by files, because it has no other way to its host.
        while machine.poll() is None and time.monotonic() < end:
            for name in sorted(os.listdir(out)):
                if not name.startswith("ask-") or name.endswith(".new"):
                    continue
                path = os.path.join(out, name)
                with open(path) as file:
                    request = json.load(file)
                arguments = request.get("arguments", {})
                if "filename" in arguments:
                    arguments["filename"] = os.path.join(out, os.path.basename(arguments["filename"]))
                answer = speak.ask(request)
                os.remove(path)
                reply = os.path.join(out, name.replace("ask-", "answer-"))
                with open(reply + ".new", "w") as file:
                    json.dump(answer, file)
                os.rename(reply + ".new", reply)
            time.sleep(0.01)
    finally:
        machine.kill()
        machine.wait()
    words = os.path.join(out, "words")
    code = os.path.join(out, "code")
    if not os.path.exists(code):
        print(open(os.path.join(out, "console"), errors="replace").read()[-6000:])
        print("The machine didn't get to the end.")
        if os.path.exists(words):
            print(open(words, errors="replace").read()[-20000:])
        sys.exit(1)
    print(open(words, errors="replace").read())
    result = int(open(code).read())
    # What came out of a failure stays for a look.
    if options.keep or result == 0:
        shutil.rmtree(folder)
    sys.exit(result)


main()
