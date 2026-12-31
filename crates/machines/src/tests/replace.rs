//! Acceptance test 21 in docs/TESTING.md, on a real display: nothing of a locked session shows while another build of the desktop
//! takes its place, while the lock screen is killed and while the compositor is. Then the password opens it, and a terminal with a
//! half-written line is where it was.
//!
//! The system is switched before the replacement, as Activate does it. An open session that goes on with a really different Doma is
//! in `real_update.rs`.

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

/// Its process, and the program that this process is right now. It goes on as the one of the other build.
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
    let stay = ["explorer", "foot"];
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

/// What was open before: where it was, and the process of the terminal.
struct Open {
    places: BTreeMap<String, (Value, Value)>,
    terminal: String,
}

impl Open {
    fn now() -> Open {
        Open {
            places: places(),
            terminal: machine().succeed("pgrep -x foot"),
        }
    }

    fn is_still_there(&self) {
        wait_for_window("explorer");
        wait_for_window("foot");
        assert_eq!(places(), self.places);
        assert_eq!(machine().succeed("pgrep -x foot"), self.terminal);
    }
}

pub fn test() {
    machine().start();

    subtest("Explorer, and a terminal with a line that nobody has sent");
    start_fresh();
    open_app("foot");
    wait_for_window("foot");
    machine().send_chars("echo unsaved > typed");
    screen_settles();
    // The greeter's own services end some seconds after the sign-in. NixOS can't switch in just that moment.
    machine().succeed("systemctl stop user@$(id -u greeter).service");
    let before = Open::now();
    let (process, _) = session_manager();

    subtest("Another build takes over while the session is locked, and it stays covered");
    press("meta_l-l");
    shows("lock", id("lock.password").is("focused", true));
    nothing_shows();
    let next = fact("next");
    replace(&format!("{}/specialisation/next", running()), &next);
    nothing_shows();
    let manager = format!("{next}/bin/doma-session-manager");
    assert_eq!(session_manager(), (process, manager));
    shows("lock", id("lock.password").is("focused", true));
    machine().screenshot("01-locked");

    subtest("Without its lock screen, and without its compositor, it stays covered, too");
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
    machine().fail("test -e /home/amber/typed");
    bring(&["foot"]);
    machine().send_chars("\n");
    machine().wait_until_succeeds_within("grep -x unsaved /home/amber/typed", SOON);
}
