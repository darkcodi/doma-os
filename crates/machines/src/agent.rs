//! A program that runs as the owner, and the window in which Doma asks before it gets something.
//!
//! The program stands in for Claude Code. It is a shell that the owner has started in Terminal (`nix/tests/lib/agent.nix`). It does what is
//! written into a file, and says how that went.

use crate::boots::PATIENCE;
use crate::hands::{SOON, press, screen_settles, wait_for_window};
use crate::machine::quote;
use crate::run::machine;
use serde_json::json;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Only root and the window itself know what is in it, so a test looks for its process.
const WINDOW: &str = "pgrep -u doma-question -x doma-question";

/// Opens Terminal with the owner's shortcut, and starts the agent there with this line. In a terminal that a program opens, nothing counts as
/// typed.
pub fn agent_starts(line: &str) {
    press("meta_l-t");
    wait_for_window("terminal");
    screen_settles();
    machine().send_chars(format!("{line}\n"));
    machine().wait_until_succeeds_within("test -p /home/amber/agent-in", SOON);
}

/// Has the agent run something, and doesn't wait for the end.
pub fn agent_begins(command: &str) {
    machine().succeed("rm -f /home/amber/agent-code");
    machine().succeed(format!("echo {} > /home/amber/agent-in", quote(command)));
}

/// How it ended, and what it has printed. The file is there a moment before the code is in it, so an empty one says nothing yet.
pub fn agent_says() -> (i32, String) {
    let code = machine().wait_until_succeeds_within("grep . /home/amber/agent-code", PATIENCE);
    let said = machine().succeed("cat /home/amber/agent-out");
    (code.trim().parse().expect("a code"), said)
}

/// The same, for something that nobody has to click for.
pub fn agent(command: &str) -> (i32, String) {
    agent_begins(command);
    let said = agent_says();
    assert!(!is_asked(), "nobody should be asked about: {command}");
    said
}

/// Whether the window is there.
pub fn is_asked() -> bool {
    machine().execute(WINDOW).0 == 0
}

/// Waits for the window, and until it takes an answer. For the first 0.7 seconds, everything in it is gray (`apps/ask/src/guard.rs`). So it is
/// ready once nothing has changed for longer than that. If something else on the display goes on moving, that is no reason to wait any longer.
pub fn is_asked_soon() {
    machine().wait_until_succeeds_within(WINDOW, SOON);
    wait_for_window("ask");
    let step = json!({ "do": "settle", "quiet-ms": 800, "timeout-ms": 3000 });
    let request = json!({ "version": 1, "id": 1, "steps": [step] }).to_string();
    let command = format!("echo {} | runuser -u amber -- ask-screen", quote(&request));
    machine().execute(&command);
}

/// Waits for the window, and answers it with this key: `ret` for yes, `esc` for no.
pub fn answers(key: &str) {
    is_asked_soon();
    let begin = Instant::now();
    while begin.elapsed() < SOON {
        press(key);
        // A key that comes too early counts for nothing, and the next one has to wait for 1.5 seconds.
        let pressed = Instant::now();
        while pressed.elapsed() < Duration::from_secs(2) {
            if !is_asked() {
                return;
            }
            sleep(Duration::from_millis(100));
        }
    }
    machine().screenshot("99-what-was-wrong");
    panic!("the window doesn't take {key}");
}
