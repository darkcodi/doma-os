//! The example of README.md on real computers, and acceptance test 3 in docs/TESTING.md, "Rebuild from Git".
//!
//! On `desktop`, its owner installs an app, gives it a shortcut, picks a wallpaper, commits, pushes, goes back in History and
//! returns. Then that computer is switched off. `laptop` has never seen a profile. It opens the repository, and has the same
//! desktop, from nothing but the commit. Nothing of it needs another system, so neither of the two builds one.

use doma_machines::*;

const MESSAGE: &str = "Set up my animation studio";
const WALLPAPER: &str = "doma:harbor";
/// Where the repository has the apps and settings of `desktop`.
const SETUP: &str = "hosts/desktop/doma.toml";

pub fn git_host(command: &str) -> String {
    let git = "runuser -u git -- git -C /srv/git/amber/profile.git";
    let printed = machine_named("home").succeed(format!("{git} {command}"));
    printed.trim().into()
}

/// Copy in Control Panel, and what people do then on the page of their Git host.
pub fn show_git_host_the_key() {
    open_page("Git");
    // Doma makes one when it is needed for the first time.
    click("settings", id("settings.git.copy-key"));
    shows("settings", id("settings.git.copy-key").is("name", "Copied"));
    shows(
        "settings",
        id("settings.git.key").is("name", "Made by Doma, today"),
    );
    let key = machine().succeed("cat /home/amber/.ssh/doma_ed25519.pub");
    machine_named("home").succeed(format!("echo {} >> /run/git-keys", quote(key.trim())));
}

