//! Covers the session until you sign in again.

use doma_lock::app::{INFO, LockScreen, Start};
use std::process::ExitCode;

/// Knows one password, for virtual screens. A release has nothing of it.
#[cfg(debug_assertions)]
#[path = "../examples/fake-checker.rs"]
mod fake_checker;
/// Changes that one.
#[cfg(debug_assertions)]
#[path = "../examples/fake-passwd.rs"]
mod fake_passwd;

fn main() -> ExitCode {
    // `doma screen stats` looks into programs on a virtual screen. No password of anybody is typed there.
    if std::env::var_os("DOMA_SCREEN").is_none() {
        doma_lock::secret::keep_out();
    }
    #[cfg(debug_assertions)]
    match std::env::args().nth(1).as_deref() {
        Some(doma_lock::checker::FAKE) => {
            fake_checker::main();
            return ExitCode::FAILURE;
        }
        Some(doma_lock::change::FAKE_SWAP | doma_lock::change::FAKE_STORE) => {
            fake_passwd::main();
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let mut tries = None;
    let ended = doma_toolkit::run(INFO, |_, cx| {
        let start = Start::here();
        tries = Some(start.tries.clone());
        LockScreen::start(start, cx)
    });
    if let Some(tries) = tries {
        tries.was_asked_to_end();
    }
    ended
}
