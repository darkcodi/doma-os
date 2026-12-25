//! Tap `Super` and type. Runs for the whole session, so that it is there at once.

use doma_search::app::{APP, Search};
use doma_search::live::Live;
use doma_search::sum::Notation;
use std::process::ExitCode;

fn main() -> ExitCode {
    let language = ["LC_ALL", "LC_NUMERIC", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let notation = Notation::for_language(&language);
    doma_toolkit::run(APP, move |start, cx| {
        Search::new(Live::new(), notation, &start, cx)
    })
}
