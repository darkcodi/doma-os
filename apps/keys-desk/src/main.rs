//! `doma-keys-desk`: what Doma Keys shows on the desktop. The session starts it, and it stays.

use doma_keys_desk::{APP, Desk};
use std::process::ExitCode;

fn main() -> ExitCode {
    // It starts nothing and needs no internet.
    doma_limits::give_up("keys-desk");
    // A click in here gives a password away. So it has to be one of the real desktop, and no other program may get in.
    doma_toolkit::only_in_the_session();
    doma_toolkit::run(APP, |_, cx| Desk::start(cx))
}
