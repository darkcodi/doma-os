//! Known holes, as a program.

use doma_known_holes_app::app::{APP, KnownHoles};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, KnownHoles::new)
}
