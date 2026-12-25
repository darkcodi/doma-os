# Acceptance test 4 in docs/TESTING.md and "Third-party apps" in docs/ARCHITECTURE.md, on a real display with real programs:
# Firefox takes text, a file from Doma's dialog and the answer to a notification, and an older app runs through X11. Then
# Firefox sees one window of another app until the owner stops it, until that window closes, and until the screen locks.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  site = "http://localhost:8000";
in
{
  name = "doma-third-party";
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
      # Firefox takes more than all of Doma.
      virtualisation.memorySize = lib.mkForce 3072;
      environment.systemPackages = [
        pkgs.foot
        pkgs.wl-clipboard
        pkgs.xterm
      ];
      programs.firefox = {
        enable = true;
        # Its own questions are none of Doma's business.
        policies = {
          DisableTelemetry = true;
          DontCheckDefaultBrowser = true;
          OverrideFirstRunPage = "";
          OverridePostUpdatePage = "";
          SkipTermsOfUse = true;
          Homepage = {
            URL = site;
            StartPage = "homepage";
          };
          Permissions.Notifications.Allow = [ site ];
          Preferences = {
            "media.navigator.permission.disabled".Value = true;
            "dom.webnotifications.actions.enabled".Value = true;
            "browser.aboutwelcome.enabled".Value = false;
          };
        };
      };
      systemd.services.page = {
        wantedBy = [ "multi-user.target" ];
        serviceConfig.ExecStart = "${pkgs.python3Minimal}/bin/python3 -I ${./lib/page/serve.py} ${./lib/page} /run/said";
      };
    };

  testScript =
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      def said(what: str, *more: Any) -> list[Any]:
          """Waits until the page says this. Returns all of what it said, and forgets everything."""
          end = time.monotonic() + SOON
          while time.monotonic() < end:
              lines = [json.loads(line) for line in machine.succeed("cat /run/said").splitlines()]
              for line in lines:
                  if line[: 1 + len(more)] == [what, *more]:
                      machine.succeed("truncate -s 0 /run/said")
                      return line
              time.sleep(0.2)
          raise AssertionError(f"The page never said {what} {more}, but {lines}")


      def on_page(x: float, y: float) -> tuple[float, float]:
          """A place on the page, with Firefox in front."""
          bring("org.mozilla.firefox", "firefox")
          window = next(window for window in windows() if "firefox" in window["app"].lower())
          return window["bounds"]["x"] + x, window["bounds"]["y"] + above + y


      def bring(*apps: str) -> None:
          """Comes to the front by its line in the Deskbar, unless it is there."""
          window = next(window for window in windows() if window["app"] in apps)
          if not window["active"]:
              click("deskbar", name=window["title"])
          # A key that is faster than the Deskbar would go to the window that was in front, and `Super+Q` close that one.
          end = time.monotonic() + SOON
          while not any(window["active"] for window in windows() if window["app"] in apps):
              assert time.monotonic() < end, f"{apps} doesn't come to the front"
              time.sleep(0.1)


      def press_on_page(y: float) -> None:
          point(on_page(100, y))
          button("left")


      def share(title: str) -> None:
          press_on_page(220)
          click("portal", role="list-item", name=title)
          click("portal", id="share-screen.share")
          said("sees")
          shows("deskbar", {"value": f"Firefox sees {title}"}, id="tray.sharing")


      def nobody_sees_anything() -> None:
          said("ended")
          shows("deskbar", {"gone": True}, id="tray.sharing")
          machine.fail("runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 pw-dump | grep -F doma-screen")


      machine.start()
      started()

      with subtest("Firefox starts, knows that the desktop is light, and takes text"):
          start_fresh()
          machine.succeed("echo 'Dear Ben' > /home/amber/letter.txt && chown amber: /home/amber/letter.txt")
          open_app("firefox")
          _, light, above = said("open")
          assert light, "Firefox thinks that the desktop is dark"
          press_on_page(40)
          machine.send_chars("Hello from Doma")
          said("typed", "Hello from Doma")
          photo("01-firefox")

      with subtest("It gets a file through Doma's dialog, which stays in front of it"):
          press_on_page(100)
          click("portal", id="chooser.place.Home")
          click("portal", name="letter.txt")
          dialog = next(window for window in windows() if window["app"] == "portal")
          assert dialog.get("parent"), "the dialog belongs to no window"
          photo("02-file")
          click("portal", id="chooser.accept")
          assert said("chosen") == ["chosen", "letter.txt", "Dear Ben\n"]

      with subtest("Somebody answers its notification"):
          press_on_page(160)
          end = time.monotonic() + SOON
          while not (shown := [w["app"] for w in windows() if w["app"].startswith("notifications")]):
              assert time.monotonic() < end, "there is no notification"
              time.sleep(0.1)
          click(shown[0], role="button", name="Of course")
          said("answered", "yes")

      with subtest("An older app runs through X11"):
          in_session("sh -c 'busctl --user call ${"os.doma.Session /os/doma/Session os.doma.Session1"} Open sass xterm 0 \"\"'")
          wait_for_window("XTerm")
          machine.send_chars("echo $DISPLAY > older\n")
          machine.wait_until_succeeds("grep : /home/amber/older", timeout=PATIENCE)
          close("XTerm")

      with subtest("Firefox sees one window, and the owner stops it"):
          open_app("foot")
          wait_for_window("foot")
          machine.send_chars("PS1='$ '; printf '\\033]2;Notes\\007'; clear\n")
          share("Notes")
          # The display is never quiet from here on: a sign in Firefox's own tab goes up and down.
          machine.screenshot("03-shared")
          # What happens in another window is none of its business, and what happens in this one shows.
          press_on_page(40)
          machine.succeed("truncate -s 0 /run/said")
          machine.send_chars("x")
          machine.wait_until_succeeds("grep typed /run/said", timeout=PATIENCE)
          # A new picture would be there within a tenth of this.
          time.sleep(2)
          machine.fail("grep sees /run/said")
          bring("foot")
          machine.send_chars("echo shown\n")
          said("sees")
          click("deskbar", id="tray.sharing")
          click("deskbar", id="tray.sharing.stop.1")
          nobody_sees_anything()

      with subtest("Locking the screen ends it, and unlocking doesn't bring it back"):
          share("Notes")
          click("deskbar", id="deskbar.menu")
          click("deskbar", id="deskbar.menu.lock")
          shows("lock", {"focused": True}, id="lock.password")
          machine.send_chars("amber\n")
          shows("lock", {"gone": True}, id="lock.password")
          nobody_sees_anything()

      with subtest("Closing the window ends it"):
          share("Notes")
          bring("foot")
          press("meta_l-q")
          nobody_sees_anything()
          photo("04-over")
    '';
}
