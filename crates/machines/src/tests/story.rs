//! The example of README.md on real computers, and acceptance test 3 in docs/TESTING.md, "Rebuild from Git".
//!
//! On `desktop`, its owner installs an app, gives it a shortcut, picks a wallpaper, commits, pushes, goes back in History and
//! returns. Then that computer is switched off. `laptop` has never seen a profile. It opens the repository, and has the same
//! desktop: the system is worked out and built there, from nothing but the commit.

use doma_machines::*;

const MESSAGE: &str = "Set up my animation studio";
const WALLPAPER: &str = "doma:harbor";

fn git_host(command: &str) -> String {
    let git = "runuser -u git -- git -C /srv/git/amber/profile.git";
    let printed = machine_named("home").succeed(format!("{git} {command}"));
    printed.trim().into()
}

/// Copy in Settings, and what people do then on the page of their Git host.
fn show_git_host_the_key() {
    open_app("settings");
    click("settings", id("settings.page.git"));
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

/// Waits until the menu of the taskbar offers this app, or doesn't any more. The system switches a moment after the profile.
fn menu_has(app: &str, there: bool) {
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.apps"));
    shows("taskbar", id("menu.changes"));
    let line = id(format!("menu.{app}"));
    shows("taskbar", line.is("gone", !there).patience(BUILD));
    press("esc");
    press("esc");
    shows("taskbar", id("menu.settings").is("gone", true));
}

/// Super + B, from wherever the keyboard is.
fn opens_the_app() {
    press("meta_l-b");
    wait_for_window("foot");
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
    machine().wait_until_succeeds_within(
        format!("grep -F {repository} /home/amber/.config/doma/doma.toml"),
        PATIENCE,
    );
    photo("02-repository");
    close("settings", id("settings.git.private"));
    commit("Connect my repository");

    subtest("Install an app from Software, and watch it being built");
    menu_has("foot", false);
    open_app("software");
    shows("software", id("software.search").is("focused", true));
    machine().send_chars("foot");
    click("software", id("software.app.foot"));
    click("software", id("software.install"));
    shows("software", id("software.state"));
    click("taskbar", id("taskbar.changes"));
    shows(
        "changes",
        id("changes.progress.software-apps-foot").patience(BUILD),
    );
    photo("03-building");
    shows(
        "changes",
        id("changes.activate").is("disabled", false).patience(BUILD),
    );
    photo("04-built");
    assert_eq!(running(), installed);

    subtest("Activate, and it is in the menu");
    click("changes", id("changes.activate"));
    shows(
        "changes",
        id("changes.waiting")
            .is("name", "Everything is active.")
            .patience(BUILD),
    );
    photo("05-active");
    close("changes", id("changes.message"));
    close("software", id("software.search"));
    assert_ne!(running(), installed);
    menu_has("foot", true);

    subtest("Give it Super + B, and press that");
    open_app("settings");
    click("settings", id("settings.page.shortcuts"));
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
    click("settings", id("settings.page.appearance"));
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    wallpaper_is(WALLPAPER);
    photo("08-wallpaper");
    close("settings", id("settings.page.appearance"));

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
    click("changes", id("changes.message"));
    machine().send_chars(MESSAGE);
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
    assert_eq!(changed, BTreeSet::from(["doma.toml"]));
    let diff = git_host("show --format= --unified=0 main -- doma.toml");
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
    let studio = running();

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
    menu_has("foot", false);
    machine().fail("test -e /run/current-system/sw/bin/foot");
    photo("12-the-version-before");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
    wallpaper_is(WALLPAPER);
    menu_has("foot", true);
    assert_eq!(running(), studio);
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
    menu_has("foot", false);
    show_git_host_the_key();
    close("settings", id("settings.git.copy-key"));

    subtest("Open the repository, and read what it would change");
    click("welcome", id("welcome.open-profile"));
    click("about", id("source.address"));
    machine().send_chars(&repository);
    click("about", id("source.try"));
    shows("about", id("review.use").is("disabled", false));
    photo("14-a-new-laptop");
    click("about", id("review.use"));
    click("about", id("alert.review"));
    shows("about", id("use.confirm").is("disabled", false));
    photo("15-the-review");

    subtest("Use it here: the laptop builds the system from the commit, and switches to it");
    let before = running();
    click("about", id("use.confirm"));
    shows("about", id("use.show-changes").patience(BUILD));
    photo("16-in-use-on-the-laptop");
    assert_ne!(running(), before);
    click("about", id("use.show-changes"));
    shows(
        "changes",
        id("changes.waiting").is("name", "Everything is active."),
    );
    close("changes", id("changes.message"));
    place("about", id("use.cancel"));
    press("meta_l-q");
    shows("about", id("use.cancel").is("gone", true));
    close("about", id("review.name"));

    subtest("New laptop, same desktop");
    wallpaper_is(WALLPAPER);
    menu_has("foot", true);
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
    // It goes on with the same versions, and only has something to add: itself.
    assert_eq!(amber("git -C .config/doma rev-parse HEAD").trim(), version);
    let uncommitted: Vec<Value> = list(&status()["uncommitted"])
        .iter()
        .map(|change| change["difference"]["key"].clone())
        .collect();
    assert_eq!(uncommitted, ["computers.laptop"]);
    machine().fail("test -e /home/amber/Documents/letter.txt");

    subtest("And it stays that way after a restart");
    machine().succeed("sync");
    let studio = running();
    restart_and_connect();
    started();
    assert_eq!(running(), studio);
    sign_in();
    wallpaper_is(WALLPAPER);
    opens_the_app();
    photo("18-after-a-restart");
}
