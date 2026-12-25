//! Your changes, as a program.

use doma_tray::app::{APP, Tray};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Tray::new)
}
