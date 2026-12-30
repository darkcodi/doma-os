//! Notepad: a text in a window.
//!
//! ```text
//! doma-notepad [[--line=NUMBER] FILE…]
//! ```
//!
//! There is one Notepad in a session, with a window for each text. A second one hands over what it should open, and ends.

use std::process::ExitCode;

fn main() -> ExitCode {
    doma_limits::give_up("notepad");
    let files = std::env::args()
        .skip(1)
        .map(|file| doma_notepad::absolute(&file));
    doma_toolkit::run_once_with(doma_notepad::APP, files.collect(), |start, cx| {
        doma_notepad::Notepad::new(doma_notepad::Desktop::new(), start, cx)
    })
}
