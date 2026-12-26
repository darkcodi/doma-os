//! Your changes, as a program.

use doma_changes::app::{APP, YourChanges};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, YourChanges::new)
}
