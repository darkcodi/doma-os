//! Search. Runs for the whole session, so that it is there at once.

use doma_search::app::{APP, Search};
use doma_search::live::Live;
use doma_search::sum::Notation;
use std::process::ExitCode;

fn main() -> ExitCode {
    // It knows the names of all entries of Doma Keys. The desktop still has to see which program it is, because it takes a choice in a window only from
    // the real Search.
    doma_toolkit::leaves_no_copy();
    doma_toolkit::run(APP, |start, cx| {
        Search::new(Live::new(), Notation::here(), &start, cx)
    })
}
