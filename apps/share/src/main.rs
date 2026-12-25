//! Review and hand over your setup.

use doma_share::app::{APP, ShareApp};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if doma_share::single::hand_over(APP.id, &args) {
        return ExitCode::SUCCESS;
    }
    doma_toolkit::run(APP, ShareApp::start)
}
