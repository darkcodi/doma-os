#!/usr/bin/env python3
"""Runs the adapters with the real services, in a small virtual machine without a disk.

    cargo test -p doma-platform --no-run     # prints the paths of the two programs
    crates/platform/tests/vm/run.py target/debug/deps/real-… target/debug/deps/contract-… [name of a test]

The machine has this computer's kernel and reads /usr from it, and nothing else. In there are systemd, logind, polkit,
NetworkManager, UDisks, UPower and BlueZ of this computer, started anew, and one person who has signed in. Its network ends at
QEMU. USB drives are files that QEMU plugs in and pulls out when a test asks for it. It needs QEMU and /dev/kvm, and no rights:
nothing here touches this computer's own services, networks or drives.

Wi-Fi needs the kernel's module mac80211_hwsim, which makes radios out of nothing. Fedora has it in the package
kernel-modules-internal, which nobody has installed: take the file out of the package and name it with --hwsim. Without it, the
tests about Wi-Fi are left out.

Bluetooth needs BlueZ's own emulator for controllers, btvirt, which no distribution packages. It is in BlueZ's source, in the
folder emulator, and is built with ./configure --enable-testing. Name it with --btvirt, or the test about Bluetooth is left out.
"""

import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time

TOOLS = ["bash", "chmod", "cp", "ln", "mkdir", "modprobe", "mount", "switch_root"]
MODULES = ["virtio_pci", "9p", "9pnet_virtio"]

FIRST = """#!/usr/bin/bash
export PATH=/usr/bin:/usr/sbin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
modprobe -a virtio_pci 9pnet_virtio 9p
mount -t tmpfs -o mode=755 root /new
mkdir -p /new/{usr,work,out,proc,sys,dev,run,tmp,etc,var,root,home}
for name in bin lib lib64 sbin; do ln -s usr/$name /new/$name; done
options=trans=virtio,version=9p2000.L,msize=262144
mount -t 9p -o $options,cache=loose,ro usr /new/usr
mount -t 9p -o $options,cache=loose,ro work /new/work
mount -t 9p -o $options,cache=none out /new/out
cp -r /new/work/etc /new/; chmod -R go-w /new/etc
exec switch_root /new /usr/lib/systemd/systemd
"""

# What a computer has before anybody signs in: networks in the air, and an encrypted drive that somebody made elsewhere.
SETUP = """#!/usr/bin/bash
set -x
ask() { echo "$1" > /out/ask-setup.new; mv /out/ask-setup.new /out/ask-setup; until [ -e /out/answer-setup ]; do sleep .02; done; rm /out/answer-setup; }

modprobe -a usb_storage uas dm_crypt vfat hci_vhci
ask '{"execute":"device_add","arguments":{"driver":"usb-storage","drive":"locked","id":"locked","removable":true}}'
until [ -b /dev/disk/by-id/usb-*-0:0 ]; do udevadm settle; sleep .05; done
drive=$(realpath /dev/disk/by-id/usb-*-0:0)
printf 'open sesame' | cryptsetup luksFormat --batch-mode --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file - "$drive"
printf 'open sesame' | cryptsetup open --key-file - "$drive" making
mkfs.ext4 -q -L Secrets -E root_owner=1000:1000 /dev/mapper/making
cryptsetup close making
sync
ask '{"execute":"device_del","arguments":{"id":"locked"}}'
while [ -b "$drive" ]; do sleep .05; done

if [ -e /work/btvirt ]; then
  # Two computers near each other: this one, and one that plays the headphones.
  /work/btvirt -l2 > /out/btvirt 2>&1 &
  until [ -d /sys/class/bluetooth/hci1 ]; do sleep .05; done
fi

[ -e /work/hwsim.ko.xz ] || exit 0
modprobe mac80211
insmod /work/hwsim.ko.xz radios=6
udevadm settle
# The first radio belongs to this computer. The others are routers, in a place of their own.
ip netns add air
mkdir -p /run/air
router() {
  number=$1; name=$2; shift 2
  iw phy phy$number set netns name air
  { echo 'network={'; echo "ssid=\\"$name\\""; echo mode=2; echo frequency=2412
    printf '%s\\n' "$@"; echo '}'; } > /run/air/$number
  ip -n air address add 10.0.$number.1/24 dev wlan$number
  ip netns exec air wpa_supplicant -B -D nl80211 -i wlan$number -c /run/air/$number -f /out/router-$number
}
wpa3='key_mgmt=SAE proto=RSN pairwise=CCMP group=CCMP ieee80211w=2'
router 1 'Doma Home' key_mgmt=WPA-PSK proto=RSN pairwise=CCMP group=CCMP 'psk="right password"'
router 2 'Doma Guest' key_mgmt=NONE
router 3 'Doma Three' $wpa3 'psk="right password"'
router 4 'Doma Hidden' $wpa3 'psk="right password"' ignore_broadcast_ssid=1
router 5 'Doma Mute' key_mgmt=NONE
# The last one is a router that is broken: it gives nobody an address.
ip netns exec air dnsmasq --user=root --port=0 --conf-file=/dev/null --leasefile-ro --bind-dynamic --dhcp-authoritative \\
  --interface=wlan1 --interface=wlan2 --interface=wlan3 --interface=wlan4 \\
  --dhcp-range=10.0.1.10,10.0.1.50,1h --dhcp-range=10.0.2.10,10.0.2.50,1h \\
  --dhcp-range=10.0.3.10,10.0.3.50,1h --dhcp-range=10.0.4.10,10.0.4.50,1h
"""

