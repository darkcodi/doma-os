//! Covers the session until you sign in again.

use doma_lock::app::{INFO, LockScreen, Start};
use std::process::ExitCode;

/// Knows one password, for virtual screens. A release has nothing of it.
#[cfg(debug_assertions)]
#[path = "../examples/fake-checker.rs"]
mod fake_checker;

fn main() -> ExitCode {
    // `doma screen stats` looks into programs on a virtual screen. No password of anybody is typed there.
    if std::env::var_os("DOMA_SCREEN").is_none() {
        doma_lock::secret::keep_out();
    }
    #[cfg(debug_assertions)]
    if std::env::args().nth(1).as_deref() == Some(doma_lock::checker::FAKE) {
        fake_checker::main();
        return ExitCode::FAILURE;
    }
    doma_toolkit::run(INFO, |_, cx| LockScreen::start(Start::here(), cx))
}
