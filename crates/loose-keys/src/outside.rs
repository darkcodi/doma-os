//! Doma Keys and Protected files, as this crate sees them. Both are programs of their own, and tests have others in their place. The real Doma
//! Keys is in [`crate::vault`].

use crate::Secret;
use std::path::PathBuf;

/// What an entry of Doma Keys is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A token or a password for a program.
    Token,
    /// The text of a private key.
    Ssh,
    /// What was in a file.
    File,
}

/// Something that goes into Doma Keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub sort: Sort,
    /// For people: `AWS default`, `npm`.
    pub name: String,
    /// For programs, and the same for the same thing: `aws:default`, `docker:ghcr.io`, `git:https://github.com`.
    pub purpose: String,
    pub user: Option<String>,
    /// The names are those that a program has for them in its environment.
    pub values: Vec<(String, Secret)>,
    /// `Was in ~/Backup/id_rsa until 30 December 2026.`
    pub note: String,
    /// `~/Backup/id_rsa`, or nothing.
    pub was_in: String,
}

/// An entry beside the one with the same purpose in Doma Keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compared {
    /// It has exactly these values.
    pub is_same: bool,
    /// It has another value for one of these names. Then nothing moves: one of the two would be lost, or a program would get the wrong one.
    pub has_other: bool,
    /// Only then the key may leave its file. Before the owner has typed the 24 words, one forgotten password would lose it.
    pub file_may_go: bool,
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
    fn compare(&mut self, entry: &Entry) -> Result<Compared, Trouble>;
    /// Keeps an entry. The same purpose and the same values again are the same entry, so a move that was stopped can be done again.
    fn keep(&mut self, entry: &Entry) -> Result<(), Trouble>;
    /// Its file doesn't have it any more. `doma hit` counts from here.
    fn left_file(&mut self, entry: &Entry) -> Result<(), Trouble>;
}

/// Protected files.
pub trait Guard: Send {
    /// What is protected already. `None` if nobody can say, and then nothing can be protected either.
    fn guarded(&mut self) -> Option<Vec<PathBuf>>;
    /// Opens the question about which programs may open this file. The answer is its matter.
    fn protect(&mut self, file: PathBuf, programs: &[&str]) -> Result<(), String>;
}

/// Without a guard: nothing is protected.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nobody;

impl Guard for Nobody {
    fn guarded(&mut self) -> Option<Vec<PathBuf>> {
        None
    }
    fn protect(&mut self, _: PathBuf, _: &[&str]) -> Result<(), String> {
        Err("Protected files isn't there.".into())
    }
}
