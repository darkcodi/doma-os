//! Keys that lie around: finds keys and passwords in the owner's files, says which there are, and moves them into Doma Keys.
//!
//! ```text
//! doma-lookout keys ──► look ──► list ──► a balloon, only for new ones
//!                                 │
//!             the window loose-keys, `doma keys lying` ──► a move, Protect the file, Don't warn again
//! ```
//!
//! - [`places`]: where programs are known to keep their keys, and where nobody has to look.
//! - `walk`: goes through the home folder, without following a link and without waiting for anything.
//! - [`look`](mod@look): reads what is new since the last time, and puts it into the list.
//! - [`list`]: the list on the disk. **It never has a key in it,** only the place, the kind, the date and a salted checksum.
//! - [`way`]: what the program that uses a key needs after a move, and what stays in the file. The table is there.
//! - [`kinds`]: takes the keys out of a file, for each kind of file in its own way.
//! - [`moving`]: the move itself. A key is in Doma Keys and compared before anything is taken out of the file.
//! - [`helpers`]: what AWS and Docker expect of a program that gives them a key.
//! - [`outside`]: Doma Keys and Protected files, as this crate sees them, and [`vault`]: the real Doma Keys.
//!
//! Whatever is in the files comes from strangers: names, links, pipes in place of files, and content.

pub mod helpers;
pub mod kinds;
pub mod list;
pub mod look;
pub mod moving;
pub mod outside;
pub mod places;
mod read;
mod tracked;
pub mod vault;
mod walk;
pub mod way;
pub mod words;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

/// A key in memory. It never prints itself, and its place is wiped when nobody needs it any more.
pub use doma_keys::Secret;
pub use list::{Key, List};
pub use look::{Limits, look};
pub use way::Way;
