//! The confirmation prompt, as a program. The bus starts it.

use doma_confirm::app::{APP, Confirm};

fn main() -> std::process::ExitCode {
    doma_toolkit::run(APP, Confirm::new)
}
