//! `doma-app-wizard FILE`. `doma-downloads open` starts it, one for each file.

use doma_app_wizard::app::{APP, AppWizard};

fn main() -> std::process::ExitCode {
    doma_toolkit::run(APP, AppWizard::new)
}
