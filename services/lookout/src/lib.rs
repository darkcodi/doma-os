//! What the looks of `doma-lookout` share. A timer of systemd starts the program once a day for each look, and it ends again.
//!
//! | File | What it does |
//! | --- | --- |
//! | `balloon` | Shows a balloon with buttons, and cleans text from strangers for it |
//! | `memory` | Remembers what was said and what is ignored, and when the last look was |
//! | `due` | Whether to look now: once a day, and on a battery only when it has to be |
//! | `copy` | Puts text on the clipboard without a window |
//! | `keys` | The look for keys that lie around, with `crates/loose-keys` |
//!
//! **A button still works when the program has long ended.** Its key is an address such as `doma:lookout/holes/ignore/…`. The program
//! with the balloons opens that by itself, and the session manager starts the app in the address with it. So a button of a look
//! either starts `doma-lookout` again, whose `main.rs` hands the address to the look, or opens an app: `doma:settings/…`.

pub mod balloon;
pub mod copy;
pub mod due;
pub mod keys;
pub mod memory;

use std::ffi::OsString;
use std::path::PathBuf;

/// The start of the addresses of a look: `doma:lookout/holes/`.
pub fn address(look: &str) -> String {
    format!("doma:lookout/{look}/")
}

/// Doma's own folder for what isn't in the profile, `~/.local/state/doma`.
pub fn state_folder(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name: &str| {
        get(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    set("DOMA_STATE")
        .or_else(|| Some(set("XDG_STATE_HOME")?.join("doma")))
        .or_else(|| Some(set("HOME")?.join(".local/state/doma")))
}
