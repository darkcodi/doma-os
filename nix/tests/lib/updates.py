# What a test of updates asks and does. After `boots.py`, and only for the computer in `updates.nix`.
profile = "/nix/var/nix/profiles/system"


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


def tries_are(expected: dict[int, str]) -> None:
    found = {generation: counter for generation, (_, counter) in sorted(boot_menu().items())}
    assert found == expected, f"the boot menu has {found} and not {expected}"


def generations() -> dict[int, tuple[bool, bool]]:
    """What Doma lists as versions: whether each is the running one, and the one that was started."""
    found = json.loads(call("Generations", helper="Activation"))
    return {entry["number"]: (entry["current"], entry["booted"]) for entry in found}


def install(system: str) -> None:
    """A version whose build is done. Doma's helper makes it the one for the next start."""
    before = machine.succeed(f"readlink {profile}").strip().split("-")[1]
    machine.succeed(f"nix-env -p {profile} --set {system}")
    number = machine.succeed(f"readlink {profile}").strip().split("-")[1]
    machine.succeed(f"nix-env -p {profile} --switch-generation {before}")
    call("GoTo", "ts", number, "next-boot", helper="Activation")
    assert machine.succeed(f"readlink -f {profile}").strip() == system


def restart_and_connect() -> None:
    # Without waiting for an answer: the shell may be gone before it can give one.
    machine.execute("systemctl --no-block reboot", check_return=False, check_output=False)
    machine.connected = False
    machine.connect()


def marked_good() -> None:
    machine.wait_for_unit("boot-complete.target")
    machine.wait_until_succeeds("! ls /boot/loader/entries | grep -F -- +", timeout=PATIENCE)


def first_version_proves_itself() -> None:
    """The first start of the computer, up to a boot menu with one good version in it."""
    machine.start(allow_reboot=True)
    started(empty_roots=1)
    assert running() == good
    marked_good()
    # The entry was written while the disk was made, and names the ID that the machine had there. The first change of the
    # menu writes it again, as a version that has to prove itself once more.
    call("GoTo", "ts", "1", "next-boot", helper="Activation")
    restart_and_connect()
    started()
    marked_good()
    tries_are({1: ""})


def gives_way(generation: int, others: dict[int, str]) -> None:
    """Restarts into a version without a greeter and waits until the first version is back. Nobody is at the computer."""
    machine.succeed("sync")
    restart_and_connect()
    for counter in ["+2-1", "+1-2", "+0-3"]:
        assert running() == bad, f"with {counter} it started {running()}"
        tries_are({**others, generation: counter})
        machine.wait_for_console_text("The greeter didn't start with this version", timeout=PATIENCE)
        machine.connected = False
        machine.connect()
    started(empty_roots=3)
    assert running() == good, f"after three tries: {running()}"
