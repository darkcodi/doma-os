//! Search. Runs for the whole session, so that it is there at once.

use doma_search::app::{APP, Search};
use doma_search::live::Live;
use doma_search::sum::Notation;
use std::process::ExitCode;

fn main() -> ExitCode {
    doma_toolkit::run(APP, |start, cx| {
        Search::new(Live::new(), Notation::here(), &start, cx)
    })
}
