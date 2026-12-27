//! Task Manager, as a program.

use doma_processes::{Asked, end};
use doma_tasks::app::{APP, TaskManager};
use doma_tasks::outside::END;
use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words.first().is_some_and(|word| word == END) {
        return as_root(&words[1..]);
    }
    doma_toolkit::run_once(APP, TaskManager::new)
}

/// Ends processes that only root may end. Task Manager starts itself like this with `sudo`: `--end first 702 1830`, or `now`
/// in place of `first`, with the number and the start of each.
fn as_root(words: &[String]) -> ExitCode {
    let asked = match words.first().map(String::as_str) {
        Some("first") => Asked::First,
        Some("now") => Asked::No,
        _ => return ExitCode::FAILURE,
    };
    for one in words[1..].chunks(2) {
        let [pid, start] = one else {
            return ExitCode::FAILURE;
        };
        let (Ok(pid), Ok(start)) = (pid.parse(), start.parse()) else {
            return ExitCode::FAILURE;
        };
        if let Err(error) = end(pid, start, asked) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
