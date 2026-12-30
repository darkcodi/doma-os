//! The entries of Doma Keys, without a window, a service or a network.
//!
//! | File | What it does |
//! | --- | --- |
//! | `entry.rs` | One entry with its earlier values, and how two versions become one |
//! | `seal.rs` | Closes a file for everybody without the key of the vault |
//! | `vault.rs` | All entries of this computer, and what it exchanges with the owner's other ones |
//! | `import.rs` | Takes in many entries at once. `doma-key-import` reads them out of files |
//! | `export.rs` | A copy that only the recovery key opens, and a table that everybody can read |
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

pub mod entry;
mod export;
mod import;
mod seal;
mod vault;

pub use entry::{Entry, Stamp, Value};
pub use export::{Copied, table};
pub use import::Imported;
pub use seal::{Closed, VaultKey};
pub use vault::{Files, Notice, Vault};

pub use doma_secrets::{Access, Asking, Drawer, InMemory, RecoveryKey};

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
    #[error("There is no such entry any more.")]
    Gone,
    #[error("{0}")]
    Other(String),
}
