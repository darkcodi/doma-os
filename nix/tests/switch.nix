# Installing an app the way its owner does it, on a computer that builds and switches by itself: Software, Install, Activate,
# and the app opens. Nothing is made up here. The profile service freezes the profile, the activation helper works out what
# it leads to and has Nix build it, without a network, and the running system becomes that version.
#
# It is a terminal, because Blender needs 4.8 GB. The files of the app itself are on the disk already, in place of a package
# cache. The system around it is built during the test.
#
# At the end, somebody else's profile whose lock file names another source of Doma: first on the owner's build, and then on
# the one of its author.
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
          # The window says that it is being installed as soon as it has asked.
          machine.wait_until_succeeds("grep -F '\"foot\"' /home/amber/.config/doma/doma.toml", timeout=PATIENCE)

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
          press("meta_l-q")

      with subtest("Somebody's profile comes with a Doma of its author's, which is on this computer as well"):
          folder = "/home/amber/theirs"
          amber("cp -r .config/doma theirs && rm -rf theirs/.git theirs/hosts")
          mine = json.loads(amber("cat .config/doma/flake.lock"))
          # It leaves a mark in every system that is made with it. Nix finds it by its hash and needs no network.
          machine.succeed(
              "cp -r --no-preserve=ownership ${inputs.self} /tmp/source && chmod -R u+w /tmp/source",
              "sed -i '$ s|^}|  environment.etc.made-with.text = \"the author\";\\n}|' /tmp/source/nix/tests/lib/in-a-test.nix",
              "grep made-with /tmp/source/nix/tests/lib/in-a-test.nix",
          )
          nix = "nix --extra-experimental-features nix-command"
          machine.succeed(f"{nix} store add --name source /tmp/source")
          their_source = machine.succeed(f"{nix} hash path /tmp/source").strip()
          my_source = mine["nodes"]["doma"]["locked"]["narHash"]
          assert their_source != my_source
          theirs = json.loads(json.dumps(mine))
          for node in ["doma", "doma_itself"]:
              theirs["nodes"][node]["locked"] |= {"narHash": their_source, "rev": "2" * 40}
          text = amber("cat theirs/doma.toml")
          changed = re.sub(r'(?m)^name = .*$', 'name = "Theirs"', text, count=1)
          # Without the app, so that there is a system to build.
          changed = re.sub('"foot",?', "", changed)
          assert '"Theirs"' in changed and "foot" not in changed, changed
          for name, content in {"flake.lock": json.dumps(theirs), "doma.toml": changed}.items():
              amber(f"echo {base64.b64encode(content.encode()).decode()} | base64 -d > theirs/{name}")


      def use_theirs(build: str) -> dict[str, Any]:
          """Use on This Machine. Returns the lock file that the running system was made with."""
          bus = "HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
          doma = f"cd /home/amber && runuser -u amber -- env {bus} doma --json profile"
          opened = json.loads(machine.succeed(f"{doma} open {folder} {build}", timeout=PATIENCE))
          print(json.dumps(opened["differences"], indent=2))
          before = running()
          use = f"{doma} use {opened['snapshot']}"
          machine.succeed(f"rm -f /tmp/code; (code=0; {use} > /tmp/said 2>&1 || code=$?; echo $code > /tmp/code) >&2 &")
          click("confirm", id="confirm.allow")
          machine.wait_until_succeeds("test -s /tmp/code", timeout=timedelta(seconds=BUILD))
          assert machine.succeed("cat /tmp/code").strip() == "0", machine.succeed("cat /tmp/said")
          assert running() != before
          assert json.loads(machine.succeed("cat /run/current-system/doma/setup.json"))["name"] == "Theirs"
          found: dict[str, Any] = json.loads(machine.succeed("cat /run/current-system/doma/flake.lock"))
          return found


      with subtest("On the owner's build, the system is made from the owner's source"):
          own_build = json.loads(machine.succeed(f"cat {second}/doma/setup.json"))["build"]
          made_from = use_theirs(f"--build {own_build}")
          assert made_from["nodes"]["doma"]["locked"]["narHash"] == my_source, made_from["nodes"]["doma"]
          assert their_source not in json.dumps(made_from)
          assert pending() == [], pending()
          machine.fail("test -e /run/current-system/etc/made-with")

      with subtest("On the author's build it is the other one, so the test can tell them apart"):
          made_from = use_theirs("")
          assert made_from["nodes"]["doma"]["locked"]["narHash"] == their_source, made_from["nodes"]["doma"]
          machine.succeed("grep -Fx 'the author' /run/current-system/etc/made-with")
          assert pending() == [], pending()

      with subtest("Your changes says so if the computer was started with something else than what it would start with now"):
          # Putting another initrd together takes tools that this computer doesn't have. So it gets another past instead.
          machine.succeed(
              "cp -a $(readlink -f /run/booted-system) /run/before && chmod u+w /run/before && rm /run/before/initrd",
              "cd /tmp && (cat /run/booted-system/initrd; echo source/flake.nix | cpio -o -H newc) > /run/before/initrd",
              "ln -sfn /run/before /run/booted-system",
          )
          click("taskbar", id="taskbar.changes")
          shows("changes", {"name": "Starts after a restart"}, id="changes.state.next-start-initrd")
          shows("changes", {"disabled": False}, id="changes.restart")
          photo("07-shows-at-the-next-start")
          assert pending() == ["What starts the computer"], pending()
    '';
}
