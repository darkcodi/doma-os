//! Covers the session until you sign in again.

use doma_lock::app::{INFO, LockScreen, Start};
use std::process::ExitCode;

fn main() -> ExitCode {
    doma_toolkit::run(INFO, |_, cx| LockScreen::start(Start::here(), cx))
}
