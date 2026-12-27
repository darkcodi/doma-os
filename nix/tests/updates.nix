# An update from start to end, the way its owner does it: Updates looks for new versions, says in plain words what they
# change, builds the whole system with them and starts what is in it. Then Update, Activate, and the version before is in
# History. At the end, versions that are older than Settings says go away, but never the way back.
#
# Only the internet is made up, see `lib/internet.nix`. Everything on Doma's side is what runs on every computer.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  internet = import ./lib/internet.nix { inherit inputs pkgs; };
in
{
  name = "doma-updates";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    apps = [ "foot" ];
    installedApps = [ "foot" ];
    inherit (internet.old) revision;
    more = internet.module;
  };

  testScript =
    { nodes, ... }:
    builtins.readFile ./lib/boots.py
    + builtins.readFile ./lib/hands.py
    + builtins.readFile ./lib/versions.py
    + ''


      def foot() -> str:
          return machine.succeed("readlink -f /run/current-system/sw/bin/foot").split("/")[3].partition("-")[2]


      def nixpkgs() -> str:
          lock = json.loads(amber("cat .config/doma/flake.lock"))
          found: str = lock["nodes"]["nixpkgs"]["locked"]["rev"]
          return found


      machine.start(allow_reboot=True)
      started(empty_roots=1)
      first = "${nodes.machine.system.build.installed}"

      with subtest("A desktop with one version in History"):
          start_fresh()
          assert pending() == [], pending()
          open_app("settings")
          click("settings", id="settings.page.appearance")
          click("settings", id="settings.wallpaper.harbor")
          shows("settings", {"checked": True}, id="settings.wallpaper.harbor")
          commit("Harbor")
          close("settings", id="settings.page.appearance")
          assert (running(), foot()) == (first, "foot-${internet.old.version}")

      with subtest("Updates finds the new version, says what it changes, and has tried it out"):
          open_app("updates")
          shows("updates", {"name": "Not checked yet"}, id="updates.title")
          click("updates", id="updates.check")
          shows("updates", {"name": "1 security fix"}, patience=3 * BUILD, id="updates.title")
          shows("updates", {"value": "${internet.new.version}"}, id="updates.item.foot")
          click("updates", id="updates.item.foot")
          shows("updates", {"name": "Closes a known security hole."}, id="updates.note")
          shows("updates", {"disabled": False}, id="updates.install")
          photo("01-found")


          def found() -> dict[str, Any]:
              return json.loads(amber("cat .local/state/doma/updates.json"))


          # It is known at once, and tried out after that.
          until(lambda: found()["tested"], "the new version wasn't tried out", 3 * BUILD)
          assert found()["list"][0]["from"] == "${internet.old.version}", found()
          tried = amber("readlink -f .local/state/doma/tried-update").strip()
          # Nothing has changed yet.
          assert (running(), nixpkgs()) == (first, "${internet.old.revision}")

      with subtest("Update takes it into the profile and builds it, and Activate switches to it"):
          click("updates", id="updates.install")
          shows("updates", {"name": "Ready to activate"}, patience=BUILD, id="updates.title")
          assert (running(), nixpkgs()) == (first, "${internet.new.revision}")
          photo("02-ready")
          click("updates", id="updates.activate")
          shows("updates", {"name": "Everything is up to date"}, patience=BUILD, id="updates.title")
          photo("03-up-to-date")
          updated = running()
          assert updated == tried, f"{updated} isn't {tried}, which was tried out"
          assert foot() == "foot-${internet.new.version}"
          close("updates", id="updates.title")
          assert pending() == [], pending()
          commit("System update")
          open_app("foot")
          wait_for_window("foot")
          press("meta_l-q")

      with subtest("The version before is in History, and so is the way back"):
          open_app("history")
          shows("history", {"name": "System update"}, id="history.version.0")
          click("history", id="history.version.1")
          photo("04-history")
          click("history", id="history.go")
          shows("history", {"value": "Harbor"}, patience=BUILD, id="history.visiting")
          machine.wait_until_succeeds(
              "readlink -f /run/current-system/sw/bin/foot | grep -F foot-${internet.old.version}", timeout=PATIENCE
          )
          assert nixpkgs() == "${internet.old.revision}"
          photo("05-before-the-update")
          click("history", id="history.return")
          shows("history", {"gone": True}, patience=BUILD, id="history.visiting")
          machine.wait_until_succeeds(
              "readlink -f /run/current-system/sw/bin/foot | grep -F foot-${internet.new.version}", timeout=PATIENCE
          )
          assert (running(), nixpkgs()) == (updated, "${internet.new.revision}")
          close("history", id="history.version.0")

      with subtest("Another version, and a restart into it"):
          open_app("settings")
          click("settings", id="settings.page.services")
          click("settings", id="settings.service.ssh")
          shows("settings", {"checked": True}, id="settings.service.ssh")
          close("settings", id="settings.service.ssh")
          activate()
          commit("Remote sign-in")
          machine.succeed("sync")
          last = max(generations())
          restart_and_connect()
          started()
          sign_in()
          marked_good(last)
          assert foot() == "foot-${internet.new.version}"

      with subtest("Old versions go after the days in Settings, but never this one or the one before"):
          before = generations()
          assert before[last] == (True, True) and len(before) >= 3, before
          machine.succeed("systemctl stop systemd-timesyncd.service; date --set '+3 days'")
          open_app("settings")
          click("settings", id="settings.page.storage")
          # Seven days aren't over yet.
          assert generations() == before
          click("settings", id="settings.storage.versions")
          photo("06-days")
          click("settings", id="settings.storage.versions.1")
          machine.wait_until_succeeds("grep -Fx 'versions-days = 1' /home/amber/.config/doma/doma.toml", timeout=PATIENCE)
          machine.wait_until_succeeds("[ $(ls /boot/loader/entries/*.conf | wc -l) = 2 ]", timeout=PATIENCE)
          after = generations()
          assert len(after) == 2 and after[last] == (True, True), (before, after)
          way_back = min(after)
          assert machine.succeed(f"readlink -f /nix/var/nix/profiles/system-{way_back}-link").strip() == updated
          assert set(boot_menu()) == set(after)
          photo("07-tidy")

      with subtest("After starting the version before, the profile still has the newer one, and Doma shows the difference"):
          profile = amber("cat .config/doma/doma.toml")
          # What choosing it in the boot menu does, and what the computer does by itself after a bad update.
          machine.succeed(f"bootctl set-oneshot {boot_menu()[way_back][0]}.conf && sync")
          restart_and_connect()
          started()
          assert running() == updated
          sign_in()
          assert amber("cat .config/doma/doma.toml") == profile
          assert [entry["difference"]["key"] for entry in status()["pending"]] == ["services.remote-sign-in"], pending()
          click("taskbar", id="taskbar.changes")
          shows("changes", {"disabled": False}, id="changes.activate")
          photo("08-side-by-side")
          # Nobody asked for it to be built again.
          assert set(generations()) == set(after) and running() == updated
    '';
}
