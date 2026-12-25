//! Covers the session until you sign in again.

use doma_lock::app::{INFO, LockScreen, Start};
use std::process::ExitCode;

fn main() -> ExitCode {
    // `doma screen stats` looks into programs on a virtual screen. No password of anybody is typed there.
    if std::env::var_os("DOMA_SCREEN").is_none() {
        doma_lock::secret::keep_out();
    }
    doma_toolkit::run(INFO, |_, cx| LockScreen::start(Start::here(), cx))
}
