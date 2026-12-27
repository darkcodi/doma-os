//! Event Viewer, as a program.

use doma_events::app::{APP, Viewer};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Viewer::new)
}
