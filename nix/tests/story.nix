# The example of README.md on real computers, and acceptance test 3 in docs/TESTING.md, "Rebuild from Git".
#
# On `desktop`, its owner installs an app, gives it a shortcut, picks a wallpaper, commits, pushes, goes back in History and
# returns. Then that computer is switched off. `laptop` has never seen a profile. It opens the repository, and has the same
# desktop: the system is worked out and built there, from nothing but the commit.
#
# `home` is what else there is in the house: the router that gives out addresses, and a Git host with a bare repository.
#
# The app is a terminal, because Blender needs 4.8 GB. Its own files are on both disks already, in place of a package cache.
# The systems around it are built during the test.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  installed =
    computer:
    import ./lib/installed.nix {
      inherit
        inputs
        pkgs
        desktop
        computer
        ;
      apps = [ "foot" ];
    };
in
{
  name = "doma-story";
  nodes = {
    desktop = installed "desktop";
    laptop = installed "laptop";
    home =
      { config, lib, ... }:
      {
        virtualisation.memorySize = 512;
        networking.firewall.enable = false;
        services.dnsmasq = {
          enable = true;
          resolveLocalQueries = false;
          settings = {
            port = 0;
            interface = "eth1";
            dhcp-range = "192.168.1.100,192.168.1.200,12h";
          };
        };
        services.openssh = {
          enable = true;
          authorizedKeysFiles = lib.mkForce [ "/run/git-keys" ];
        };
        environment.systemPackages = [ pkgs.git ];
        users.groups.git = { };
        users.users.git = {
          isSystemUser = true;
          group = "git";
          home = "/srv/git";
          createHome = true;
          shell = "${pkgs.git}/bin/git-shell";
        };
      };
  };

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      REPOSITORY = "git@${nodes.home.networking.primaryIPAddress}:amber/profile.git"
      MESSAGE = "Set up my animation studio"
      WALLPAPER = "doma:harbor"
      machine = desktop


      def at(computer: Any) -> None:
          """From here on, everything happens on this computer. It hasn't been started yet."""
          global machine, witness
          machine, witness = computer, ""
          previous.clear()


      def git_host(command: str) -> str:
          return home.succeed(f"runuser -u git -- git -C /srv/git/amber/profile.git {command}").strip()


      def show_git_host_the_key() -> None:
          """Copy in Settings, and what people do then on the page of their Git host."""
          open_app("settings")
          click("settings", id="settings.page.git")
          # Doma makes one when it is needed for the first time.
          click("settings", id="settings.git.copy-key")
          shows("settings", {"name": "Copied"}, id="settings.git.copy-key")
          shows("settings", {"name": "Made by Doma, today"}, id="settings.git.key")
          key = machine.succeed("cat /home/amber/.ssh/doma_ed25519.pub").strip()
          home.succeed(f"echo {shlex.quote(key)} >> /run/git-keys")


      def menu_has(app: str, there: bool) -> None:
          """Waits until the menu of the taskbar offers this app, or doesn't any more. The system switches a moment after the
          profile."""
          click("taskbar", id="taskbar.start")
          click("taskbar", id="menu.apps")
          shows("taskbar", id="menu.changes")
          shows("taskbar", {"gone": not there}, patience=BUILD, id=f"menu.{app}")
          press("esc")
          press("esc")
          shows("taskbar", {"gone": True}, id="menu.settings")


      def opens_the_app() -> None:
          """Super + B, from wherever the keyboard is."""
          press("meta_l-b")
          wait_for_window("foot")


      def whole_setup() -> dict[str, Any]:
          """Every setting of this computer, as its profile has it."""
          answer = in_session("busctl --user --json=short call os.doma.Profile /os/doma/Profile os.doma.Profile1 Setup")
          found: dict[str, Any] = json.loads(json.loads(answer)["data"][0])
          return found


      home.start()
      home.wait_for_unit("sshd.service")
      home.succeed(
          "runuser -u git -- git init --quiet --bare --initial-branch=main /srv/git/amber/profile.git",
          "touch /run/git-keys",
      )
      desktop.start(allow_reboot=True)
      started(empty_roots=1)

      with subtest("Sign in, and start a profile"):
          start_fresh()
          photo("01-desktop")
          amber("mkdir -p Documents && echo private > Documents/letter.txt")
          installed = running()

      with subtest("Connect a private repository"):
          show_git_host_the_key()
          click("settings", id="settings.git.private")
          machine.send_chars(REPOSITORY + "\n")
          machine.wait_until_succeeds(f"grep -F {REPOSITORY} /home/amber/.config/doma/doma.toml", timeout=PATIENCE)
          photo("02-repository")
          close("settings", id="settings.git.private")
          commit("Connect my repository")

      with subtest("Install an app from Software, and watch it being built"):
          menu_has("foot", False)
          open_app("software")
          shows("software", {"focused": True}, id="software.search")
          machine.send_chars("foot")
          click("software", id="software.app.foot")
          click("software", id="software.install")
          shows("software", id="software.state")
          click("taskbar", id="taskbar.changes")
          shows("changes", patience=BUILD, id="changes.progress.software-apps-foot")
          photo("03-building")
          shows("changes", {"disabled": False}, patience=BUILD, id="changes.activate")
          photo("04-built")
          assert running() == installed

      with subtest("Activate, and it is in the menu"):
          click("changes", id="changes.activate")
          shows("changes", {"name": "Everything is active."}, patience=BUILD, id="changes.waiting")
          photo("05-active")
          close("changes", id="changes.message")
          close("software", id="software.search")
          assert running() != installed
          menu_has("foot", True)

      with subtest("Give it Super + B, and press that"):
          open_app("settings")
          click("settings", id="settings.page.shortcuts")
          click("settings", id="settings.shortcut.add")
          shows("settings", {"focused": True}, id="settings.shortcut.keys")
          press("meta_l-b")
          shows("settings", {"value": "Super+B"}, id="settings.shortcut.keys")
          click("settings", id="settings.shortcut.open")
          click("settings", id="settings.shortcut.open.foot")
          photo("06-shortcut")
          click("settings", id="settings.shortcut.save")
          shows("settings", {"gone": True}, id="settings.shortcut.keys")
          screen_settles()
          opens_the_app()
          photo("07-super-b")
          machine.send_chars("exit\n")

      with subtest("Change the wallpaper"):
          click("settings", id="settings.page.appearance")
          click("settings", id="settings.wallpaper.harbor")
          shows("settings", {"checked": True}, id="settings.wallpaper.harbor")
          shows("desktop", {"value": WALLPAPER}, id="desktop.wallpaper")
          photo("08-wallpaper")
          close("settings", id="settings.page.appearance")

      with subtest("Review three changes, commit them together and push"):
          click("taskbar", id="taskbar.changes")
          shows("changes", {"checked": True}, id="changes.change.app-foot")
          shows("changes", {"checked": True}, id="changes.change.cut-Super-B")
          shows("changes", {"checked": True, "name": "Wallpaper: Harbor"}, id="changes.change.wallpaper")
          click("changes", id="changes.show-diff")
          shows("changes", role="window", name="Diff")
          photo("09-the-changes")
          press("meta_l-q")
          shows("changes", {"gone": True}, role="window", name="Diff")
          click("changes", id="changes.message")
          machine.send_chars(MESSAGE)
          click("changes", id="changes.commit")
          shows("changes", {"name": "3 versions"}, id="changes.not-pushed")
          photo("10-committed")
          click("changes", id="changes.push")
          shows("changes", {"name": "Pushed just now."}, id="changes.not-pushed")
          photo("11-pushed")
          close("changes", id="changes.message")

      with subtest("The Git host has the commit, and nothing personal"):
          commit_id = git_host("rev-parse main")
          assert commit_id == amber("git -C .config/doma rev-parse HEAD").strip()
          assert git_host("log -1 --format=%s main") == MESSAGE
          changed = git_host("show --format= --name-only main").split()
          # The wallpaper is one of Doma's own, so no picture comes along.
          assert set(changed) == {"doma.toml"}, changed
          lines = [line for line in git_host("show --format= --unified=0 main -- doma.toml").splitlines() if line[0] in "+-"]
          print("\n".join(lines))
          for line in ['"foot"', 'keys = "Super+B"', f'"{WALLPAPER}"']:
              assert any(line in changed and changed[0] == "+" for changed in lines), line
          files = git_host("ls-tree -r --name-only main")
          assert "letter" not in files, files
          setup = whole_setup()
          studio = running()

      with subtest("In History, go to the version before, and return"):
          open_app("history")
          shows("history", {"name": MESSAGE}, id="history.version.0")
          click("history", id="history.version.1")
          click("history", id="history.go")
          shows("history", {"value": "Connect my repository"}, patience=BUILD, id="history.visiting")
          # Without one in the profile, it is the picture that comes with Doma.
          shows("desktop", {"value": "doma:lake"}, id="desktop.wallpaper")
          menu_has("foot", False)
          machine.fail("test -e /run/current-system/sw/bin/foot")
          photo("12-the-version-before")
          click("history", id="history.return")
          shows("history", {"gone": True}, patience=BUILD, id="history.visiting")
          shows("desktop", {"value": WALLPAPER}, id="desktop.wallpaper")
          menu_has("foot", True)
          assert running() == studio
          opens_the_app()
          photo("13-returned")
          desktop.shutdown()

      with subtest("A new laptop: sign in, and show the Git host its key"):
          at(laptop)
          laptop.start(allow_reboot=True)
          started(empty_roots=1)
          sign_in()
          shows("welcome", id="welcome.open-profile")
          menu_has("foot", False)
          show_git_host_the_key()
          close("settings", id="settings.git.copy-key")

      with subtest("Open the repository, and read what it would change"):
          click("welcome", id="welcome.open-profile")
          click("about", id="source.address")
          machine.send_chars(REPOSITORY)
          click("about", id="source.try")
          shows("about", {"disabled": False}, id="review.use")
          photo("14-a-new-laptop")
          click("about", id="review.use")
          click("about", id="alert.review")
          shows("about", {"disabled": False}, id="use.confirm")
          photo("15-the-review")

      with subtest("Use it here: the laptop builds the system from the commit, and switches to it"):
          before = running()
          click("about", id="use.confirm")
          shows("about", patience=BUILD, id="use.show-changes")
          photo("16-in-use-on-the-laptop")
          assert running() != before
          click("about", id="use.show-changes")
          shows("changes", {"name": "Everything is active."}, id="changes.waiting")
          close("changes", id="changes.message")
          where("about", id="use.cancel")
          press("meta_l-q")
          shows("about", {"gone": True}, id="use.cancel")
          close("about", id="review.name")

      with subtest("New laptop, same desktop"):
          shows("desktop", {"value": WALLPAPER}, id="desktop.wallpaper")
          menu_has("foot", True)
          opens_the_app()
          photo("17-super-b-on-the-laptop")
          there = whole_setup()
          different = [part for part in setup if there[part] != setup[part]]
          assert not different, "\n".join(f"{part}: {there[part]} here, {setup[part]} there" for part in different)
          # It goes on with the same versions, and only has something to add: itself.
          assert amber("git -C .config/doma rev-parse HEAD").strip() == commit_id
          assert [change["difference"]["key"] for change in status()["uncommitted"]] == ["computers.laptop"]
          machine.fail("test -e /home/amber/Documents/letter.txt")

      with subtest("And it stays that way after a restart"):
          machine.succeed("sync")
          studio = running()
          restart_and_connect()
          started()
          assert running() == studio
          sign_in()
          shows("desktop", {"value": WALLPAPER}, id="desktop.wallpaper")
          opens_the_app()
          photo("18-after-a-restart")
    '';
}
