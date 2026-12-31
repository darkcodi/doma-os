//! The private protocol between the compositor and Doma's own parts.
//!
//! Pictures and input of Doma's programs go over Wayland, like those of any other program. Everything else that only Doma's
//! own programs may see or ask for goes over `$XDG_RUNTIME_DIR/doma/desktop.sock`: one JSON object per line, named by its
//! `type`.
//!
//! **Why a socket beside Wayland, and not an extension of it?** The session manager and the command line talk to the
//! compositor too, and show nothing. An older session manager has to understand a newer compositor and the other way round,
//! which lines with optional fields do by themselves. And a line can be read, written down and sent again by a person or a
//! test. Wayland keeps what it is good at. Places on the desktop come from `zwlr_layer_shell_v1` and the lock screen from
//! `ext_session_lock_v1`, both on a second Wayland socket, `doma/wayland-shell`, that offers them to nobody else.
//!
//! **Who gets in?** Whoever reaches a socket, and nobody by its name. Both are in a folder that only the owner can open, so an
//! app in a sandbox never sees them, and the session manager gives the compositor the two listening descriptors at its start.
//! What only the session manager may do depends on the process at the other end, as the kernel reports it.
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
pub mod several;
pub mod sight;

pub use client::*;
/// What the lines are made of. Whoever sends or reads them needs no other crate.
pub use doma_profile::{Clicks, Display, Pointing};
pub use doma_screens::protocol::{Node, Rect, Window};
pub use lines::*;
pub use server::*;

/// The version in `hello` and `welcome`. It goes up only for a change that the other side can't ignore.
pub const VERSION: u32 = 1;

/// A longer line isn't read, so that a broken program can't fill the memory.
pub const LONGEST_LINE: usize = 16 * 1024 * 1024;
