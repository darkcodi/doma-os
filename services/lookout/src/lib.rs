//! What the looks of `doma-lookout` share. A timer of systemd starts the program once a day for each look, and it ends again.
//!
//! | File | What it does |
//! | --- | --- |
//! | `balloon` | Shows a balloon with buttons, and cleans text from strangers for it |
//! | `memory` | Remembers what was said and what is ignored, and when the last look was |
//! | `due` | Whether to look now: once a day, and on a battery only when it has to be |
//! | `copy` | Puts text on the clipboard without a window |
//! | `holes` | The look for packages with known holes |
//! | `keys` | The look for keys that lie around, with `crates/loose-keys` |
//!
//! **A button still works when the program has long ended.** Its key is an address such as `doma:lookout/holes/ignore/…`. The program
//! with the balloons opens that by itself, and the session manager starts the app in the address with it. So a button of a look
//! either starts `doma-lookout` again, whose `main.rs` hands the address to the look, or opens an app: `doma:settings/…`.

pub mod balloon;
pub mod copy;
pub mod due;
pub mod holes;
pub mod keys;
pub mod memory;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The start of the addresses of a look: `doma:lookout/holes/`.
pub fn address(look: &str) -> String {
    format!("doma:lookout/{look}/")
}

/// Files and folders that only some programs may open (docs/PROTECTED_FILES.md). A look leaves them out: the kernel would refuse them anyway, and
/// the owner would hear of a program that wants to open all of it.
pub fn closed(home: &Path) -> Vec<PathBuf> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let closed = runtime
        .ok()
        .and_then(|runtime| runtime.block_on(doma_guard::files::closed(home)));
    closed.unwrap_or_default()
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

/// Anything as a part of an address, on one line and in plain letters: `a b` is `a%20b`.
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                escaped.push(byte.into());
            }
            _ => escaped.push_str(&format!("%{byte:02X}")),
        }
    }
    escaped
}

/// The other way round. What is no such sign stays as it is.
pub fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| first == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_back_from_an_address() {
        for text in ["RUSTSEC-2026-0740 /home/me/a b", "ä\n%41%\u{202e}<>&?#", ""] {
            let escaped = escape(text);
            assert!(escaped.is_ascii() && !escaped.contains([' ', '\n', '<']));
            assert_eq!(unescape(&escaped), text);
        }
        assert_eq!(unescape("%4"), "%4");
    }
}
