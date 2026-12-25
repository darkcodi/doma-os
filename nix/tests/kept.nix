# Acceptance test 2 in docs/TESTING.md, "Kept and temporary": one folder is kept, a second one isn't, and the computer
# restarts. Around it, everything else a kept folder promises: folders inside it, files that are cleared away and come
# back, a rule that goes away, and starts with a wrong clock or a full disk.
{ vm, ... }:
{
  name = "doma-kept";
  nodes.machine = {
    imports = [
      vm
      ./lib
    ];
    # Small enough to be filled up in the end.
    virtualisation.diskSize = 3072;
  };

  testScript = builtins.readFile ./lib/boots.py + ''


    machine.start()
    started()
    identity = machine.succeed("cat /etc/machine-id")
    assert kept() == [], f"kept before anybody asked: {kept()}"

    with subtest("Nobody but the folder helper sees the previous roots, and nobody can change them"):
        machine.fail(f"runuser -u amber -- ls {OLD_ROOTS}")
        machine.fail(f"touch {OLD_ROOTS}/something")
        owners = machine.succeed(f"stat -c %U:%a /nix /persistent {OLD_ROOTS} /persistent/doma /persistent/home").split()
        assert owners == ["root:755"] * 5, owners

    with subtest("A kept folder is complete at once, in its old place"):
        fill("/home/amber/Sample", "Sample")
        fill("/home/amber/Scratch", "Scratch")
        amber("echo loose > loose.txt")
        [sample, scratch] = look("/home/amber/Sample", "/home/amber/Scratch")
        assert sample and scratch and len(sample) > 300
        keep("~/Sample")
        assert kept() == ["~/Sample"]
        same(sample, look("/home/amber/Sample")[0], "right after Keep")
        same(sample, look("/persistent/home/amber/Sample")[0], "in persistent storage")
        machine.succeed("findmnt /home/amber/Sample")
        machine.fail("findmnt /home/amber/Scratch")

    with subtest("What isn't a folder of one's own can't be kept"):
        assert "Only folders can be kept" in refused("Keep", "s", "~/loose.txt")
        assert "doesn't exist" in refused("Keep", "s", "~/Nowhere")
        refused("Keep", "s", "~/../../etc")
        amber("ln -s /etc outside")
        assert "leads outside your home folder" in refused("Keep", "s", "~/outside")
        amber("rm outside")
        assert kept() == ["~/Sample"]

    with subtest("Work goes on in it"):
        amber("echo more >> Sample/notes.txt; mkdir Sample/Projects/new; echo new > Sample/Projects/new/file; rm Sample/many/0/*")
        amber("mv Sample/tagged Sample/Projects/tagged")
        [sample] = look("/home/amber/Sample")
        assert sample

    with subtest("After a restart, the first folder is complete and the second is gone"):
        first = restart()
        same(sample, look("/home/amber/Sample")[0], "after a restart")
        assert look("/home/amber/Scratch") == [None]
        machine.fail("test -e /home/amber/loose.txt")
        assert kept() == ["~/Sample"]
        assert machine.succeed("cat /etc/machine-id") == identity, "another machine ID"

    with subtest("The second one is under Cleared away, and comes back with everything in it"):
        same(scratch, look(f"{OLD_ROOTS}/{first}/home/amber/Scratch")[0], "in the previous root")
        found = cleared()
        assert "~/Sample" not in found, "a kept folder isn't cleared"
        assert {"~/Scratch", "~/loose.txt", "~/witness"} <= found.keys(), f"cleared: {list(found)}"
        assert call("BringBack", "s", found["~/Scratch"]["id"]) == "~/Scratch"
        same(scratch, look("/home/amber/Scratch")[0], "brought back")
        # A file that is there already stays.
        amber("echo here already > loose.txt")
        back = call("BringBack", "s", found["~/loose.txt"]["id"])
        assert back != "~/loose.txt", back
        assert amber(f"cat {shlex.quote(back.replace('~/', '''))}") == "loose\n"
        assert amber("cat loose.txt") == "here already\n"

    with subtest("A folder inside a kept one is kept with it"):
        keep("~/Sample/Projects")
        assert kept() == ["~/Sample"], "it needs no rule of its own"

    with subtest("Without a rule, a folder stays until the restart, and then goes to the previous root"):
        keep("~/Scratch")
        amber("echo changed while it was kept >> Scratch/notes.txt")
        [scratch] = look("/home/amber/Scratch")
        assert scratch
        call("StopKeeping", "s", "~/Scratch")
        assert kept() == ["~/Sample"]
        same(scratch, look("/home/amber/Scratch")[0], "right after Stop keeping")
        second = restart()
        assert look("/home/amber/Scratch", "/persistent/home/amber/Scratch") == [None, None]
        same(scratch, look(f"{OLD_ROOTS}/{second}/home/amber/Scratch")[0], "cleared", folder_times=False)
        same(sample, look("/home/amber/Sample")[0], "beside a folder without a rule")
        assert call("BringBack", "s", cleared()["~/Scratch"]["id"]) == "~/Scratch"
        same(scratch, look("/home/amber/Scratch")[0], "brought back once more", folder_times=False)

    with subtest("An included file outside of kept folders comes along"):
        amber("mkdir -p Letters; echo included > Letters/one.txt; echo not included > Letters/two.txt")
        call("SetCarried", "as", "1", "~/Letters/one.txt")
        restart()
        assert amber("ls Letters; cat Letters/one.txt") == "one.txt\nincluded\n"
        restart()
        assert amber("cat Letters/one.txt") == "included\n"

    with subtest("The clock starts at the same time again and again, because its battery is empty"):
        # Somebody was here at each of these seconds already. No root may take the place of another one, or end up in it.
        machine.succeed(
            "device=$(findmnt -no SOURCE --nofsroot /persistent); mkdir -p /run/top; mount -t btrfs -o subvolid=5 $device /run/top; "
            "for second in $(seq -w 0 59); do for minute in 00 01; do btrfs --quiet subvolume create /run/top/old-roots/2031-01-01T00-$minute-''${second}Z; done; done; "
            "umount /run/top"
        )
        previous.update(old_roots())
        taken = [name for name in previous if name.startswith("2031-")]
        assert len(taken) == 120, taken
        # The date is far off, and this is about names. The next part is about days.
        call("Tidy", "u", "36500")
        clock("2031-01-01T00:00:00")
        third = restart()
        assert re.fullmatch(r"2031-01-01T00-0[01]-\d\dZ-2", third), f"named {third}"
        same(sample, look("/home/amber/Sample")[0], "with a wrong clock")
        inside = machine.succeed(f"find {OLD_ROOTS}/2031-01-01T00-0?-??Z -mindepth 1")
        assert inside == "", f"a root ended up in another one: {inside}"

    with subtest("Days count from the boot that replaced a root"):
        # Two weeks later. All previous roots are due but the one that this start replaces, however old it is.
        call("Tidy", "u", "7")
        machine.shutdown()
        clock("2031-01-15T00:00:00")
        machine.start()
        folders_shown()
        left = old_roots()
        assert list(left.values()) == [f"{witness}+{witness}"], f"left: {left}"
        previous = {}
        started()
        same(sample, look("/home/amber/Sample")[0], "after previous roots were erased")
        clock(None)

    with subtest("With a full disk, the computer starts with all kept folders, and its owner can make room"):
        amber("head -c 20G /dev/urandom > Sample/too-much || true")
        machine.succeed("sync || true")
        # Not a proper shutdown: with a disk like this one, it takes minutes until the last program gives up.
        machine.crash()
        machine.start()
        folders_shown(problems=True)
        amber("rm Sample/too-much; sync")
        same(sample, look("/home/amber/Sample")[0], "after a full disk")
        machine.wait_until_succeeds("loginctl list-sessions --no-legend | grep greeter", timeout=PATIENCE)
  '';
}