TESTS = """#!/usr/bin/bash
export RUST_TEST_THREADS=1 DOMA_TEST_VM=yes HOME=/tmp/amber
mkdir -p $HOME
[ -e /work/hwsim.ko.xz ] && export DOMA_TEST_WIFI=yes
[ -e /work/btvirt ] && export DOMA_TEST_BLUETOOTH=yes
code=0
/work/real --ignored --nocapture --skip afterwards "$(cat /work/arguments)" || code=1
/work/contract --ignored "$(cat /work/arguments)" || code=1
# These two leave the machine without its routers.
[ -s /work/arguments ] || /work/real --ignored --nocapture afterwards || code=1
echo $code > /out/code
"""

LAST = """#!/usr/bin/bash
journalctl --no-pager -o short-monotonic > /out/journal
sync
echo o > /proc/sysrq-trigger
"""

SYSTEM = "etc/systemd/system/"
ETC = {
    "etc/passwd": "root:x:0:0:root:/root:/bin/bash\namber:x:1000:1000:Amber:/tmp/amber:/bin/bash\n",
    "etc/group": "root:x:0:\nwheel:x:10:amber\namber:x:1000:\n",
    "etc/nsswitch.conf": "passwd: files\ngroup: files\nshadow: files\nhosts: files\n",
    "etc/hostname": "doma-test\n",
    "etc/machine-id": "0123456789abcdef0123456789abcdef\n",
    "etc/locale.conf": "LANG=C.UTF-8\n",
    # Doma's own rule, from nix/modules/session.nix
    "etc/polkit-1/rules.d/10-doma.rules": 'polkit.addRule(function (action, subject) { if (subject.isInGroup("wheel")) { return polkit.Result.YES; } });\n',
    "etc/pam.d/systemd-user": "account required pam_permit.so\nsession required pam_permit.so\n",
    "etc/pam.d/doma-test": "account required pam_permit.so\nsession required pam_systemd.so class=user\n",
    "etc/NetworkManager/NetworkManager.conf": "[main]\ndhcp=internal\n[connectivity]\nenabled=false\n",
    SYSTEM + "doma-setup.service": "[Unit]\nDefaultDependencies=no\nAfter=sysinit.target systemd-udevd.service\n"
    "Before=NetworkManager.service udisks2.service bluetooth.service\n"
    "[Service]\nType=oneshot\nRemainAfterExit=yes\nKillMode=none\nExecStart=/work/setup\n",
    SYSTEM + "doma-test.service": "[Unit]\nAfter=doma-setup.service systemd-user-sessions.service systemd-logind.service\n"
    "[Service]\nUser=amber\nPAMName=doma-test\nTTYPath=/dev/tty1\nStandardInput=tty\nEnvironment=XDG_SEAT=seat0 XDG_VTNR=1 XDG_SESSION_TYPE=wayland\n"
    "StandardOutput=append:/out/words\nStandardError=append:/out/words\nExecStart=/work/tests\nExecStopPost=+/work/last\n",
    SYSTEM + "doma-test.target": "[Unit]\nRequires=basic.target systemd-user-sessions.service doma-setup.service\n"
    "Wants=systemd-logind.service NetworkManager.service udisks2.service upower.service bluetooth.service doma-test.service\n",
    SYSTEM + "wpa_supplicant.service": "[Unit]\nBefore=network.target\n"
    "[Service]\nType=dbus\nBusName=fi.w1.wpa_supplicant1\nExecStart=/usr/sbin/wpa_supplicant -u -s\n",
    SYSTEM + "bluetooth.service.d/doma.conf": "[Service]\nExecStart=\nExecStart=/usr/libexec/bluetooth/bluetoothd -d\n",
    # As NixOS does it if the profile sets the time zone, with another folder where nothing can be written.
    SYSTEM + "systemd-timedated.service.d/doma.conf": "[Service]\nEnvironment=SYSTEMD_ETC_LOCALTIME=/usr/lib/localtime\n",
}
LINKS = {
    SYSTEM + "dbus.service": "/usr/lib/systemd/system/dbus-broker.service",
    SYSTEM + "dbus-org.bluez.service": "/usr/lib/systemd/system/bluetooth.service",
    SYSTEM + "dbus-fi.w1.wpa_supplicant1.service": "wpa_supplicant.service",
    # They would write down what is there already.
    **{SYSTEM + name: "/dev/null" for name in ["ldconfig.service", "systemd-hwdb-update.service", "systemd-journal-catalog-update.service"]},
}


