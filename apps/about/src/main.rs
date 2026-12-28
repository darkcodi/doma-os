//! Which Doma build and which profile are running, and the way back to everything from the owner's repository.

use doma_about::app::{APP, AboutApp};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if doma_about::single::hand_over(APP.id, &args) {
        return ExitCode::SUCCESS;
    }
    doma_toolkit::run(APP, AboutApp::start)
}
