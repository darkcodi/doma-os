//! Start fresh, or open a profile.

use doma_welcome::app::{Here, INFO, WelcomeWindow};
use doma_welcome::service::Service;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    doma_toolkit::run_once(INFO, |start, cx| {
        WelcomeWindow::start(Here::find(), Arc::new(Service::default()), start, cx)
    })
}
