//! Doma Keys, as a program.

use doma_keys_app::app::{APP, Keys};

fn main() -> std::process::ExitCode {
    // A click on **Copy** is a yes. A program of the owner could bring a desktop of its own that clicks by itself, and look into this one.
    doma_toolkit::only_in_the_session();
    doma_toolkit::run_once(APP, Keys::new)
}
