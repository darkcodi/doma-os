# Acceptance tests 17, 21 and 23 in docs/TESTING.md, on a real display: another build of the desktop takes over while Explorer
# and a terminal with a half-written line stay open, also while the session is locked. The lock screen and the compositor
# are killed while it is locked. And a display layout that nobody confirms goes back.
#
# The system is switched before each replacement, as Activate does it. That Activate then has the desktop replaced is tested
# in `services/profile-service/tests/visits.rs`.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  one = import ./lib/seen.nix {
    inherit pkgs;
    doma = desktop;
  };
  # The same programs at another place, which makes it another build. Two of them are files of their own: the session manager
  # and the app proxy take over from those of the first build while the session runs.
  two = pkgs.runCommand "doma-next" { } ''
    cp -r --no-preserve=ownership ${one} $out
    chmod -R u+w $out
    grep -rlZ --fixed-strings ${one} $out/share | xargs -0r sed -i "s|${one}|$out|g"
    for program in doma-session-manager doma-app-proxy; do
      cp --remove-destination "$(readlink -f ${one}/bin/$program)" $out/bin/$program
    done
  '';
in
{
  name = "doma-replace";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce one;
      environment.systemPackages = [
        pkgs.foot
        pkgs.wl-clipboard
      ];
      system.switch.enable = true;
      specialisation.next.configuration.doma.package = lib.mkOverride 40 two;
    };

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      SESSION = "os.doma.Session /os/doma/Session os.doma.Session1"


      def of_session(what: str) -> str:
          """A property of the session manager."""
          return in_session(f"busctl --user get-property {SESSION} {what}").strip()


      def replace(system: str, build: str) -> None:
          machine.succeed(f"{system}/bin/switch-to-configuration test >&2")
          in_session(f"busctl --user --timeout=90 call {SESSION} Replace s {build}")
          assert of_session("Build") == f's "{build}"'
          desktop_is_up("amber")
          # The profile service comes from the same build, and says that nothing of it is still to come.
          service = in_session("systemctl --user show --property=MainPID --value doma-profile-service").strip()
          assert machine.succeed(f"cat /proc/{service}/cmdline").startswith(f"{build}/bin/"), service
          assert "The rest of the Doma update" not in pending(), pending()


      def session_manager() -> tuple[str, str]:
          """Its process, and the program that this process is right now."""
          bus = "org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus"
          process = in_session(f"busctl --user call {bus} GetConnectionUnixProcessID s os.doma.Session").split()[-1]
          return process, machine.succeed(f"readlink -f /proc/{process}/exe").strip()


      def places() -> dict[str, tuple[Any, ...]]:
          """Where the windows of apps are, by app."""
          return {
              window["app"]: (window["bounds"], window["maximized"])
              for window in windows()
              if window["app"] in ("explorer", "foot")
          }


      def nothing_shows() -> None:
          """The session is covered, whether there is a lock screen right now or not."""
          assert of_session("Locked") == "b true"
          seen = [window["app"] for window in windows() if window["visible"] and window["app"] != "lock"]
          assert seen == [], f"behind the lock screen: {seen}"


      def same_apps() -> None:
          wait_for_window("explorer")
          wait_for_window("foot")
          assert places() == before, f"{before}\n{places()}"
          assert machine.succeed("pgrep -x foot") == foot


      machine.start()
      started()

      with subtest("Explorer, and a terminal with a line that nobody has sent"):
          start_fresh()
          open_app("foot")
          wait_for_window("foot")
          machine.send_chars("echo unsaved > typed")
          # `wl-copy` has the keyboard for a moment, and would get the last letters on a busy computer.
          screen_settles()
          in_session("sh -c 'WAYLAND_DISPLAY=wayland-doma-0 wl-copy copied'")
          foot = machine.succeed("pgrep -x foot")
          before = places()
          process, program = session_manager()
          photo("01-before")

      with subtest("Another build takes over, and everything is where it was"):
          system = machine.succeed("readlink -f /run/current-system").strip()
          replace(f"{system}/specialisation/next", "${two}")
          same_apps()
          assert session_manager() == (process, "${two}/bin/doma-session-manager")
          # The one from before has the terminal. New apps go through the other one.
          assert len(machine.succeed("pgrep -x doma-app-proxy").split()) == 2
          assert in_session("sh -c 'WAYLAND_DISPLAY=wayland-doma-0 wl-paste -n'") == "copied"
          machine.fail("test -e /home/amber/typed")
          photo("02-after")

      with subtest("Back to the one before while the session is locked"):
          click("taskbar", id="taskbar.start")
          click("taskbar", id="menu.lock")
          shows("lock", {"focused": True}, id="lock.password")
          nothing_shows()
          replace(system, "${one}")
          nothing_shows()
          assert session_manager() == (process, program)
          shows("lock", {"focused": True}, id="lock.password")
          photo("03-locked")

      with subtest("Without its lock screen, and without its compositor, the session stays covered"):
          for program in ["doma-lock", "doma-composito"]:
              machine.succeed(f"pkill -KILL {program}")
              desktop_is_up("amber")
              nothing_shows()
              shows("lock", {"focused": True}, id="lock.password")
              nothing_shows()
          machine.send_chars("ember\n")
          shows("lock", {"value": "wrong"}, id="lock.message")
          nothing_shows()

      with subtest("The password opens it, and the line is still there"):
          machine.send_chars("amber\n")
          shows("lock", {"gone": True}, id="lock.password")
          same_apps()
          assert of_session("Locked") == "b false"
          photo("04-open")
          # On a busy computer, the terminal comes back after Explorer, and then Explorer is the active one.
          if not next(window for window in windows() if window["app"] == "foot")["active"]:
              press("meta_l-tab")
          machine.send_chars("\n")
          machine.wait_until_succeeds("grep -x unsaved /home/amber/typed", timeout=PATIENCE)

      with subtest("A layout that nobody confirms goes back"):
          open_app("settings")
          click("settings", id="settings.page.displays")
          shows("settings", {"value": "100%"}, id="settings.displays.scale")
          click("settings", id="settings.displays.scale")
          click("settings", id="settings.displays.scale.3")
          shows("settings", id="settings.displays.trial.more")
          photo("05-trial")
          shows("settings", {"gone": True}, id="settings.displays.trial.more")
          shows("settings", {"value": "100%"}, id="settings.displays.scale")
          machine.fail("grep -r scale /home/amber/.config/doma --include=*.toml")
    '';
}
