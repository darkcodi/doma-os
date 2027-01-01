//! Doma Keys, as a program.

use doma_keys_app::app::{APP, Keys};

fn main() -> std::process::ExitCode {
    // It has a value in it for a minute.
    doma_toolkit::lets_nobody_look();
    doma_toolkit::run_once(APP, Keys::new)
}
