# Acceptance test 16 in docs/TESTING.md, "Power cut": the power fails at every step of **Keep after restart**, and of what
# the folder helper does while the computer starts. After each cut, every file is complete, in the kept folder or in the
# previous root, and nothing else has changed.
#
# `services/folder-helper/tests/crash.rs` ends the helper at each step many times over, within seconds. This one shows
# what a process can't: a disk that hasn't got everything yet, real mounts, and a root that is really replaced.
{ vm, ... }:
{
  name = "doma-power-cut";
  nodes.machine.imports = [
    vm
    ./lib
  ];

  testScript = builtins.readFile ./lib/boots.py + ''


    # Every folder that is kept by now, and how it has to look. All of them are compared after every cut.
    complete: dict[str, Look] = {}
    results: list[str] = []


    def new_folder(name: str) -> Look:
        fill(f"/home/amber/{name}", name)
        machine.succeed("sync")
        [found] = look(f"/home/amber/{name}")
        assert found
        return found


    def check(what: str) -> None:
        """What was kept before is as it was, and nothing half-finished is left."""
        # The home folder of the root in use, for each kept folder at once.
        for name, now in zip(complete, look_shortly(*(f"/home/amber/{name}" for name in complete))):
            if now != short(complete[name]):
                same(complete[name], look(f"/home/amber/{name}")[0], f"{name}, {what}", folder_times=False)
                raise AssertionError(f"{name} has changed, {what}")
        left = machine.succeed("ls -A /persistent/doma/moves /var/lib/doma-folder-helper").split()
        assert set(left) <= {"/persistent/doma/moves:", "/var/lib/doma-folder-helper:", "root.json"}, f"left over, {what}: {left}"


    def check_move(name: str, before: Look, what: str, must: bool) -> None:
        """Complete in the kept folder, or in the previous root, and never in between."""
        in_list = f"~/{name}" in kept()
        assert in_list or not must, f"{name} should be kept, {what}"
        if in_list:
            complete[name] = before
            same(before, look(f"/persistent/home/amber/{name}")[0], f"{name} in persistent storage, {what}", folder_times=False)
        else:
            assert look(f"/home/amber/{name}", f"/persistent/home/amber/{name}") == [None, None], f"{name}, {what}"
            in_previous_root(name, before, what)
        check(what)
        results.append(f"{what}: {'kept' if in_list else 'in the previous root'}")
        print(results[-1])


    def in_previous_root(name: str, before: Look, what: str) -> None:
        """One of the previous roots has all of it."""
        found = look_shortly(*(f"{OLD_ROOTS}/{root}/home/amber/{name}" for root in old_roots()))
        assert short(before) in found, f"{name} is in no previous root, {what}"


    machine.start()
    started()
    names = machine.succeed(helper_command(HELPER) + " --list-steps").split()
    on_boot = helper_command("doma-folders-boot.service")

    # From here on, a folder is kept whatever happens. Before that, nothing says yet that it should be.
    after_the_note = ["noted", "copying", "checked", "copied", "placing", "placed", "switching", "mounted", "late", "compared", "listed", "finished"]
    moving = ["saving", "saved", *after_the_note]
    clearing = ["clearing", "cleared", "removing", "removed"]
    returning = ["returning", "returned"]
    assert sorted(names) == sorted(moving + clearing + returning), f"the helper has other steps: {names}"

    with subtest("The power fails at every step of Keep"):
        number = 0
        # `late` needs a program that saves all the time, so it has a part of its own. In the middle of changing many
        # files, the disk may have some of them already, or none.
        cuts = [(step, False) for step in moving if step != "late"]
        cuts += [(step, True) for step in ["copying", "placing", "placed", "mounted"]]
        for step, written in cuts:
            number += 1
            name = f"Sample {number}"
            before = new_folder(name)
            ask_and_wait(step, "Keep", "s", f"~/{name}")
            if written:
                machine.succeed("sync")
            cut_the_power()
            check_move(name, before, f"cut at {step}" + (", all written" if written else ""), step in after_the_note)

    with subtest("The power fails at any moment"):
        for tenths in range(6):
            number += 1
            name = f"Sample {number}"
            before = new_folder(name)
            machine.succeed("systemd-run --quiet --collect --unit=ask " + ask("Keep", "s", f"~/{name}"))
            time.sleep(tenths / 10)
            cut_the_power()
            check_move(name, before, f"cut after about 0.{tenths} s", must=False)

    with subtest("The power fails while a program saves all the time"):
        before = new_folder("Busy")
        machine.succeed(
            "systemd-run --quiet --collect --unit=writer --uid=amber --setenv=PATH=$PATH bash -c "
            "'n=0; while :; do n=$((n+1)); echo $n > /home/amber/Busy/log.new; mv /home/amber/Busy/log.new /home/amber/Busy/log; done'"
        )
        machine.wait_until_succeeds("test $(cat /home/amber/Busy/log) -gt 100")
        machine.succeed("sync")
        saved = int(machine.succeed("cat /home/amber/Busy/log"))
        ask_and_wait("late", "Keep", "s", "~/Busy")
        cut_the_power()
        assert "~/Busy" in kept()
        now = look("/home/amber/Busy")[0]
        assert now and "log" in now, "the log is gone"
        assert int(amber("cat Busy/log")) >= saved, "an old log came back"
        # What the program was just writing may be there or not.
        rest = {name: entry for name, entry in now.items() if name not in ["log", "log.new"]}
        same(before, rest, "beside the log", folder_times=False)
        complete["Busy"] = now
        check("cut while a program saves")
        results.append("cut at late: kept")

    with subtest("The power fails again while the next start finishes the move"):
        pairs = [
            ("noted", "copying"),
            ("noted", "copied"),
            ("copied", "placing"),
            ("copied", "switching"),
            ("switching", "compared"),
            ("mounted", "compared"),
            ("compared", "listed"),
        ]
        for first, second in pairs:
            number += 1
            name = f"Sample {number}"
            before = new_folder(name)
            ask_and_wait(first, "Keep", "s", f"~/{name}")
            machine.crash()
            pause_boot_at(second, on_boot)
            cut_the_power(empty_roots=1)
            check_move(name, before, f"cut at {first}, and at {second} of the next start", must=True)

    with subtest("The power fails while a folder without a rule is cleared away"):
        for step in clearing:
            name = next(iter(complete))
            before = complete.pop(name)
            call("StopKeeping", "s", f"~/{name}")
            machine.shutdown()
            pause_boot_at(step, on_boot)
            cut_the_power(empty_roots=1)
            what = f"cut at {step}"
            assert f"~/{name}" not in kept()
            assert look(f"/home/amber/{name}", f"/persistent/home/amber/{name}") == [None, None], f"{name}, {what}"
            in_previous_root(name, before, what)
            check(what)
            results.append(f"{what}: in the previous root")

    with subtest("The power fails while an included file comes over"):
        amber("mkdir Letters; echo included > Letters/one.txt")
        call("SetCarried", "as", "1", "~/Letters/one.txt")
        machine.shutdown()
        pause_boot_at("returning", on_boot)
        cut_the_power(empty_roots=1)
        assert amber("cat Letters/one.txt") == "included\n"
        check("cut while a file comes over")
        results.append("cut at returning, at a start: it came over")

    with subtest("The power fails while something that was cleared away is brought back"):
        for step in returning:
            name = f"Back {step}"
            before = new_folder(name)
            restart()
            entry = cleared()[f"~/{name}"]
            ask_and_wait(step, "BringBack", "s", entry["id"])
            cut_the_power()
            in_previous_root(name, before, f"cut at {step}")
            check(f"cut at {step}")
            results.append(f"cut at {step}: in the previous root")

    print("\n".join(results))
  '';
}
