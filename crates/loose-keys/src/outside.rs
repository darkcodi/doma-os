//! Doma Keys and Protected files, as this crate sees them. Both are programs of their own, and tests have others in their place.

use crate::{Secret, Way};
use std::path::PathBuf;

/// What an entry of Doma Keys is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A token or a password for a program.
    Token,
    /// The text of a private key.
    Ssh,
    /// Values with names, of a project. Moved ones join those that are there.
    Project,
    /// What was in a file.
    File,
}

/// Something that goes into Doma Keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub sort: Sort,
    /// For people: `crates.io`, `AWS default`, `shop`.
    pub name: String,
    /// For programs, and the same for the same thing: `cargo:crates-io`, `aws:default`, `docker:ghcr.io`, `git:https://github.com`,
    /// `project:/home/me/Projects/shop/.env`.
    pub purpose: String,
    pub user: Option<String>,
    /// The names are those that a program has for them in its environment.
    pub values: Vec<(String, Secret)>,
    /// The public half of an SSH key, as in a `.pub` file.
    pub public: Option<String>,
    /// `Was in ~/Backup/id_rsa until 30 December 2026.`
    pub note: String,
}

/// An entry that is in Doma Keys now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub id: String,
    /// Doma Keys knows it for an SSH key, also where the file didn't say it.
    pub public: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Trouble {
    #[error("Doma Keys isn't there.")]
    Missing,
    #[error("Doma Keys is locked.")]
    Locked,
    #[error("{0}")]
    Other(String),
}

/// Doma Keys.
pub trait Vault: Send {
    /// Whether it is there and open.
    fn is_open(&mut self) -> Result<(), Trouble>;
    /// Whether it can give programs their key after a move of this kind.
    fn serves(&mut self, way: Way) -> bool;
    /// Whether an entry with this purpose has another value for one of these names. Then nothing moves: one of the two would be lost,
    /// or a program would get the wrong one.
    fn has_other(&mut self, entry: &Entry) -> Result<bool, Trouble>;
    /// Keeps an entry. The same purpose and the same values again are the same entry, so a move that was stopped can be done again. More
    /// values for the same project join it.
    fn keep(&mut self, entry: &Entry) -> Result<Kept, Trouble>;
    /// Whether the entry has exactly these values.
    fn holds(&mut self, id: &str, entry: &Entry) -> Result<bool, Trouble>;
    /// What stands in a `.env` in place of a value. It isn't secret.
    fn reference(&self, id: &str, entry: &Entry, name: &str) -> String;
    /// Has Cargo and `gh` ask Doma Keys from now on. The other ways need no more than what this crate writes into their settings.
    fn set_up(&mut self, way: Way) -> Result<(), Trouble>;
}

/// Protected files.
pub trait Guard: Send {
    /// What is protected already. `None` if nobody can say, and then nothing can be protected either.
    fn guarded(&mut self) -> Option<Vec<PathBuf>>;
    /// Opens the question about which programs may open this file. The answer is its matter.
    fn protect(&mut self, file: PathBuf, programs: &[&str]) -> Result<(), String>;
}

/// Without them: nothing is protected, and nothing can move.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nobody;

impl Vault for Nobody {
    fn is_open(&mut self) -> Result<(), Trouble> {
        Err(Trouble::Missing)
    }
    fn serves(&mut self, _: Way) -> bool {
        false
    }
    fn has_other(&mut self, _: &Entry) -> Result<bool, Trouble> {
        Err(Trouble::Missing)
    }
    fn keep(&mut self, _: &Entry) -> Result<Kept, Trouble> {
        Err(Trouble::Missing)
    }
    fn holds(&mut self, _: &str, _: &Entry) -> Result<bool, Trouble> {
        Err(Trouble::Missing)
    }
    fn reference(&self, _: &str, _: &Entry, _: &str) -> String {
        String::new()
    }
    fn set_up(&mut self, _: Way) -> Result<(), Trouble> {
        Err(Trouble::Missing)
    }
}

impl Guard for Nobody {
    fn guarded(&mut self) -> Option<Vec<PathBuf>> {
        None
    }
    fn protect(&mut self, _: PathBuf, _: &[&str]) -> Result<(), String> {
        Err("Protected files isn't there.".into())
    }
}
