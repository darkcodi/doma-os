//! Device Manager, as a program.

use doma_devices::app::{APP, DeviceManager};

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(APP, DeviceManager::new)
}
