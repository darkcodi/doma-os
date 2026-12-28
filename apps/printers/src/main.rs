//! Printers, as a program.

use doma_printers::app::{APP, Printers};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Printers::new)
}
