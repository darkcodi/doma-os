//! Reads what other programs have saved: 1Password, tables of browsers and other password managers, `.env` files and SSH keys.
//!
//! **Nothing here opens a file,** and the window doesn't read one itself: [`reader::read`] has a program of its own do that, which gives up
//! everything else before it looks at the first byte, and ends afterwards. So a strange file gets nowhere, and nothing of an import stays
//! in memory. What comes out is for [`doma_keys::Request::Import`].
//!
//! | File | What it does |
//! | --- | --- |
//! | `reader.rs` | Both ends of that program, `doma-key-reader` |
//! | `kinds.rs` | Tells which sort of file it is |
//! | `onepux.rs` | An export of 1Password (`.1pux`), with every kind of item |
//! | `csv.rs` | Tables of Firefox, Chrome, 1Password, Bitwarden, KeePassXC and others, by the names of their columns |
//! | `env.rs` | The values of a project |
//! | `ssh.rs` | Private keys in every form, which become files of OpenSSH |

mod csv;
mod env;
mod found;
mod kinds;
mod onepux;
pub mod reader;
mod ssh;

pub use kinds::{LARGEST, read_here};
pub use ssh::{SshKey, Unread, is_ssh_key, ssh_key};

use doma_keys::{NewEntry, Secret};
use serde::{Deserialize, Serialize};

/// Whose file it is. The last page of an import says what to do with that program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    OnePassword,
    /// The table of Firefox.
    Firefox,
    #[default]
    Table,
    /// The values of a project.
    Env,
    SshKey,
}

/// What a file has.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Import {
    pub source: Source,
    pub entries: Vec<NewEntry>,
    /// What Doma Keys can't take over, each in a sentence.
    pub left_out: Vec<String>,
    /// What comes along in another way than before.
    pub remarks: Vec<String>,
}

/// A table of a browser or of another password manager. `Err` is a sentence.
pub fn table(text: &str) -> Result<Import, String> {
    csv::table(text)
}

/// The values that somebody has pasted or typed in the form of a `.env`, for the project in this folder. A file goes through [`reader`].
pub fn env(folder: &str, text: &str) -> Import {
    let question = Question {
        name: ".env".into(),
        folder: folder.into(),
        ..Question::default()
    };
    env::env(&question, text)
}

/// What the reader has to know beside the file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Question {
    /// Its name without the folder. A `.env` has nothing in it that says what it is.
    pub name: String,
    /// The folder, which is the project for a `.env`: `/home/sam/Projects/shop`.
    pub folder: String,
    /// The whole path as people see it, `~/Projects/shop/.env`, so that everything can go back there.
    pub path: String,
    /// Of an SSH key.
    pub passphrase: Option<Secret>,
}

/// Why nothing came out of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trouble {
    /// An SSH key that needs its passphrase, once.
    Locked,
    WrongPassphrase,
    /// A sentence.
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::Locked => Unread::Locked.fmt(f),
            Trouble::WrongPassphrase => Unread::WrongPassphrase.fmt(f),
            Trouble::Other(why) => f.write_str(why),
        }
    }
}

impl From<String> for Trouble {
    fn from(why: String) -> Trouble {
        Trouble::Other(why)
    }
}
