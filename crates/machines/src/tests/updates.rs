//! An update from start to end, the way its owner does it: Updates looks for new versions and says in plain words what they
//! change, and nothing else happens until the click on Update. That downloads them, builds the whole system with them and
//! starts what is in it. Stop ends it, and everything is as before. Then Update again, Activate, and the version before is in
//! History. At the end, versions that are older than Settings says go away, but never the way back.
//!
//! Only the internet is made up, see `nix/tests/lib/internet.nix`. Everything on Doma's side is what runs on every computer.

use doma_machines::*;

/// The version of foot in the running system, such as `foot-1.28.0`.
fn foot() -> String {
    let program = machine().succeed("readlink -f /run/current-system/sw/bin/foot");
    let package = program
        .split('/')
        .nth(3)
        .and_then(|folder| folder.split_once('-'));
    package
        .unwrap_or_else(|| panic!("foot is {program}"))
        .1
        .into()
}

/// The commit of nixpkgs that the profile names.
fn nixpkgs() -> String {
    let lock = json(&amber("cat .config/doma/flake.lock"));
    text(&lock["nodes"]["nixpkgs"]["locked"]["rev"]).into()
}

/// What Updates has found.
fn found() -> Value {
    json(&amber("cat .local/state/doma/updates.json"))
}

