//! Security fixes and tested new versions.

use doma_updates_app::{APP, UpdatesApp};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, UpdatesApp::new)
}
