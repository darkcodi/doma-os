//! Services, as a program.

use doma_services::app::{APP, Services};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Services::new)
}