def write(folder, name, content):
    path = os.path.join(folder, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as file:
        file.write(content)
    os.chmod(path, 0o755 if content.startswith("#!") else 0o644)


def first_disk(folder, kernel):
    """What the machine starts with: just enough to reach the shared folders."""
    root = os.path.join(folder, "first")
    for name in ["proc", "sys", "dev", "new", "usr/bin", "usr/sbin", "usr/lib64", "tmp"]:
        os.makedirs(os.path.join(root, name))
    os.symlink("usr/lib64", os.path.join(root, "lib64"))
    os.symlink("usr/lib", os.path.join(root, "lib"))
    needed = set()
    for tool in TOOLS:
        path = shutil.which(tool, path="/usr/bin:/usr/sbin")
        target = os.path.join(root, "usr/bin", tool)
        shutil.copy(os.path.realpath(path), target)
        # Not the rights of its owner, who would be nobody there.
        os.chmod(target, 0o755)
        words = subprocess.run(["ldd", path], capture_output=True, text=True).stdout.split()
        needed |= {word for word in words if word.startswith("/")}
    for library in needed:
        shutil.copy(os.path.realpath(library), os.path.join(root, "usr/lib64", os.path.basename(library)))
    modules = f"usr/lib/modules/{kernel}"
    os.makedirs(os.path.join(root, modules))
    for name in os.listdir("/" + modules):
        if name.startswith("modules."):
            shutil.copy(os.path.join("/", modules, name), os.path.join(root, modules, name))
    for module in MODULES:
        command = ["modprobe", "-S", kernel, "--show-depends", module]
        for line in subprocess.run(command, capture_output=True, text=True, check=True).stdout.splitlines():
            if line.startswith("insmod "):
                path = os.path.realpath(line.split()[1])
                target = os.path.join(root, path.lstrip("/"))
                os.makedirs(os.path.dirname(target), exist_ok=True)
                shutil.copy(path, target)
    write(root, "init", FIRST)
    names = subprocess.run(["find", ".", "-print0"], cwd=root, capture_output=True, check=True).stdout
    disk = os.path.join(folder, "first.cpio")
    with open(disk, "wb") as file:
        subprocess.run(["cpio", "-0", "-o", "-H", "newc", "-R", "0:0", "--quiet"], cwd=root, input=names, stdout=file, check=True)
    return disk


def stick(path):
    """A USB drive as it comes from a shop: one partition with FAT, and a file on it."""
    with open(path, "wb") as file:
        file.truncate(64 << 20)
    subprocess.run(["sfdisk", "--quiet", path], input=b"label: dos\nstart=2048, type=c\n", check=True)
    subprocess.run(["mkfs.vfat", "-n", "HOLIDAY", "--offset", "2048", path, str(63 << 10)], check=True, stdout=subprocess.DEVNULL)
    letter = path + ".txt"
    with open(letter, "w") as file:
        file.write("sun and sea\n")
    subprocess.run(["mcopy", "-i", path + "@@1M", letter, "::LETTER.TXT"], check=True)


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
        try:
            self.socket.sendall(json.dumps(request).encode() + b"\n")
            for line in self.lines:
                answer = json.loads(line)
                if "return" in answer or "error" in answer:
                    return answer
        except OSError:
            pass
        return {"error": "the machine is off"}


def watch(machine, speak, out, seconds):
    """Does what the machine asks for by files, because it has no other way to its host, and wakes it when it sleeps."""
    end = time.monotonic() + seconds
    while machine.poll() is None and time.monotonic() < end:
        for name in sorted(os.listdir(out)):
            if not name.startswith("ask-") or name.endswith(".new"):
                continue
            path = os.path.join(out, name)
            with open(path) as file:
                answer = speak.ask(json.load(file))
            os.remove(path)
            reply = os.path.join(out, name.replace("ask-", "answer-"))
            with open(reply + ".new", "w") as file:
                json.dump(answer, file)
            os.rename(reply + ".new", reply)
        if speak.ask({"execute": "query-status"}).get("return", {}).get("status") == "suspended":
            speak.ask({"execute": "system_wakeup"})
        time.sleep(0.02)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("real", help="the program of tests/real.rs")
    parser.add_argument("contract", help="the program of tests/contract, for its promises about PipeWire itself")
    parser.add_argument("name", nargs="?", default="", help="only tests with this in their name")
    parser.add_argument("--hwsim", help="mac80211_hwsim.ko.xz for this computer's kernel")
    parser.add_argument("--btvirt", help="BlueZ's emulator for controllers")
    parser.add_argument("--keep", help="where to leave what came out")
    parser.add_argument("--time", type=int, default=400, help="seconds until it is stopped")
    options = parser.parse_args()

    kernel = os.uname().release
    folder = tempfile.mkdtemp(prefix="doma-vm-")
    out = options.keep or os.path.join(folder, "out")
    work = os.path.join(folder, "work")
    os.makedirs(out, exist_ok=True)
    os.chmod(out, 0o777)
    for name in os.listdir(out):
        os.remove(os.path.join(out, name))
    for name, content in {**ETC, "setup": SETUP, "tests": TESTS, "last": LAST, "arguments": options.name}.items():
        write(work, name, content)
    for name, target in LINKS.items():
        os.symlink(target, os.path.join(work, name))
    shutil.copy("/etc/ld.so.cache", os.path.join(work, "etc"))
    shutil.copy(options.real, os.path.join(work, "real"))
    shutil.copy(options.contract, os.path.join(work, "contract"))
    if options.hwsim:
        shutil.copy(options.hwsim, os.path.join(work, "hwsim.ko.xz"))
    if options.btvirt:
        shutil.copy(options.btvirt, os.path.join(work, "btvirt"))
    drives = {name: os.path.join(folder, name + ".img") for name in ["stick", "locked"]}
    stick(drives["stick"])
    with open(drives["locked"], "wb") as file:
        file.truncate(64 << 20)

    ports = iter(range(1, 20))

    def plug(device):
        # A device in a port of its own can say that it remembers everything while the machine sleeps. The drivers of the
        # shared folders would otherwise come back to a device that knows nothing any more.
        number = next(ports)
        keeps = ",x-pcie-pm-no-soft-reset=on" if device.startswith("virtio-") else ""
        return ["-device", f"pcie-root-port,id=port{number},chassis={number},slot={number}", "-device", f"{device},bus=port{number}{keeps}"]

    def share(tag, path, more=",readonly=on"):
        shared = f"local,id={tag},path={path},security_model=none,multidevs=remap{more}"
        return ["-fsdev", shared, *plug(f"virtio-9p-pci,fsdev={tag},mount_tag={tag}")]

    monitor = os.path.join(folder, "monitor")
    command = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-m", "1536", "-smp", "2", "-nodefaults", "-no-reboot"]
    command += ["-machine", "q35", "-display", "none", "-vga", "none", "-no-user-config"]
    command += ["-kernel", f"/lib/modules/{kernel}/vmlinuz", "-initrd", first_disk(folder, kernel)]
    command += ["-append", "console=ttyS0 quiet selinux=0 audit=0 panic=-1 net.ifnames=0 mem_sleep_default=deep systemd.unit=doma-test.target"]
    command += ["-serial", "file:" + os.path.join(out, "console"), "-qmp", f"unix:{monitor},server=on,wait=off"]
    command += share("usr", "/usr") + share("work", work) + share("out", out, "")
    # restrict: QEMU gives out an address, and nothing goes any further.
    command += ["-netdev", "user,id=cable,restrict=on", *plug("e1000e,netdev=cable,id=socket"), *plug("qemu-xhci,id=usb")]
    for name, path in drives.items():
        command += ["-blockdev", json.dumps({"driver": "raw", "node-name": name, "file": {"driver": "file", "filename": path}})]

    machine = subprocess.Popen(command)
    try:
        watch(machine, Monitor(monitor), out, options.time)
    finally:
        machine.kill()
        machine.wait()

    def read(name, last):
        path = os.path.join(out, name)
        return open(path, errors="replace").read()[-last:] if os.path.exists(path) else ""

    print(read("words", 30000))
    result = int(read("code", 5) or 1)
    if not read("code", 5):
        print(read("console", 3000), read("journal", 6000), "The machine didn't get to the end.", sep="\n")
    shutil.rmtree(folder) if options.keep or result == 0 else print(f"More is in {out}.")
    sys.exit(result)


if __name__ == "__main__":
    main()
