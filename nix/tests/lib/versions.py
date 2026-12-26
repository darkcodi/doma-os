# For tests that build versions and go from one to another, on a computer from `installed.nix`. After `hands.py`.

# For working out a version and building it, on two slow processors.
BUILD = 600


# --- The system


def running() -> str:
    return machine.succeed("readlink -f /run/current-system").strip()


def boot_menu() -> dict[int, tuple[str, str]]:
    """By generation: the ID of its entry, and what the name says about its starts. `+3` has three tries left, `+1-2` has
    one left and failed twice, and an entry without anything is good."""
    menu = {}
    for line in machine.succeed("cd /boot/loader/entries && grep -H '^version ' *.conf").splitlines():
        found = re.match(r"([^+:]+?)(\+[0-9-]+)?\.conf:version .*?Generation (\d+)", line)
        assert found, line
        menu[int(found.group(3))] = (found.group(1), found.group(2) or "")
    return menu


def counters() -> dict[int, str]:
    return {generation: counter for generation, (_, counter) in sorted(boot_menu().items())}


def generations() -> dict[int, tuple[bool, bool]]:
    """What Doma lists as versions: whether each is the running one, and the one that was started."""
    found = json.loads(call("Generations", helper="Activation"))
    return {entry["number"]: (entry["current"], entry["booted"]) for entry in found}


def restart_and_connect() -> None:
    # The line to the machine can be gone before there is an answer.
    machine.execute("systemctl --no-block reboot", check_return=False, check_output=False)
    machine.connected = False
    machine.connect()


def marked_good(generation: int) -> None:
    """Waits until this version has shown its greeter, and will never have to prove itself again."""
    machine.wait_for_unit("boot-complete.target")
    machine.wait_until_succeeds("systemctl is-active systemd-bless-boot.service", timeout=PATIENCE)
    assert counters()[generation] == "", counters()


# --- The profile, through its owner's session


def in_session(command: str) -> str:
    bus = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
    return machine.succeed(f"cd /home/amber && runuser -u amber -- env {bus} {command}", timeout=PATIENCE)


def status() -> dict[str, Any]:
    answer = in_session(
        "busctl --user --json=short call os.doma.Profile /os/doma/Profile os.doma.Profile1 Status"
    )
    found: dict[str, Any] = json.loads(json.loads(answer)["data"][0])
    return found


def pending() -> list[str]:
    """What is in the profile and not in the running system yet, in Doma's words."""
    return [entry["difference"]["text"] for entry in status()["pending"]]


# --- Things that people do


def start_fresh() -> None:
    sign_in()
    click("welcome", id="welcome.start-fresh")
    shows("explorer", id="explorer.list")


def open_app(name: str) -> None:
    """From the main menu, where Doma's larger apps have a line of their own."""
    click("taskbar", id="taskbar.start")
    if name not in ("explorer", "software", "settings", "search", "history", "updates", "about"):
        click("taskbar", id="menu.apps")
    click("taskbar", id=f"menu.{name}")


def commit(message: str) -> None:
    """Your changes, with everything in it."""
    click("taskbar", id="taskbar.changes")
    click("changes", id="changes.message")
    machine.send_chars(message)
    click("changes", id="changes.commit")
    subject = "runuser -u amber -- git -C /home/amber/.config/doma log -1 --format=%s"
    machine.wait_until_succeeds(f"{subject} | grep -Fx {shlex.quote(message)}", timeout=PATIENCE)
    # Nothing is left to commit.
    shows("changes", {"disabled": True}, id="changes.commit")
    close("changes", id="changes.message")


def activate() -> None:
    """Waits for the build that began by itself, and switches to what came out of it."""
    click("taskbar", id="taskbar.changes")
    shows("changes", {"disabled": False}, patience=BUILD, id="changes.activate")
    click("changes", id="changes.activate")
    shows("changes", {"name": "Everything is active."}, patience=BUILD, id="changes.waiting")
    close("changes", id="changes.message")
