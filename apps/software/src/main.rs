//! Find, try, install and remove apps.

use doma_software::{APP, Software};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Software::new)
}
