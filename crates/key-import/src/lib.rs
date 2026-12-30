//! Reads what other programs have saved: 1Password, tables of browsers and other password managers, `.env` files and SSH keys.
//!
//! **Nothing here opens a file,** so the caller can read one from a stranger where nothing else is within reach. What comes out is for
//! [`doma_keys::Request::Import`], and [`Import::left_out`] is for people.
//!
//! | File | What it reads |
//! | --- | --- |
//! | `onepux.rs` | An export of 1Password (`.1pux`), with every kind of item |
//! | `csv.rs` | Tables of Firefox, Chrome, 1Password, Bitwarden and KeePassXC, by the names of their columns |
//! | `env.rs` | The values of a project |
//! | `ssh.rs` | What a private key says about itself |

mod csv;
mod env;
mod found;
mod onepux;
mod ssh;

pub use ssh::{SshKey, ssh_key};

use doma_keys::NewEntry;
use std::io::{Read, Seek};

/// What a file has.
#[derive(Debug, Default)]
pub struct Import {
    pub entries: Vec<NewEntry>,
    /// What Doma Keys can't take over, in words.
    pub left_out: Vec<String>,
}

impl From<found::Import> for Import {
    fn from(read: found::Import) -> Import {
        Import {
            entries: read.found.into_iter().map(found::Found::entry).collect(),
            left_out: read.left_out,
        }
    }
}

/// An export of 1Password. `Err` is a sentence.
pub fn onepux(file: impl Read + Seek) -> Result<Import, String> {
    onepux::onepux(file).map(Into::into)
}

/// A table of a browser or of another password manager.
pub fn table(text: &str) -> Result<Import, String> {
    csv::table(text).map(Into::into)
}

/// The `.env` of the project in this folder.
pub fn env(folder: &str, text: &str) -> Import {
    env::env(folder, text).into()
}

#[cfg(test)]
mod tests {
    use doma_keys::{Kind, field};

    #[test]
    fn the_same_project_is_the_same_entry_wherever_it_comes_from() {
        let read = super::env("/home/sam/Projects/shop", "PORT=1\n");
        let moved = doma_keys::NewEntry::project("shop", "/home/sam/Projects/shop", []);
        assert_eq!(read.entries[0].plain(field::FROM), moved.plain(field::FROM));
        assert_eq!(read.entries[0].kind, Kind::Project);
    }

    #[test]
    fn times_and_earlier_values_come_along() {
        let mut found = crate::found::Found::new("login", "1password:x".into());
        found.add("password", "new");
        found
            .earlier
            .push(("password".into(), "old".to_owned().into(), 1_700_000_000));
        found.made = 1_600_000_000;
        let entry = found.entry();
        assert_eq!(entry.made.unwrap().as_second(), 1_600_000_000);
        assert_eq!(entry.changed, None);
        assert_eq!(entry.earlier[0].2.as_second(), 1_700_000_000);
        assert_eq!(entry.plain(field::FROM), "1password:x");
    }
}
