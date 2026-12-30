//! A simple calculator.

use doma_calculator::{APP, CalculatorApp};

fn main() -> std::process::ExitCode {
    doma_limits::give_up("calculator");
    doma_toolkit::run_once(APP, CalculatorApp::new)
}
