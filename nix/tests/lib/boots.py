# The start of every test about kept folders. It calls the folder helper the way Doma's own programs do, over the bus and
# as amber, and after each start it looks into the previous roots: nothing that an earlier boot had may be missing.
import base64
import hashlib
import json
import os
import re
import shlex
import time
from datetime import timedelta
from typing import Any

Look = dict[str, dict[str, Any]]

OLD_ROOTS = "/run/doma/old-roots"
HELPER = "doma-folder-helper.service"
# What amber gets back from the bus after a move that needs a minute.
PATIENCE = timedelta(minutes=2)


# --- Doma's helpers


def ask(method: str, signature: str = "", *values: str, helper: str = "Folders") -> str:
    """The command line for a call by amber."""
    words = ["busctl", "--system", "--json=short", "--timeout=600", "call"]
    words += [f"os.doma.{helper}", f"/os/doma/{helper}", f"os.doma.{helper}1", method]
    words += [signature, *values] if signature else []
    return "runuser -u amber -- " + shlex.join(words)


def call(method: str, signature: str = "", *values: str, helper: str = "Folders") -> Any:
    answer = machine.succeed(ask(method, signature, *values, helper=helper), timeout=PATIENCE)
    data = json.loads(answer).get("data", []) if answer.strip() else []
    return data[0] if data else None


def refused(method: str, signature: str = "", *values: str) -> str:
    """The sentence that comes back when the helper says no."""
    return machine.fail(ask(method, signature, *values) + " 2>&1", timeout=PATIENCE).strip()


def keep(path: str) -> None:
    call("Keep", "s", path)


def kept() -> list[str]:
    return call("List")


def cleared(folder: str = "~/") -> dict[str, dict[str, Any]]:
    """What is under Cleared away, by path. The newest wins."""
    found: dict[str, dict[str, Any]] = {}
    for entry in json.loads(call("Cleared", "s", folder)):
        found.setdefault(entry["path"], entry)
    return found


# --- Explorer


def amber(command: str) -> str:
    return machine.succeed(f"cd /home/amber && runuser -u amber -- bash -euc {shlex.quote(command)}")


def fill(path: str, label: str) -> None:
    amber(f"fill-folder {shlex.quote(path)} {shlex.quote(label)}")


def look(*folders: str) -> list[Look | None]:
    # One at a time, because the line to the machine loses something of very long answers now and then.
    return [json.loads(machine.succeed("look-at " + shlex.quote(folder)))[folder] for folder in folders]


def look_shortly(*folders: str) -> list[str | None]:
    """A checksum for each folder, the same as `short` makes."""
    if not folders:
        return []
    found = json.loads(machine.succeed("look-at --short " + shlex.join(folders)))
    return [found[folder] for folder in folders]


