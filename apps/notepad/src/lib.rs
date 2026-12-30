//! Notepad: a text in a window, as in Windows 2000.
//!
//! | File | What it does |
//! | --- | --- |
//! | `format` | Encodings and line ends: from bytes to words and back, without losing one |
//! | `file` | Reads a file, and puts another text in its place, whole or not at all |
//! | `drafts` | Keeps what isn't saved yet, for after a crash |
//! | `outside` | The rest of the desktop: the dialog for files, the files used last, and keeping the computer on |
//! | `app` | The texts that are open, and what happens to them |
//! | `view` | The windows |
//!
//! The text itself, typing and undo are a [`Paper`](doma_toolkit::Paper) of the toolkit.

mod app;
mod drafts;
pub mod file;
pub mod format;
mod outside;
mod view;

pub use app::{APP, Notepad, TEXT};
pub use outside::{Answer, Ask, Desktop, Outside};

/// `--line=12` in front of a file puts the cursor there.
const LINE: &str = "--line=";

/// The one that runs already is in another folder, so `notes.txt` would mean something else there.
pub fn absolute(name: &str) -> String {
    if name.contains("://") || name.starts_with(LINE) {
        return name.into();
    }
    std::path::absolute(name)
        .map_or_else(|_| name.into(), |file| file.to_string_lossy().into_owned())
}
