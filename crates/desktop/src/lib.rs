//! The private protocol between the compositor and Doma's own parts.
//!
//! Pictures and input of Doma's programs go over Wayland, like those of any other program. Everything else that only Doma's
//! own programs may see or ask for goes over `$XDG_RUNTIME_DIR/doma/desktop.sock`: one JSON object per line, named by its
//! `type`.
//!
//! [`ToCompositor`] has the lines that programs send, [`ToProgram`] the ones that the compositor sends. Both sides ask
//! questions. The asker picks the number in `request`, and the answer is always a [`Done`] with the same number.
//!
//! **Old and new programs meet on this socket** while the desktop is replaced. So lines, fields and values may be added and
//! never renamed or removed, and both sides ignore what they don't know.

mod client;
pub mod fake;
mod lines;
mod link;
mod server;

pub use client::*;
pub use lines::*;
pub use server::*;

/// The version in `hello` and `welcome`. It goes up only for a change that the other side can't ignore.
pub const VERSION: u32 = 1;

/// A longer line isn't read, so that a broken program can't fill the memory.
pub const LONGEST_LINE: usize = 16 * 1024 * 1024;
