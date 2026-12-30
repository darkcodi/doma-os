//! Doma Keys, as a program.

use doma_keys_app::app::{APP, Keys};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Keys::new)
}
