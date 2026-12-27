//! An update from start to end, the way its owner does it: Updates looks for new versions, says in plain words what they
//! change, builds the whole system with them and starts what is in it. Then Update, Activate, and the version before is in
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

    subtest("Updates finds the new version, says what it changes, and has tried it out");
    open_app("updates");
    shows("updates", id("updates.title").is("name", "Not checked yet"));
    click("updates", id("updates.check"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "1 security fix")
            .patience(3 * BUILD),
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
    // It is known at once, and tried out after that.
    wait_until(3 * BUILD, "the new version wasn't tried out", || {
        found()["tested"] == true
    });
    let found = found();
    assert_eq!(
        found["list"][0]["from"],
        fact("old-version").as_str(),
        "{found}"
    );
    let tried = amber("readlink -f .local/state/doma/tried-update");
    let tried = tried.trim();
    // Nothing has changed yet.
    assert_eq!(
        (running(), nixpkgs()),
        (first.clone(), old_revision.clone())
    );

    subtest("Update takes it into the profile and builds it, and Activate switches to it");
    click("updates", id("updates.install"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "Ready to activate")
            .patience(BUILD),
    );
    assert_eq!((running(), nixpkgs()), (first, new_revision.clone()));
    photo("02-ready");
    click("updates", id("updates.activate"));
    shows(
        "updates",
        id("updates.title")
            .is("name", "Everything is up to date")
            .patience(BUILD),
    );
    photo("03-up-to-date");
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
    photo("04-history");
    click("history", id("history.go"));
    shows(
        "history",
        id("history.visiting").is("value", "Harbor").patience(BUILD),
    );
    machine().wait_until_succeeds_within(runs_foot(&old_foot), PATIENCE);
    assert_eq!(nixpkgs(), old_revision);
    photo("05-before-the-update");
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
    photo("06-days");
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
    photo("07-tidy");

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
    photo("08-side-by-side");
    // Nobody asked for it to be built again.
    assert_eq!(numbers(&generations()), numbers(&after));
    assert_eq!(running(), updated);
}
