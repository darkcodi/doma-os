//! `doma-lookout`: one look after the owner's files, or what a button of its balloon leads to. `src/lib.rs` says how both work.

use doma_lookout::{holes, keys};
use std::process::ExitCode;

const HELP: &str = "Usage:
  doma-lookout holes [--now]    Looks for packages with known holes in the projects
  doma-lookout keys [--now]     Looks for keys that every program can read

Once a day is enough, so a second look on the same day ends at once. --now looks all the same.";

/// Everything that this program looks for. Each look is a module with a `run`, for the daily look, and `open`, for what is behind
/// `doma:lookout/<name>/` in the address of a button.
type Look = (
    &'static str,
    fn(now: bool) -> Result<(), String>,
    fn(what: &str) -> Result<(), String>,
);

const LOOKS: &[Look] = &[
    ("holes", holes::run, holes::open),
    ("keys", keys::run, keys::open),
];

fn main() -> ExitCode {
    doma_log::start("warn,doma=info");
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let look = |name: &str| LOOKS.iter().find(|look| look.0 == name);
    let done = match words[..] {
        [address] if address.starts_with("doma:lookout/") => address
            .strip_prefix("doma:lookout/")
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(name, what)| Some(look(name)?.2(what)))
            .unwrap_or_else(|| Err(format!("nothing is at {address}"))),
        [name] | [name, "--now"] if look(name).is_some() => look(name).unwrap().1(words.len() == 2),
        _ => {
            eprintln!("{HELP}");
            return ExitCode::FAILURE;
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            tracing::error!("{why}");
            ExitCode::FAILURE
        }
    }
}
