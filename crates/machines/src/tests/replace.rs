//! Acceptance tests 17, 21 and 23 in docs/TESTING.md, on a real display: another build of the desktop takes over while Explorer
//! and two terminals with half-written lines stay open, also while the session is locked. One is Doma's own, which goes over to
//! the next desktop by itself, and the app proxy brings Foot there. The lock screen and the compositor
//! are killed while it is locked. And a display layout that nobody confirms goes back.
//!
//! The system is switched before each replacement, as Activate does it. That Activate then has the desktop replaced is tested
//! in `services/profile-service/tests/visits.rs`.

use doma_machines::*;

const SESSION: &str = "os.doma.Session /os/doma/Session os.doma.Session1";

/// A property of the session manager.
fn of_session(what: &str) -> String {
    let answer = in_session(format!("busctl --user get-property {SESSION} {what}"));
    answer.trim().into()
}

fn replace(system: &str, build: &str) {
    machine().succeed(format!("{system}/bin/switch-to-configuration test >&2"));
    in_session(format!(
        "busctl --user --timeout=90 call {SESSION} Replace s {build}"
    ));
    assert_eq!(of_session("Build"), format!("s \"{build}\""));
    desktop_is_up("amber");
    // The profile service comes from the same build, and says that nothing of it is still to come.
    let service =
        in_session("systemctl --user show --property=MainPID --value doma-profile-service");
    let command = machine().succeed(format!("cat /proc/{}/cmdline", service.trim()));
    assert!(
        command.starts_with(&format!("{build}/bin/")),
        "the profile service is {command}"
    );
    let pending = pending();
    assert!(
        !pending.contains(&"The rest of the Doma update".into()),
        "{pending:?}"
    );
}

/// Its process, and the program that this process is right now.
fn session_manager() -> (String, String) {
    let bus = "org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus";
    let answer = in_session(format!(
        "busctl --user call {bus} GetConnectionUnixProcessID s os.doma.Session"
    ));
    let process = answer.split_whitespace().last().unwrap_or_default();
    let program = machine().succeed(format!("readlink -f /proc/{process}/exe"));
    (process.into(), program.trim().into())
}

/// Where the windows of apps are, by app.
fn places() -> BTreeMap<String, (Value, Value)> {
    let mut windows = windows();
    let stay = ["explorer", "foot", "terminal"];
    windows.retain(|window| stay.contains(&text(&window["app"])));
    let place = |window: &Value| (window["bounds"].clone(), window["maximized"].clone());
    windows
        .iter()
        .map(|window| (text(&window["app"]).to_owned(), place(window)))
        .collect()
}

/// The session is covered, whether there is a lock screen right now or not.
fn nothing_shows() {
    assert_eq!(of_session("Locked"), "b true");
    let mut seen = windows();
    seen.retain(|window| window["visible"] == true && window["app"] != "lock");
    assert!(seen.is_empty(), "behind the lock screen: {:?}", apps(&seen));
}

/// What was open before a replacement: where it was, and the processes of the terminals.
struct Open {
    places: BTreeMap<String, (Value, Value)>,
    terminals: String,
}

impl Open {
    fn now() -> Open {
        Open {
            places: places(),
            terminals: Open::terminals(),
        }
    }

    fn terminals() -> String {
        machine().succeed("pgrep -x foot && pgrep -x doma-terminal")
    }

    fn is_still_there(&self) {
        wait_for_window("explorer");
        wait_for_window("foot");
        wait_for_window("terminal");
        assert_eq!(places(), self.places);
        assert_eq!(Open::terminals(), self.terminals);
    }
}

pub fn test() {
    let (one, two) = (fact("one"), fact("two"));
    machine().start();
    started();

    subtest("Explorer, and two terminals with a line that nobody has sent");
    start_fresh();
    open_app("terminal");
    wait_for_window("terminal");
    shows("terminal", id("terminal.screen").is("focused", true));
    machine().send_chars("echo unsent > own");
    screen_settles();
    open_app("foot");
    wait_for_window("foot");
    machine().send_chars("echo unsaved > typed");
    // `wl-copy` has the keyboard for a moment, and would get the last letters on a busy computer.
    screen_settles();
    in_session("sh -c 'WAYLAND_DISPLAY=wayland-doma-0 wl-copy copied'");
    // The greeter's own services end some seconds after the sign-in. NixOS can't switch in just that moment.
    machine().wait_until_succeeds_within(
        "! systemctl is-active user@$(id -u greeter).service",
        PATIENCE,
    );
    let before = Open::now();
    let (process, program) = session_manager();
    photo("01-before");

    subtest("Another build takes over, and everything is where it was");
    let system = running();
    replace(&format!("{system}/specialisation/next"), &two);
    before.is_still_there();
    let next = format!("{two}/bin/doma-session-manager");
    assert_eq!(session_manager(), (process.clone(), next));
    // The one from before has the terminal. New apps go through the other one.
    let proxies = machine().succeed("pgrep -x doma-app-proxy");
    assert_eq!(proxies.split_whitespace().count(), 2, "{proxies}");
    assert_eq!(
        in_session("sh -c 'WAYLAND_DISPLAY=wayland-doma-0 wl-paste -n'"),
        "copied"
    );
    machine().fail("test -e /home/amber/typed || test -e /home/amber/own");
    photo("02-after");

    subtest("Back to the one before while the session is locked");
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.lock"));
    shows("lock", id("lock.password").is("focused", true));
    nothing_shows();
    replace(&system, &one);
    nothing_shows();
    assert_eq!(session_manager(), (process, program));
    shows("lock", id("lock.password").is("focused", true));
    photo("03-locked");

    subtest("Without its lock screen, and without its compositor, the session stays covered");
    for program in ["doma-lock", "doma-composito"] {
        machine().succeed(format!("pkill -KILL {program}"));
        desktop_is_up("amber");
        nothing_shows();
        shows("lock", id("lock.password").is("focused", true));
        nothing_shows();
    }
    machine().send_chars("ember\n");
    shows("lock", id("lock.message").is("value", "wrong"));
    nothing_shows();

    subtest("The password opens it, and the line is still there");
    machine().send_chars("amber\n");
    shows("lock", id("lock.password").is("gone", true));
    before.is_still_there();
    assert_eq!(of_session("Locked"), "b false");
    photo("04-open");
    // On a busy computer, the terminal comes back after Explorer, and then Explorer is the active one.
    if wait_for_window("foot")["active"] != true {
        press("meta_l-tab");
    }
    machine().send_chars("\n");
    machine().wait_until_succeeds_within("grep -x unsaved /home/amber/typed", PATIENCE);
    // Foot lies on the other one.
    machine().send_chars("exit\n");
    machine().wait_until_succeeds_within("! pgrep -x foot", PATIENCE);
    screen_settles();
    if wait_for_window("terminal")["active"] != true {
        press("meta_l-tab");
    }
    machine().send_chars("\n");
    machine().wait_until_succeeds_within("grep -x unsent /home/amber/own", PATIENCE);

    subtest("A layout that nobody confirms goes back");
    open_page("Displays");
    let scale = || id("settings.displays.scale");
    shows("settings", scale().is("value", "100%"));
    click("settings", scale());
    click("settings", id("settings.displays.scale.3"));
    shows("settings", id("settings.displays.trial.more"));
    photo("05-trial");
    shows(
        "settings",
        id("settings.displays.trial.more").is("gone", true),
    );
    shows("settings", scale().is("value", "100%"));
    machine().fail("grep -r scale /home/amber/.config/doma --include=*.toml");
}