pub fn test() {
    let (old_foot, new_foot) = (
        format!("foot-{}", fact("old-version")),
        format!("foot-{}", fact("new-version")),
    );
    let (old_revision, new_revision) = (fact("old-revision"), fact("new-revision"));
    let runs_foot =
        |version: &str| format!("readlink -f /run/current-system/sw/bin/foot | grep -F {version}");
    machine().start_and_let_it_restart();
    started_after(1);
    let first = fact("first");

    subtest("A desktop with one version in History");
    start_fresh();
    assert_eq!(pending(), [""; 0]);
    open_app("settings");
    click("settings", id("settings.page.appearance"));
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    commit("Harbor");
    close("settings", id("settings.page.appearance"));
    assert_eq!((running(), foot()), (first.clone(), old_foot.clone()));

    subtest("A check finds the new version, says what it changes, and downloads nothing but that");
    open_app("updates");
    shows("updates", id("updates.title").is("name", "Not checked yet"));
    click("updates", id("updates.check"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "1 security fix")
            .patience(PATIENCE),
    );
    shows(
        "updates",
        id("updates.item.foot").is("value", fact("new-version")),
    );
    click("updates", id("updates.item.foot"));
    shows(
        "updates",
        id("updates.note").is("name", "Closes a known security hole."),
    );
    shows("updates", id("updates.install").is("disabled", false));
    photo("01-found");
    let found_first = found();
    let foot_line = &found_first["list"][0];
    assert_eq!(
        text(&foot_line["from"]),
        fact("old-version"),
        "{found_first}"
    );
    // What the made-up internet was asked for: neither the package set nor the list of what is in it.
    let downloads = || {
        let asked = machine().succeed("cat /var/log/nginx/access.log");
        let is_large = |line: &&str| line.contains("/archive/") || line.contains("packages.json");
        asked.lines().filter(is_large).count()
    };
    assert_eq!(downloads(), 0);
    let works = "pgrep -u amber -x nix || pgrep -G nixbld";
    machine().fail(works);
    let tried = "/home/amber/.local/state/doma/tried-update";
    machine().fail(format!("test -e {tried}"));

    subtest("Update downloads it, builds the system and can be stopped");
    click("updates", id("updates.install"));
    shows("updates", id("updates.stop").is("disabled", false));
    // Now Nix's own service is at work, for somebody who then goes away.
    wait_until(3 * BUILD, "nothing was built", || {
        machine().execute("pgrep -G nixbld").0 == 0
    });
    photo("02-getting");
    assert!(downloads() > 0);
    click("updates", id("updates.stop"));
    shows("updates", id("updates.title").is("name", "1 security fix"));
    shows("updates", id("updates.install").is("disabled", false));
    machine().wait_until_fails_within(works, Duration::from_secs(20));
    machine().fail(format!("test -e {tried}"));
    let after = found();
    assert_eq!(
        (&after["tested"], &after["trouble"], &after["list"][0]["to"]),
        (&json!(false), &Value::Null, &foot_line["to"]),
        "{after}"
    );
    assert_eq!(
        (running(), nixpkgs()),
        (first.clone(), old_revision.clone())
    );
    photo("03-stopped");

    subtest(
        "The next click goes on from there, tries it out and takes it, and Activate switches to it",
    );
    let before = downloads();
    click("updates", id("updates.install"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "Ready to activate")
            .patience(3 * BUILD),
    );
    assert_eq!(downloads(), before, "it was downloaded twice");
    assert_eq!(found()["tested"], true);
    let tried = machine().succeed(format!("readlink -f {tried}"));
    let tried = tried.trim();
    assert_eq!((running(), nixpkgs()), (first, new_revision.clone()));
    photo("04-ready");
    click("updates", id("updates.activate"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "Everything is up to date")
            .patience(BUILD),
    );
    photo("05-up-to-date");
    let updated = running();
    assert_eq!(updated, tried, "it isn't the one that was tried out");
    assert_eq!(foot(), new_foot);
    close("updates", id("updates.title"));
    assert_eq!(pending(), [""; 0]);
    commit("System update");
    open_app("foot");
    wait_for_window("foot");
    press("meta_l-q");

    subtest("The version before is in History, and so is the way back");
    open_app("history");
    shows(
        "history",
        id("history.version.0").is("name", "System update"),
    );
    click("history", id("history.version.1"));
    photo("06-history");
    click("history", id("history.go"));
    shows(
        "history",
        id("history.visiting").is("value", "Harbor").patience(BUILD),
    );
    machine().wait_until_succeeds_within(runs_foot(&old_foot), PATIENCE);
    assert_eq!(nixpkgs(), old_revision);
    photo("07-before-the-update");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
    machine().wait_until_succeeds_within(runs_foot(&new_foot), PATIENCE);
    assert_eq!((running(), nixpkgs()), (updated.clone(), new_revision));
    close("history", id("history.version.0"));

    subtest("Another version, and a restart into it");
    open_app("settings");
    click("settings", id("settings.page.services"));
    click("settings", id("settings.service.ssh"));
    shows("settings", id("settings.service.ssh").is("checked", true));
    close("settings", id("settings.service.ssh"));
    activate();
    commit("Remote sign-in");
    machine().succeed("sync");
    let last = *generations().keys().max().expect("no versions");
    restart_and_connect();
    started();
    sign_in();
    marked_good(last);
    assert_eq!(foot(), new_foot);

    subtest("Old versions go after the days in Settings, but never this one or the one before");
    let before = generations();
    assert!(
        before[&last] == (true, true) && before.len() >= 3,
        "{before:?}"
    );
    machine().succeed("systemctl stop systemd-timesyncd.service; date --set '+3 days'");
    open_app("settings");
    click("settings", id("settings.page.storage"));
    // Seven days aren't over yet.
    assert_eq!(generations(), before);
    click("settings", id("settings.storage.versions"));
    photo("08-days");
    click("settings", id("settings.storage.versions.1"));
    machine().wait_until_succeeds_within(
        "grep -Fx 'versions-days = 1' /home/amber/.config/doma/doma.toml",
        PATIENCE,
    );
    machine().wait_until_succeeds_within(
        "[ $(ls /boot/loader/entries/*.conf | wc -l) = 2 ]",
        PATIENCE,
    );
    let after = generations();
    assert!(
        after.len() == 2 && after[&last] == (true, true),
        "{before:?}, and then {after:?}"
    );
    let way_back = *after.keys().min().expect("no versions");
    let link = format!("readlink -f /nix/var/nix/profiles/system-{way_back}-link");
    assert_eq!(machine().succeed(link).trim(), updated);
    let numbers =
        |versions: &BTreeMap<u32, (bool, bool)>| -> Vec<u32> { versions.keys().copied().collect() };
    let menu = boot_menu();
    assert_eq!(menu.keys().copied().collect::<Vec<_>>(), numbers(&after));
    photo("09-tidy");

    subtest(
        "After starting the version before, the profile still has the newer one, and Doma shows the difference",
    );
    let profile = amber("cat .config/doma/doma.toml");
    // What choosing it in the boot menu does, and what the computer does by itself after a bad update.
    let entry = &boot_menu()[&way_back].0;
    machine().succeed(format!("bootctl set-oneshot {entry}.conf && sync"));
    restart_and_connect();
    started();
    assert_eq!(running(), updated);
    sign_in();
    assert_eq!(amber("cat .config/doma/doma.toml"), profile);
    let waiting = list(&status()["pending"]);
    let keys: Vec<&str> = waiting
        .iter()
        .map(|entry| text(&entry["difference"]["key"]))
        .collect();
    assert_eq!(keys, ["services.remote-sign-in"]);
    click("taskbar", id("taskbar.changes"));
    shows("changes", id("changes.activate").is("disabled", false));
    photo("10-side-by-side");
    // Nobody asked for it to be built again.
    assert_eq!(numbers(&generations()), numbers(&after));
    assert_eq!(running(), updated);
}
