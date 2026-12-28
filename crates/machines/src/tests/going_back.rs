//! Acceptance test 22 in docs/TESTING.md, "There and back": three versions of a computer, a visit to the first one in History,
//! and the way back. Systems really are switched, and nothing restarts. The first two have the same system and other apps.
//!
//! Going back by itself after a bad update, and starting an older version, are in `bad_update.rs`.

use doma_machines::*;

/// What is true of the running computer, and not only of its profile.
fn has(app: bool, service: bool, warm: bool) {
    has_program("foot", app, PATIENCE);
    let state = if service { "active" } else { "inactive" };
    machine().wait_until_succeeds_within(
        format!("systemctl show -P ActiveState sshd.service | grep -x {state}"),
        PATIENCE,
    );
    let light = if warm { "Warm" } else { "Off" };
    shows("taskbar", id("tray.night-light").is("value", light));
    menu_has("foot", app, PATIENCE);
}

/// **Go** in History, to the version that is selected.
fn go_to_harbor() {
    click("history", id("history.go"));
    let clicked = Instant::now();
    shows(
        "history",
        id("history.visiting").is("value", "Harbor").patience(BUILD),
    );
    let seconds = clicked.elapsed().as_secs_f32();
    log(&format!(
        "TIME on a visit {seconds:.1} s after the click on Go"
    ));
}

fn come_back() {
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
}

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    let boot = machine().succeed("cat /proc/sys/kernel/random/boot_id");

    subtest("The first version: a wallpaper");
    start_fresh();
    open_page("Appearance");
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    commit("Harbor");
    close_page();
    let one = running();

    subtest("The second one: an app");
    install_app("foot");
    app_is_installed("foot", APP);
    close("software", id("software.search"));
    commit("Terminal");
    assert_eq!(running(), one);

    subtest("The third one: a service, and a folder that is kept");
    open_page("Services");
    click("settings", id("settings.service.ssh"));
    shows("settings", id("settings.service.ssh").is("checked", true));
    close_page();
    activate();
    fill("/home/amber/Sample", "Sample");
    right_click("explorer", role("folder").name("Sample"));
    click("explorer", id("explorer.keep-after-restart"));
    shows(
        "explorer",
        id("explorer.persistence").is("value", "persistent"),
    );
    commit("Remote sign-in");
    let three = running();
    assert_ne!(three, one);
    has(true, true, false);

    subtest("One more setting, which isn't committed");
    open_page("Displays");
    click("settings", id("settings.sheet.1"));
    click("settings", id("settings.night-light.warm"));
    shows(
        "settings",
        id("settings.night-light.warm").is("checked", true),
    );
    close_page();
    has(true, true, true);
    let before = amber("cat .config/doma/doma.toml");
    // Somebody works in the kept folder the whole time, and would notice if it went away for a moment.
    machine().succeed(
        "systemd-run --quiet --uid=1000 --unit=at-work --setenv=PATH=/run/current-system/sw/bin bash -c \
         'exec > /home/amber/Sample/log; while sleep 0.2; do test -e /home/amber/Sample/notes.txt; echo $?; done'",
    );
    photo("01-the-newest");

    subtest("In History, the first version is one click away");
    open_app("history");
    shows(
        "history",
        id("history.version.0").is("name", "Remote sign-in"),
    );
    shows("history", id("history.version.2").is("name", "Harbor"));
    click("history", id("history.version.2"));
    photo("02-history");
    go_to_harbor();
    has(false, false, false);
    photo("03-on-a-visit");
    // The system from before the service. The first time, it is built, because Doma knows only the systems that it has built
    // itself, and this computer began with one.
    let visited = running();
    assert_ne!(visited, three);

    subtest("The second time, nothing has to be built");
    come_back();
    // The window hears of it when the profile is back, and the system comes right after that.
    has(true, true, true);
    assert_eq!(running(), three);
    click("history", id("history.version.2"));
    go_to_harbor();
    has(false, false, false);
    assert_eq!(running(), visited);

    subtest("And back, with everything as it was");
    come_back();
    has(true, true, true);
    photo("04-back");
    assert_eq!(running(), three);
    assert_eq!(
        amber("cat .config/doma/doma.toml"),
        before,
        "the change that wasn't committed"
    );
    let uncommitted = list(&status()["uncommitted"]);
    let keys: Vec<&str> = uncommitted
        .iter()
        .map(|change| text(&change["difference"]["key"]))
        .collect();
    assert_eq!(keys, ["night-light.on"]);
    assert_eq!(
        machine().succeed("cat /proc/sys/kernel/random/boot_id"),
        boot,
        "it restarted"
    );
    machine().succeed("systemctl stop at-work");
    let seen = amber("cat Sample/log");
    let seen: Vec<&str> = seen.split_whitespace().collect();
    assert!(
        seen.len() > 20 && seen.iter().all(|one| *one == "0"),
        "the kept folder was away: {seen:?}"
    );
}
