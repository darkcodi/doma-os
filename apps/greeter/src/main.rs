//! Signs you in, before any session exists.

use doma_greeter::app::{GreeterScreen, INFO, Start};
use std::process::ExitCode;

fn main() -> ExitCode {
    // `doma screen stats` looks into programs on a virtual screen. No password of anybody is typed there.
    if std::env::var_os("DOMA_SCREEN").is_none() {
        doma_lock::secret::keep_out();
    }
    doma_toolkit::run(INFO, |_, cx| GreeterScreen::start(Start::here(), cx))
}
