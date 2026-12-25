//! History, as a program.

use doma_history_app::app::{APP, History};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, History::new)
}
