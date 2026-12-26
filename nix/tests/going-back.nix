# Acceptance test 22 in docs/TESTING.md, "There and back": three versions of a computer, a visit to the first one in History,
# and the way back. Systems really are switched, and nothing restarts.
#
# Going back by itself after a bad update, and starting an older version, are in `bad-update.nix`.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-going-back";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ];
  };

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      def has(app: bool, service: bool, warm: bool) -> None:
          """What is true of the running computer, and not only of its profile."""
          machine.wait_until_succeeds(f"{'!' if not app else '''} test -e /run/current-system/sw/bin/foot", timeout=PATIENCE)
          machine.wait_until_succeeds(
              f"systemctl show -P ActiveState sshd.service | grep -x {'active' if service else 'inactive'}", timeout=PATIENCE
          )
          shows("taskbar", {"value": "Warm" if warm else "Off"}, id="tray.night-light")
          click("taskbar", id="taskbar.start")
          click("taskbar", id="menu.apps")
          shows("taskbar", id="menu.changes")
          shows("taskbar", {"gone": not app}, id="menu.foot")
          press("esc")
          press("esc")


      machine.start(allow_reboot=True)
      started(empty_roots=1)
      boot = machine.succeed("cat /proc/sys/kernel/random/boot_id")

      with subtest("The first version: a wallpaper"):
          start_fresh()
          open_app("settings")
          click("settings", id="settings.page.appearance")
          click("settings", id="settings.wallpaper.harbor")
          shows("settings", {"checked": True}, id="settings.wallpaper.harbor")
          commit("Harbor")
          close("settings", id="settings.page.appearance")
          one = running()

      with subtest("The second one: an app"):
          open_app("software")
          shows("software", {"focused": True}, id="software.search")
          machine.send_chars("foot")
          click("software", id="software.app.foot")
          click("software", id="software.install")
          shows("software", id="software.state")
          close("software", id="software.search")
          activate()
          commit("Terminal")
          two = running()
          assert two != one

      with subtest("The third one: a service, and a folder that is kept"):
          open_app("settings")
          click("settings", id="settings.page.services")
          click("settings", id="settings.service.ssh")
          shows("settings", {"checked": True}, id="settings.service.ssh")
          close("settings", id="settings.service.ssh")
          activate()
          fill("/home/amber/Sample", "Sample")
          click("explorer", which="right", role="folder", name="Sample")
          click("explorer", id="explorer.keep-after-restart")
          shows("explorer", {"value": "persistent"}, id="explorer.persistence")
          commit("Remote sign-in")
          three = running()
          assert three not in (one, two)
          has(app=True, service=True, warm=False)

      with subtest("One more setting, which isn't committed"):
          open_app("settings")
          click("settings", id="settings.page.displays")
          click("settings", id="settings.night-light.warm")
          shows("settings", {"checked": True}, id="settings.night-light.warm")
          close("settings", id="settings.night-light.warm")
          has(app=True, service=True, warm=True)
          before = amber("cat .config/doma/doma.toml")
          # Somebody works in the kept folder the whole time, and would notice if it went away for a moment.
          machine.succeed(
              "systemd-run --quiet --uid=1000 --unit=at-work --setenv=PATH=/run/current-system/sw/bin bash -c "
              "'exec > /home/amber/Sample/log; while sleep 0.2; do test -e /home/amber/Sample/notes.txt; echo $?; done'"
          )
          photo("01-the-newest")

      with subtest("In History, the first version is one click away"):
          open_app("history")
          shows("history", {"name": "Remote sign-in"}, id="history.version.0")
          shows("history", {"name": "Harbor"}, id="history.version.2")
          click("history", id="history.version.2")
          photo("02-history")
          click("history", id="history.go")
          shows("history", {"value": "Harbor"}, patience=BUILD, id="history.visiting")
          has(app=False, service=False, warm=False)
          photo("03-on-a-visit")
          assert running() not in (two, three)

      with subtest("And back, with everything as it was"):
          click("history", id="history.return")
          shows("history", {"gone": True}, patience=BUILD, id="history.visiting")
          has(app=True, service=True, warm=True)
          photo("04-back")
          assert running() == three
          assert amber("cat .config/doma/doma.toml") == before, "the change that wasn't committed"
          assert [change["difference"]["key"] for change in status()["uncommitted"]] == ["night-light.on"]
          assert machine.succeed("cat /proc/sys/kernel/random/boot_id") == boot, "it restarted"
          machine.succeed("systemctl stop at-work")
          seen = amber("cat Sample/log").split()
          assert len(seen) > 20 and set(seen) == {"0"}, f"the kept folder was away: {seen}"
    '';
}
