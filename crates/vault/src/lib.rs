//! The entries of Doma Keys, without a window, a service or a network.
//!
//! | File | What it does |
//! | --- | --- |
//! | `entry.rs` | One entry with its earlier values, and how two versions become one |
//! | `vault.rs` | All entries of this computer, and what opens them |
//! | `circle.rs` | The owner's computers and the 24 words: coming in, letting in, taking one off |
//! | `take_in.rs` | What comes from the other computers and what goes there, and the same thing twice |
//! | `set.rs` | The files that travel, and looking into them with nothing but the words |
//! | `keys.rs`, `seal.rs` | The key of the vault, and closing a file for everybody without it |
//! | `arrive.rs` | From the setup of a new computer to its first sign-in |
//! | `import.rs` | Takes in many entries at once. `doma-key-import` reads them out of files |
//! | `export.rs` | The whole set in one file, and a table that everybody can read |
//! | `cuts.rs` | Tests with a power cut after each file |
//! | `month.rs` | Tests with a month of bad luck on three computers |
//!
//! # How two computers come together
//!
//! Every computer has all entries. A Git repository is only where they meet: a set of sealed files, one for each entry,
//! with a name that says nothing. [`Vault::take_in`] gets that set, and [`Vault::to_send`] says what it should be
//! instead. In between, whoever carries the files needs no key, makes no decision, and is not trusted:
//!
//! - It can't read a file, make one, or give one the name of another.
//! - If it brings an older set, or leaves out a file, nothing is lost here, because this computer has it all. The owner
//!   hears of it, and the next exchange puts it back.
//! - **A computer that has just come in can't know better.** It sees who has written the set last, and when.

mod arrive;
mod circle;
#[cfg(test)]
mod cuts;
mod disk;
pub mod entry;
mod export;
mod import;
mod keys;
#[cfg(test)]
mod month;
mod seal;
mod set;
mod take_in;
pub mod twice;
mod vault;

pub use circle::{Asked, HostKey, Paper, Removed};
pub use entry::{COMMON, Elsewhere, Entry, ITEM, Stamp, Value};
pub use export::table;
pub use import::Imported;
pub use seal::{Closed, VaultKey, is_newer};
pub use set::{Files, Set, digest_of_all as checksum};
pub use take_in::Notice;
pub use vault::{NEEDED, Vault};

pub use doma_secrets::{Access, Asking, Drawer, InMemory, RecoveryKey, names_on};

/// Whether an entry is one of the owner, and not only for the vault. Also one that is deleted.
pub(crate) fn is_there(entry: &Entry) -> bool {
    !circle::is_for_the_vault(entry) && entry.became().is_none()
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What can go wrong, in sentences for the owner. None of them contains a secret.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(transparent)]
    Secrets(#[from] doma_secrets::Error),
    #[error("{path}: {error}")]
    Io {
        path: std::path::PathBuf,
        error: std::io::Error,
    },
    #[error("There are no keys in your repository yet.")]
    NothingThere,
    /// There are entries, and nothing that opens them. The 24 words do, see [`Vault::again`].
    #[error("The key of your vault is damaged. Your 24 words open it again.")]
    Damaged,
    #[error("There is no such entry any more.")]
    Gone,
    #[error("{0}")]
    Other(String),
}
