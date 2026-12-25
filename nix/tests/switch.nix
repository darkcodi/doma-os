# Installing an app the way its owner does it, on a computer that builds and switches by itself: Software, Install, Activate,
# and the app opens. Nothing is made up here. The profile service freezes the profile, the activation helper works out what
# it leads to and has Nix build it, without a network, and the running system becomes that version.
#
# It is a terminal, because Blender needs 4.8 GB. The files of the app itself are on the disk already, in place of a package
# cache. The system around it is built during the test.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-switch";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ];
  };

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      machine.start(allow_reboot=True)
      started(empty_roots=1)
      first = "${nodes.machine.system.build.installed}"
      assert running() == first

      with subtest("After Start fresh, the profile says what the computer runs already"):
          start_fresh()
          assert pending() == [], pending()

      with subtest("Software finds the app, and Install puts one line into the profile"):
          open_app("software")
          shows("software", {"focused": True}, id="software.search")
          machine.send_chars("foot")
          click("software", id="software.app.foot")
          shows("software", {"name": "foot"}, id="software.title")
          photo("01-software")
          click("software", id="software.install")
          shows("software", id="software.state")
          assert '"foot"' in amber("cat .config/doma/doma.toml")

      with subtest("It is built, and nothing changes until Activate"):
          photo("02-building")
          shows("software", {"value": "built"}, patience=BUILD, id="software.state")
          photo("03-built")
          assert running() == first
          machine.fail("test -e /run/current-system/sw/bin/foot")

      with subtest("Activate switches the running system"):
          session = machine.succeed("loginctl list-sessions --no-legend")
          click("software", id="software.activate")
          shows("software", {"value": "Installed"}, patience=BUILD, id="software.app.foot")
          photo("04-installed")
          second = running()
          assert second != first
          machine.succeed(f"test -x {second}/sw/bin/foot")
          assert generations() == {2: (True, False), 1: (False, True)}, generations()
          assert pending() == [], pending()
          # The version says what it was made from, and the menu at the start of the computer offers both.
          assert json.loads(machine.succeed(f"cat {second}/doma/setup.json"))["software"]["apps"] == ["foot"]
          assert counters()[2] == "+3", counters()
          assert machine.succeed("loginctl list-sessions --no-legend") == session, "somebody was signed out"

      with subtest("The app is in the menu and opens"):
          open_app("foot")
          wait_for_window("foot")
          machine.send_chars("cat /etc/hostname > typed-here\n")
          machine.wait_until_succeeds("grep -x vm /home/amber/typed-here", timeout=PATIENCE)
          photo("05-the-app")

      with subtest("After a restart, the computer has this version, and it counts as good"):
          machine.succeed("sync")
          restart_and_connect()
          started()
          assert running() == second
          sign_in()
          marked_good(2)
          open_app("foot")
          wait_for_window("foot")
          photo("06-after-a-restart")
    '';
}
