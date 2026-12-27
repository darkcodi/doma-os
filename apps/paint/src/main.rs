//! Paint.

use doma_paint::{APP, Paint};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, Paint::new)
}