def short(found: Look) -> str:
    """One checksum for everything but the times of folders."""
    entries = {
        name: {key: value for key, value in entry.items() if key != "changed" or not entry["mode"].startswith("d")}
        for name, entry in found.items()
    }
    # Letter by letter what `crates/inside` writes.
    text = json.dumps(entries, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(text.encode()).hexdigest()


def differences(before: Look, after: Look | None, folder_times: bool = True) -> list[str]:
    """What is different, one line each. A folder that was put together again has the time at which that happened."""
    if after is None:
        return ["the folder is missing"]
    lines = [f"{name} is missing" for name in before if name not in after]
    lines += [f"{name} is new" for name in after if name not in before]
    for name in before.keys() & after.keys():
        for key in before[name].keys() | after[name].keys():
            was, now = before[name].get(key), after[name].get(key)
            if key == "changed" and not folder_times and before[name]["mode"].startswith("d"):
                continue
            if was != now:
                lines.append(f"{name}: {key} was {was} and is {now}")
    return sorted(lines)


def same(before: Look, after: Look | None, what: str, folder_times: bool = True) -> None:
    wrong = differences(before, after, folder_times)
    assert not wrong, f"{what}: {len(wrong)} differences\n" + "\n".join(wrong[:20])


# --- Starts


# How many starts got as far as the system, and what the last one wrote into its root.
starts = 0
witness = ""
# Every previous root, and what was written into it while it was in use.
previous: dict[str, str] = {}


def old_roots() -> dict[str, str]:
    lines = machine.succeed(
        f"cd {OLD_ROOTS} && for root in *; do [ -d \"$root\" ] || continue; "
        'printf "%s\\t%s\\n" "$root" "$(cat "$root/witness" "$root/home/amber/witness" 2>/dev/null | paste -sd+)"; done'
    )
    return dict(line.split("\t") for line in lines.splitlines())


def folders_shown(problems: bool = False) -> None:
    """Waits until the helper has done its work at the start. From then on, people can sign in. With `problems`, it may
    have had some."""
    unit = "doma-folders-boot.service"
    machine.wait_until_succeeds(f"systemctl show -P ActiveState {unit} | grep -Ex 'active|failed'", timeout=PATIENCE)
    state = machine.succeed(f"systemctl show -P ActiveState {unit}").strip()
    assert problems or state == "active", f"the kept folders: {state}\n" + journal(unit)


def started(empty_roots: int = 0) -> str:
    """Waits for the system, compares the previous roots with everything there ever was, and leaves a witness in this
    one. Returns the name of the root that this start has replaced.

    `empty_roots` is how many starts in between ended before anyone could use their root.
    """
    global starts, witness
    folders_shown()

    now = old_roots()
    lost = {name: text for name, text in previous.items() if now.get(name) != text}
    assert not lost, f"previous roots have changed or are gone: {lost}, there are {now}"
    new = {name: text for name, text in now.items() if name not in previous}
    used = [name for name, text in new.items() if text]
    replaced = ""
    if witness:
        assert [new[name] for name in used] == [f"{witness}+{witness}"], f"after {witness!r}: {new}"
        replaced = used[0]
    else:
        assert not used, f"roots from before the first start: {new}"
    assert len(new) - len(used) <= empty_roots, f"unexpected empty roots: {new}"
    for name in new:
        assert re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d-\d\d-\d\dZ(-\d+)?", name), f"a strange name: {name}"
    previous.update(new)

    machine.fail("test -e /witness || test -e /home/amber/witness")
    assert top_folders() == ["nix", "old-roots", "persistent", "root"], f"beside the root: {top_folders()}"
    starts += 1
    witness = f"start {starts}"
    machine.succeed(f"echo {witness} > /witness")
    amber(f"echo {witness} > witness")
    machine.succeed("sync")
    return replaced


def top_folders() -> list[str]:
    """What is beside the root on the disk. Nothing else is mounted from there."""
    listed = machine.succeed(
        "device=$(findmnt -no SOURCE --nofsroot /persistent) && mkdir -p /run/top && "
        'mount -t btrfs -o ro,subvolid=5 "$device" /run/top && ls -1A /run/top && umount /run/top'
    )
    return sorted(listed.split())


def restart(empty_roots: int = 0) -> str:
    machine.shutdown()
    machine.start()
    return started(empty_roots)


def cut_the_power(empty_roots: int = 0) -> str:
    """Whatever the system hadn't written to the disk by now is lost."""
    machine.crash()
    machine.start()
    return started(empty_roots)


# --- Stopping halfway


def journal(unit: str) -> str:
    return machine.succeed(f"journalctl -b --no-pager -o cat -u {unit}")


def wait_for_line(unit: str, line: str) -> None:
    machine.wait_until_succeeds(
        f"journalctl -b --no-pager -o cat -u {unit} | grep -F {shlex.quote(line)}", timeout=PATIENCE
    )


def helper_command(unit: str) -> str:
    """The program and its options, as the unit has them."""
    found = re.search(r"argv\[\]=(.*?) ;", machine.succeed(f"systemctl show -P ExecStart {unit}"))
    assert found, f"{unit} starts nothing"
    return found.group(1)


def pausing(command: str, step: str) -> str:
    """A drop-in for a unit of the helper. Everything else in the unit stays as it is."""
    return f"[Service]\nExecStart=\nExecStart={command} --pause-at {step}\n"


def pause_at(step: str) -> None:
    """The next request stops for good at this step. It is forgotten at the next start."""
    folder = f"/run/systemd/system/{HELPER}.d"
    text = shlex.quote(pausing(helper_command(HELPER), step))
    machine.succeed(
        f"systemctl stop {HELPER} && mkdir -p {folder} && printf %s {text} > {folder}/pause.conf && systemctl daemon-reload"
    )


def ask_and_wait(step: str, method: str, signature: str, *values: str) -> None:
    """Asks for something and waits until the helper has stopped at the step."""
    pause_at(step)
    machine.succeed("systemd-run --quiet --collect --unit=ask " + ask(method, signature, *values))
    wait_for_line(HELPER, f"paused at {step}")


def kernel_parameters(*words: str) -> None:
    """For all starts from now on."""
    os.environ["QEMU_KERNEL_PARAMS"] = " ".join(words)


def clock(start: str | None) -> None:
    """The time at which the clock of the computer stands at each start from now on, or the right one again."""
    os.environ["QEMU_OPTS"] = f"-rtc base={start}" if start else ""
    # Otherwise the kernel asks the host for the time first.
    kernel_parameters(*(["no-kvmclock"] if start else []))


def find_the_time() -> None:
    """What happens once the computer has found the network."""
    machine.succeed(f"date -s @{int(time.time())}")


def pause_boot_at(step: str, command: str) -> None:
    """Stops at this step while the system starts, and waits until it has. `command` is what `doma-folders-boot.service`
    starts. systemd takes the drop-in from the kernel's command line, so the system itself is the real one."""
    text = base64.b64encode(pausing(command, step).encode()).decode()
    kernel_parameters(
        f"systemd.set_credential_binary=systemd.unit-dropin.doma-folders-boot.service~pause:{text}"
    )
    machine.start()
    wait_for_line("doma-folders-boot.service", f"paused at {step}")
    kernel_parameters()