/// Super + B, from wherever the keyboard is. The session hears of a new shortcut a moment after it was saved, and on a busy
/// computer that can be seconds. So whoever presses it too early does so again.
fn opens_the_app() {
    let is_there = || windows().iter().any(|window| window["app"] == "foot");
    for _ in 0..3 {
        press("meta_l-b");
        let pressed = std::time::Instant::now();
        while pressed.elapsed() < SOON / 3 {
            if is_there() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    panic!("Super + B opens nothing");
}

/// Every setting of this computer, as its profile has it.
fn whole_setup() -> Value {
    profile_service("Setup")
}

fn wallpaper_is(value: &str) {
    shows("desktop", id("desktop.wallpaper").is("value", value));
}

pub fn test() {
    let (home, desktop, laptop) = (
        machine_named("home"),
        machine_named("desktop"),
        machine_named("laptop"),
    );
    let repository = format!("git@{}:amber/profile.git", fact("git host"));

    home.start();
    home.wait_for_unit("sshd.service");
    home.succeed(
        "runuser -u git -- git init --quiet --bare --initial-branch=main /srv/git/amber/profile.git",
    );
    home.succeed("touch /run/git-keys");
    at(&desktop);
    desktop.start_and_let_it_restart();
    started_after(1);

    subtest("Sign in, and start a profile");
    start_fresh();
    photo("01-desktop");
    amber("mkdir -p Documents && echo private > Documents/letter.txt");
    let installed = running();

    subtest("Connect a private repository");
    show_git_host_the_key();
    click("settings", id("settings.git.private"));
    machine().send_chars(format!("{repository}\n"));
    machine()
        .wait_until_succeeds_within(format!("grep -F {repository} {}", profile_file()), PATIENCE);
    photo("02-repository");
    close_page();
    commit("Connect my repository");

    subtest("Install an app from Software, and it is in the menu");
    menu_has("foot", false, PATIENCE);
    install_app("foot");
    photo("03-on-its-way");
    app_is_installed("foot", APP);
    photo("04-installed");
    click("taskbar", id("taskbar.changes"));
    shows(
        "changes",
        id("changes.waiting").is("name", "Everything is active."),
    );
    photo("05-active");
    close("changes", id("changes.message"));
    close("software", id("software.search"));
    menu_has("foot", true, PATIENCE);
    assert_eq!(running(), installed);

    subtest("Give it Super + B, and press that");
    open_page("Shortcuts");
    click("settings", id("settings.shortcut.add"));
    shows("settings", id("settings.shortcut.keys").is("focused", true));
    press("meta_l-b");
    shows(
        "settings",
        id("settings.shortcut.keys").is("value", "Super+B"),
    );
    click("settings", id("settings.shortcut.open"));
    click("settings", id("settings.shortcut.open.foot"));
    photo("06-shortcut");
    click("settings", id("settings.shortcut.save"));
    shows("settings", id("settings.shortcut.keys").is("gone", true));
    screen_settles();
    opens_the_app();
    photo("07-super-b");
    machine().send_chars("exit\n");

    subtest("Change the wallpaper");
    close_page();
    open_page("Appearance");
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    wallpaper_is(WALLPAPER);
    photo("08-wallpaper");
    close_page();

    subtest("Review three changes, commit them together and push");
    click("taskbar", id("taskbar.changes"));
    shows("changes", id("changes.change.app-foot").is("checked", true));
    shows(
        "changes",
        id("changes.change.cut-Super-B").is("checked", true),
    );
    shows(
        "changes",
        id("changes.change.wallpaper")
            .is("checked", true)
            .is("name", "Wallpaper: Harbor"),
    );
    click("changes", id("changes.show-diff"));
    shows("changes", role("window").name("Diff"));
    photo("09-the-changes");
    press("meta_l-q");
    shows("changes", role("window").name("Diff").is("gone", true));
    write_into("changes", id("changes.message"), MESSAGE);
    click("changes", id("changes.commit"));
    shows("changes", id("changes.not-pushed").is("name", "3 versions"));
    photo("10-committed");
    click("changes", id("changes.push"));
    shows(
        "changes",
        id("changes.not-pushed").is("name", "Pushed just now."),
    );
    photo("11-pushed");
    close("changes", id("changes.message"));

    subtest("The Git host has the commit, and nothing personal");
    let version = git_host("rev-parse main");
    assert_eq!(version, amber("git -C .config/doma rev-parse HEAD").trim());
    assert_eq!(git_host("log -1 --format=%s main"), MESSAGE);
    let changed = git_host("show --format= --name-only main");
    // The wallpaper is one of Doma's own, so no picture comes along.
    let changed: BTreeSet<&str> = changed.split_whitespace().collect();
    assert_eq!(changed, BTreeSet::from([SETUP]));
    let diff = git_host(&format!("show --format= --unified=0 main -- {SETUP}"));
    let lines: Vec<&str> = diff
        .lines()
        .filter(|line| line.starts_with(['+', '-']))
        .collect();
    log(&lines.join("\n"));
    for line in [
        r#""foot""#,
        r#"keys = "Super+B""#,
        &format!(r#""{WALLPAPER}""#),
    ] {
        let added = |change: &&str| change.starts_with('+') && change.contains(line);
        assert!(lines.iter().any(added), "{line}");
    }
    let files = git_host("ls-tree -r --name-only main");
    assert!(!files.contains("letter"), "{files}");
    let setup = whole_setup();

    subtest("In History, go to the version before, and return");
    open_app("history");
    shows("history", id("history.version.0").is("name", MESSAGE));
    click("history", id("history.version.1"));
    click("history", id("history.go"));
    shows(
        "history",
        id("history.visiting")
            .is("value", "Connect my repository")
            .patience(BUILD),
    );
    // Without one in the profile, it is the picture that comes with Doma.
    wallpaper_is("doma:lake");
    menu_has("foot", false, PATIENCE);
    has_program("foot", false, PATIENCE);
    photo("12-the-version-before");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
    wallpaper_is(WALLPAPER);
    menu_has("foot", true, PATIENCE);
    assert_eq!(running(), installed);
    let apps = app_set();
    opens_the_app();
    photo("13-returned");
    desktop.shutdown();

    subtest("A new laptop: sign in, and show the Git host its key");
    at(&laptop);
    forget_starts();
    laptop.start_and_let_it_restart();
    started_after(1);
    sign_in();
    shows("welcome", id("welcome.open-profile"));
    menu_has("foot", false, PATIENCE);
    show_git_host_the_key();
    close_page();

    subtest("Open the repository, and read what it would change");
    click("welcome", id("welcome.open-profile"));
    write_into("about", id("source.address"), &repository);
    photo("14-a-new-laptop");
    click("about", id("source.go"));
    shows(
        "about",
        id("use.confirm").is("disabled", false).patience(SOON),
    );
    photo("15-the-review");

    subtest("Restore it: the laptop gets the app, and its system does for this commit");
    let before = running();
    click("about", id("use.confirm"));
    shows("about", id("use.show-changes").patience(BUILD));
    photo("16-in-use-on-the-laptop");
    assert_eq!(running(), before);
    // The same apps are the same set on every computer.
    assert_eq!(app_set(), apps);
    click("about", id("use.show-changes"));
    shows(
        "changes",
        id("changes.waiting").is("name", "Everything is active."),
    );
    close("changes", id("changes.message"));
    close("about", id("use.cancel"));

    subtest("New laptop, same desktop");
    wallpaper_is(WALLPAPER);
    menu_has("foot", true, PATIENCE);
    opens_the_app();
    photo("17-super-b-on-the-laptop");
    let here = whole_setup();
    let different: Vec<String> = setup
        .as_object()
        .expect("a setup has parts")
        .iter()
        .filter(|(part, there)| here.get(part) != Some(there))
        .map(|(part, there)| format!("{part}: {} here, {there} there", here[part]))
        .collect();
    assert!(different.is_empty(), "{}", different.join("\n"));
    // It goes on with the same versions. What it may add is what it is built of, in the place of the one before.
    assert_eq!(amber("git -C .config/doma rev-parse HEAD").trim(), version);
    let uncommitted: Vec<Value> = list(&status()["uncommitted"])
        .iter()
        .map(|change| change["difference"]["key"].clone())
        .collect();
    let its_own = |key: &Value| {
        text(key).starts_with("computers.desktop") || text(key).starts_with("hardware")
    };
    assert!(uncommitted.iter().all(its_own), "{uncommitted:?}");
    machine().fail("test -e /home/amber/Documents/letter.txt");

    subtest("And it stays that way after a restart");
    machine().succeed("sync");
    restart_and_connect();
    started();
    assert_eq!((running(), app_set()), (before, apps));
    sign_in();
    wallpaper_is(WALLPAPER);
    opens_the_app();
    photo("18-after-a-restart");
}
