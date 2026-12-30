//! Paint.

use doma_paint::{APP, Paint};

fn main() -> std::process::ExitCode {
    doma_limits::give_up("paint");
    doma_toolkit::run_once(APP, Paint::new)
}
