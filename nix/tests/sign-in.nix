# From switching the computer on to a folder that is still there tomorrow, as its owner does it: signing in on Doma's own
# greeter, starting a first profile, and choosing Keep after restart in Explorer. Every click comes from the mouse of the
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
          shows("greeter", {"value": "Amber"}, user="greeter", id="greeter.who")
          photo("01-greeter")

      with subtest("A wrong password is said, and opens nothing"):
          machine.send_chars("ember\n")
          shows("greeter", {"value": "wrong"}, user="greeter", id="greeter.message")
          photo("02-wrong-password")
          machine.fail("loginctl list-sessions --no-legend | grep amber")

      with subtest("The right one opens the session. Until the desktop is there, the display is blue and never black"):
          machine.send_chars("amber\n")
          seen, corners, begin = [], set(), time.monotonic()
          while time.monotonic() - begin < 15:
              at, (_, found) = time.monotonic() - begin, pixels()
              # The upper right corner, where neither the dialog nor an icon is.
              seen.append((round(at, 1), found[1200 * 3 : 1200 * 3 + 3].hex()))
              # The upper left one, where a console has its cursor.
              corners.add(len({found[at : at + 24] for at in range(0, 16 * 1280 * 3, 1280 * 3)}))
              if len(seen) % 10 == 0:
                  machine.screenshot(f"02-between-{len(seen):03}")
              time.sleep(0.05)
          machine.log(f"what showed: {[one for last, one in zip([(0, "")] + seen, seen) if last[1] != one[1]]}")
          # The display itself may need a moment when somebody else takes it over.
          black_since = None
          for at, color in seen:
              black_since = None if color != "000000" else at if black_since is None else black_since
              assert black_since is None or at - black_since < 0.5, f"it was black: {seen}"
          assert corners == {1}, "the cursor of the console showed"

      with subtest("There is the taskbar and, without a profile, the first question"):
          desktop_is_up("amber")
          wait_for_window("taskbar")
          wait_for_window("desktop")
          shows("welcome", id="welcome.start-fresh")
          photo("03-welcome")
          # Older apps get an X server when they ask for one. Nothing in an ordinary session does.
          machine.fail("pgrep -f Xwayland")

      with subtest("Start fresh makes a profile, and Explorer opens"):
          click("welcome", id="welcome.start-fresh")
          shows("explorer", id="explorer.list")
          amber("test -s .config/doma/doma.toml")
          assert amber("git -C .config/doma status --porcelain") == ""
          # Every new profile starts with these (docs/PROFILES.md), and one of them holds the profile itself.
          are_kept("~/Documents", "~/.config", "~/.local/state")

      with subtest("Two new folders are temporary"):
          fill("/home/amber/Sample", "Sample")
          fill("/home/amber/Scratch", "Scratch")
          [sample, scratch] = look("/home/amber/Sample", "/home/amber/Scratch")
          assert sample and scratch
          click("explorer", role="folder", name="Sample")
          shows("explorer", {"value": "temporary"}, id="explorer.persistence")
          photo("04-files")

      with subtest("Keep after restart in the menu keeps one of them"):
          click("explorer", which="right", role="folder", name="Sample")
          shows("explorer", id="explorer.keep-after-restart")
          photo("05-keep-after-restart")
          click("explorer", id="explorer.keep-after-restart")
          shows("explorer", {"value": "persistent"}, id="explorer.persistence")
          photo("06-kept")
          are_kept("~/Sample")
          assert "~/Scratch" not in kept(), kept()
          assert "~/Sample" in amber("cat .config/doma/*.toml")
          same(sample, look("/home/amber/Sample")[0], "right after the click")

      with subtest("Lock covers everything, and only the password opens it"):
          click("taskbar", id="taskbar.start")
          click("taskbar", id="menu.lock")
          shows("lock", {"focused": True}, id="lock.password")
          photo("07-locked")
          machine.send_chars("ember\n")
          shows("lock", {"value": "wrong"}, id="lock.message")
          machine.send_chars("amber\n")
          shows("lock", {"gone": True}, id="lock.password")
          shows("explorer", id="explorer.list")

      with subtest("After a restart, amber signs in and finds it, and the other one is gone"):
          first = restart()
          sign_in()
          same(sample, look("/home/amber/Sample")[0], "after a restart")
          assert look("/home/amber/Scratch") == [None]
          same(scratch, look(f"{OLD_ROOTS}/{first}/home/amber/Scratch")[0], "in the previous root")
          shows("explorer", id="explorer.list")
          click("explorer", role="folder", name="Sample")
          shows("explorer", {"value": "persistent"}, id="explorer.persistence")
          assert "welcome" not in [window["app"] for window in windows()]
          photo("08-after-the-restart")
    '';
}
