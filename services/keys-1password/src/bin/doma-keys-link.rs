//! See `services/keys-1password/src/link.rs`. **1Password shows the name of this program when it asks the owner.**

use doma_keys::door::folder;
use doma_keys_1password::link::run;
use doma_one_password::app::Places;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Unlike every other program of Doma Keys, this one stays readable: 1Password looks up in `/proc` who has connected.
    doma_log::start("warn,doma=info");
    let Some(folder) = folder() else {
        tracing::info!("On this screen, there is no Doma Keys.");
        // If it ended, the session would start it again and again.
        loop {
            std::thread::park();
        }
    };
    match run(&folder.join("owner"), &Places::of_this_computer()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            tracing::warn!("Doma Keys doesn't take this for its way to 1Password: {why}");
            ExitCode::FAILURE
        }
    }
}
