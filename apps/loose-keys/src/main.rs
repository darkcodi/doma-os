//! Keys in your files, as a program.

use doma_loose_keys_app::app::{APP, LooseKeys};

fn main() -> std::process::ExitCode {
    doma_limits::give_up("loose-keys");
    doma_toolkit::run_once(APP, LooseKeys::new)
}
