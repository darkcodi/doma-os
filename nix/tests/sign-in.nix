# From switching the computer on to a folder that is still there tomorrow, as its owner does it: signing in on Doma's own
# greeter, starting a first profile, and choosing Keep after reboot in Files. Every click comes from the mouse of the
# machine, every letter from its keyboard, and the pictures are those of its display.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-sign-in";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
    };

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + ''


      def are_kept(*folders: str) -> None:
          """Waits until all of them are. The profile says so first, and then the folders move."""
          end = time.monotonic() + SOON
          while not set(folders) <= set(kept()):
              assert time.monotonic() < end, f"kept: {kept()}\n{journal(HELPER)}"
              time.sleep(0.5)


      machine.start()
      started()

      with subtest("The greeter knows whose computer this is, and asks for the password"):
          greeter()
          shows("greeter", {"name": "Amber on vm"}, user="greeter", id="greeter.who")
          photo("01-greeter")

      with subtest("A wrong password is said, and opens nothing"):
          machine.send_chars("ember\n")
          shows("greeter", {"value": "wrong"}, user="greeter", id="greeter.message")
          photo("02-wrong-password")
          machine.fail("loginctl list-sessions --no-legend | grep amber")

      with subtest("The right one opens the session, with the Deskbar and, without a profile, the first question"):
          sign_in()
          wait_for_window("desktop")
          shows("welcome", id="welcome.start-fresh")
          photo("03-welcome")
          # Older apps get an X server when they ask for one. Nothing in an ordinary session does.
          machine.fail("pgrep -f Xwayland")

      with subtest("Start fresh makes a profile, and Files opens"):
          click("welcome", id="welcome.start-fresh")
          shows("files", id="files.list")
          amber("test -s .config/doma/doma.toml")
          assert amber("git -C .config/doma status --porcelain") == ""
          # Every new profile starts with these (docs/PROFILES.md), and one of them holds the profile itself.
          are_kept("~/Documents", "~/.config", "~/.local/state")

      with subtest("Two new folders are temporary"):
          fill("/home/amber/Sample", "Sample")
          fill("/home/amber/Scratch", "Scratch")
          [sample, scratch] = look("/home/amber/Sample", "/home/amber/Scratch")
          assert sample and scratch
          click("files", role="folder", name="Sample")
          shows("files", {"value": "temporary"}, id="files.persistence")
          photo("04-files")

      with subtest("Keep after reboot in the menu keeps one of them"):
          click("files", which="right", role="folder", name="Sample")
          shows("files", id="files.keep-after-reboot")
          photo("05-keep-after-reboot")
          click("files", id="files.keep-after-reboot")
          shows("files", {"value": "persistent"}, id="files.persistence")
          photo("06-kept")
          are_kept("~/Sample")
          assert "~/Scratch" not in kept(), kept()
          assert "~/Sample" in amber("cat .config/doma/*.toml")
          same(sample, look("/home/amber/Sample")[0], "right after the click")

      with subtest("Lock covers everything, and only the password opens it"):
          click("deskbar", id="deskbar.menu")
          click("deskbar", id="deskbar.menu.lock")
          shows("lock", {"focused": True}, id="lock.password")
          photo("07-locked")
          machine.send_chars("ember\n")
          shows("lock", {"value": "wrong"}, id="lock.message")
          machine.send_chars("amber\n")
          shows("lock", {"gone": True}, id="lock.password")
          shows("files", id="files.list")

      with subtest("After a restart, amber signs in and finds it, and the other one is gone"):
          first = restart()
          sign_in()
          same(sample, look("/home/amber/Sample")[0], "after a restart")
          assert look("/home/amber/Scratch") == [None]
          same(scratch, look(f"{OLD_ROOTS}/{first}/home/amber/Scratch")[0], "in the previous root")
          shows("files", id="files.list")
          click("files", role="folder", name="Sample")
          shows("files", {"value": "persistent"}, id="files.persistence")
          assert "welcome" not in [window["app"] for window in windows()]
          photo("08-after-the-restart")
    '';
}
