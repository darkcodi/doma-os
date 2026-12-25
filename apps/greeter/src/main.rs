//! Signs you in, before any session exists.

use doma_greeter::app::{GreeterScreen, INFO, Start};
use std::process::ExitCode;

fn main() -> ExitCode {
    doma_toolkit::run(INFO, |_, cx| GreeterScreen::start(Start::here(), cx))
}
