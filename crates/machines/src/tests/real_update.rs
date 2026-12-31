//! Acceptance test 23 in docs/TESTING.md, "A new desktop under open windows", with two versions of Doma: from the last release,
//! with the programs that people have, to this source, and back. Everything else swaps Doma for a copy of itself (`replace.rs`), so
//! only here do two versions meet. There is work in the windows that nobody has saved.
//!
//! The system is switched before each replacement, as Activate and History do it. That they then have the desktop replaced is tested
//! in `services/profile-service/tests/visits.rs`, and how an update is found and brought in `updates.rs` beside it.

use doma_machines::*;

const SESSION: &str = "os.doma.Session /os/doma/Session os.doma.Session1";
/// The windows that are open. The last one isn't Doma's.
const APPS: [&str; 4] = ["explorer", "notepad", "terminal", "foot"];

/// Opens an app as the Start menu does.
fn open(app: &str) {
    in_session(format!(
        "busctl --user call {SESSION} Open sass {app} 0 \"\""
    ));
}

/// The folder with Doma's programs in the running system.
fn build() -> String {
    let program = machine().succeed("readlink -f /run/current-system/sw/bin/doma-compositor");
    let folder = program.trim().strip_suffix("/bin/doma-compositor");
    folder
        .unwrap_or_else(|| panic!("the compositor is {program}"))
        .into()
}

/// Everything about the windows that has to stay as it is, the one in front first.
fn desk() -> Vec<Value> {
    let mut all = windows();
    all.retain(|window| APPS.contains(&text(&window["app"])));
    let keys = ["app", "title", "bounds", "active", "visible", "maximized"];
    let of = |window: &Value| {
        keys.iter()
            .map(|key| (*key, window[*key].clone()))
            .collect()
    };
    all.iter().map(of).collect()
}

/// The terminals, and what runs in them.
fn processes() -> String {
    let list = machine().succeed("pgrep -xl 'foot|doma-terminal|cat'");
    assert_eq!(list.lines().count(), 4, "{list}");
    list
}

/// The system and the desktop of another version take over. Every window stays where it is, and what runs in it goes on.
fn go_to(system: &str) {
    let (before, desk_before, processes_before) = (build(), desk(), processes());
    assert_eq!(desk_before.len(), APPS.len(), "{desk_before:?}");
    greeter_is_over();
    machine().succeed(format!("{system}/bin/switch-to-configuration test >&2"));
    let build = build();
    assert_ne!(build, before, "it has the same programs");
    in_session(format!(
        "busctl --user --timeout=90 call {SESSION} Replace s {build}"
    ));
    let runs = in_session(format!("busctl --user get-property {SESSION} Build"));
    assert_eq!(runs.trim(), format!("s \"{build}\""));
    desktop_is_up("amber");
    // Doma's own apps come back one after the other.
    let begin = Instant::now();
    while desk() != desk_before && begin.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(desk(), desk_before);
    assert_eq!(processes(), processes_before);
    let locked = in_session(format!("busctl --user get-property {SESSION} Locked"));
    assert_eq!(locked.trim(), "b false");
}

/// Has a program write down what is typed, and begins a line that it doesn't get yet. `programs` is how many run then.
fn begin_line(command: &str, line: &str, programs: u32) {
    machine().send_chars(format!("{command}\n"));
    let there = format!("[ $(pgrep -xc cat) = {programs} ]");
    machine().wait_until_succeeds_within(there, PATIENCE);
    machine().send_chars(line);
    // Otherwise the last letters would go to the next window.
    screen_settles();
}

/// Ends the line that was begun in a terminal, and its program gets the whole one.
fn end_line(file: &str, line: &str) {
    machine().send_chars(" and ended\n");
    let line = quote(&format!("{line} and ended"));
    machine().wait_until_succeeds_within(format!("grep -Fx {line} /home/amber/{file}"), PATIENCE);
}

pub fn test() {
    let (old, new) = (fact("old"), fact("new"));
    machine().start_and_let_it_restart();
    started_after(1);
    assert_eq!(running(), old);

    subtest("The last release, with work in its windows that nobody has saved");
    start_fresh();
    open("notepad");
    shows("notepad", id("notepad.text").is("focused", true));
    machine().send_chars("bread");
    shows("notepad", id("notepad.text").is("value", "bread"));
    open("terminal");
    shows("terminal", id("terminal.screen").is("focused", true));
    begin_line("cat > own", "begun in Terminal", 1);
    open("foot");
    allow_everything();
    wait_for_window("foot");
    // Bash calls every terminal the same.
    let command = "printf '\\033]2;Notes\\007'; cat > typed";
    begin_line(command, "begun in foot", 2);
    photo("01-the-release");

    subtest("This source takes over. All windows are where they were, and typing goes on");
    go_to(&new);
    end_line("typed", "begun in foot");
    bring(&["terminal"]);
    end_line("own", "begun in Terminal");
    bring(&["notepad"]);
    machine().send_chars(", milk");
    shows("notepad", id("notepad.text").is("value", "bread, milk"));

    subtest("And back to the release, with the same windows");
    go_to(&old);
    machine().send_chars(" and eggs");
    shows(
        "notepad",
        id("notepad.text").is("value", "bread, milk and eggs"),
    );
    bring(&["foot"]);
    machine().send_chars("still here");
    end_line("typed", "still here");
    photo("02-back");
}
