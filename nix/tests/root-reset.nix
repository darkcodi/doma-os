# The clean root, with the power cut inside `doma-root-reset` in the initrd: before every command that follows a change
# of the disk, once with that change on the disk and once with it still in memory, and then again while the next start
# repairs what the first cut has left. After each one, every previous root is there with its files, and so is everything
# that is kept.
{ vm, ... }:
{
  name = "doma-root-reset";
  nodes.machine = {
    imports = [
      vm
      ./lib
    ];
    boot.initrd.systemd.contents."/etc/cut-reset.sh".source = ./lib/cut-reset.sh;
    boot.initrd.systemd.services.doma-root-reset.environment.BASH_ENV = "/etc/cut-reset.sh";
  };

  testScript = builtins.readFile ./lib/boots.py + ''


    cuts = 0


    def commands() -> list[str]:
        """What the reset of this start did, in order."""
        lines = machine.succeed("cat /run/doma-root-reset.commands").splitlines()
        assert [int(line.split(" ", 1)[0]) for line in lines] == list(range(1, len(lines) + 1)), lines
        return [line.split(" ", 1)[1] for line in lines]


    def after_changes(done: list[str]) -> list[int]:
        """The numbers of the commands that come right after a change of the disk, counted from 1, and that of the last."""
        changing = ("btrfs ", "fallocate ", "mkdir ", "mv ")
        # Bash gives the commands of `trap … EXIT` the name of the one before.
        changes = [
            i
            for i, c in enumerate(done)
            if c.startswith(changing) and ("$top/" in c or "$reserve" in c) and c != done[i - 1]
        ]
        return sorted({*(i + 2 for i in changes), len(done)})


    def forget_the_reserve() -> None:
        """The next reset sets room aside again, so that it goes through all of its steps."""
        machine.succeed("rm /persistent/doma/reserve && sync")


    def cut_reset(number: int, late: bool) -> None:
        """Cuts the power now, and once more at this command of the next start."""
        global cuts
        cuts += 1
        if machine.booted:
            forget_the_reserve()
        machine.crash()
        kernel_parameters(f"doma.cut={number},{cuts}" + (",late" if late else ""))
        machine.start()
        machine.wait_for_console_text(f"waits for power cut {cuts} before", timeout=PATIENCE)
        machine.crash()
        kernel_parameters()


    def everything_is_there(what: str) -> None:
        same(sample, look("/home/amber/Sample")[0], f"kept, {what}")
        letters = amber("ls Letters; cat Letters/one.txt")
        assert letters == "one.txt\nincluded\n", f"included, {what}: {letters}"


    machine.start()
    started()
    fill("/home/amber/Sample", "Sample")
    keep("~/Sample")
    amber("mkdir Letters; echo included > Letters/one.txt; echo not included > Letters/two.txt")
    call("SetCarried", "as", "1", "~/Letters/one.txt")
    [found] = look("/home/amber/Sample")
    assert found
    sample = found
    forget_the_reserve()
    restart()
    everything_is_there("after a restart")
    done = commands()
    print("\n".join(done))
    assert any(command.startswith("mv ") for command in done), done
    points = after_changes(done)

    with subtest(f"The power fails at {len(points)} places in the reset"):
        for number in points:
            for late in [True, False]:
                what = f"cut after command {number - 1}, {done[number - 2]!r}, " + ("written" if late else "in memory")
                cut_reset(number, late)
                machine.start()
                started(empty_roots=1)
                everything_is_there(what)
                print(f"complete: {what}")

    with subtest("It fails again while the next start repairs that"):
        # The worst moment: the old root has gone to the others already, and the new one hasn't got its place yet.
        worst = next(i + 1 for i, command in enumerate(done) if command.startswith("mv ") and "root.new" in command)
        cut_reset(worst, late=True)
        machine.start()
        started()
        everything_is_there("after the worst moment")
        repair = commands()
        print("\n".join(repair))
        assert any("subvolume delete" in command for command in repair), repair
        for number in after_changes(repair):
            what = f"cut after {done[worst - 2]!r} and then after {repair[number - 2]!r}"
            cut_reset(worst, late=True)
            cut_reset(number, late=True)
            machine.start()
            started(empty_roots=2)
            everything_is_there(what)
            print(f"complete: {what}")

    with subtest("It fails again and again"):
        row = after_changes(repair)[:-1]
        for number in row:
            cut_reset(number, late=True)
        machine.start()
        started(empty_roots=len(row))
        everything_is_there(f"after {len(row)} cuts in a row")

    with subtest("When no new root can be made, the computer starts with the one from before"):
        on_disk = "device=$(findmnt -no SOURCE --nofsroot /persistent) && mkdir -p /run/top && mount -t btrfs -o subvolid=5 $device /run/top"
        # Something is in the way that isn't a leftover of the reset, so it stays.
        machine.succeed(f"{on_disk} && mkdir /run/top/root.new && touch /run/top/root.new/file && umount /run/top")
        machine.shutdown()
        machine.start()
        folders_shown()
        assert machine.succeed("cat /witness /home/amber/witness") == f"{witness}\n{witness}\n", "this is another root"
        assert old_roots() == previous
        everything_is_there("with the root from before")
        machine.succeed(f"{on_disk} && rm -r /run/top/root.new && umount /run/top")
        restart()
        everything_is_there("after a start with the root from before")

    with subtest("Days count from now for roots that nobody has seen going, whatever the clock said then"):
        # The battery of the clock is empty, and the power fails before the folder helper has seen the previous roots.
        clock("2020-01-01T00:00:00")
        stopped = os.environ["QEMU_KERNEL_PARAMS"]
        cuts += 1
        forget_the_reserve()
        machine.crash()
        kernel_parameters(stopped, f"doma.cut={points[-1]},{cuts},late")
        machine.start()
        machine.wait_for_console_text(f"waits for power cut {cuts} before", timeout=PATIENCE)
        machine.crash()
        kernel_parameters(stopped)
        machine.start()
        replaced = started(empty_roots=1)
        find_the_time()
        call("Tidy", "u", "7")
        assert replaced in old_roots(), f"{replaced} was in use a minute ago and is erased already"
        clock(None)
  '';
}
