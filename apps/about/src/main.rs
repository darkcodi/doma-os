//! Which Doma build and which profile are running, and the way to somebody else's desktop.

use doma_about::app::{APP, AboutApp};
use std::process::ExitCode;

fn main() -> ExitCode {
    // Before anything is opened that a decoder has no business with.
    if let Some(code) = doma_about::picture::run_as_decoder() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if doma_share::single::hand_over(APP.id, &args) {
        return ExitCode::SUCCESS;
    }
    doma_toolkit::run(APP, AboutApp::start)
}
