//! Where one computer keeps what is only for itself: its private key, and whom it trusts.
//!
//! For the profile that is a folder of the owner. Doma Keys has none that anybody could read: it seals each of these files with what the
//! password of the sign-in opens, and hands them to this crate from its memory. See [`Drawer`].

use crate::disk::{Folder, Over};
use crate::key::{self, Own};
use crate::trust::Memory;
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use zeroize::Zeroizing;

/// The name of this computer's private key in a [`Drawer`].
pub const COMPUTER: &str = "computer";
/// Whom this computer trusts. No secret, but whoever changes it could let in a computer of their own.
pub const TRUSTS: &str = "trusts";

/// Small files by their names. **What it gets can be secret, so it never puts it on a disk as it is.**
pub trait Drawer: Send + Sync {
    /// `None` if there is no such file. One that is there and can't be read is an error, because a missing one means that everything begins
    /// anew.
    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>;

    /// Returns only once it is on the disk, with its folder synced. Until then, what was there before stays.
    fn write(&self, name: &str, content: &[u8]) -> io::Result<()>;
}

/// A drawer that is gone with the program. For tests, and for what somebody only wants to look at.
#[derive(Default)]
pub struct InMemory(Mutex<BTreeMap<String, Zeroizing<Vec<u8>>>>);

impl std::fmt::Debug for InMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InMemory(…)")
    }
}

impl Drawer for InMemory {
    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(files.get(name).cloned())
    }

    fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        files.insert(name.into(), Zeroizing::new(content.to_vec()));
        Ok(())
    }
}

/// The owner has typed the 24 words, and what this computer had of its own doesn't open any more. The words let in a new key, and say whom to trust.
/// **Without them, never do this:** it is the only thing that opens what is here.
pub fn forget_damaged(drawer: &dyn Drawer) -> Result<()> {
    let own = |text: Zeroizing<Vec<u8>>| key::first_key(std::str::from_utf8(&text).ok()?);
    let knows = |text: Zeroizing<Vec<u8>>| Memory::parse(std::str::from_utf8(&text).ok()?, "").ok();
    // One that isn't there gets made in any case.
    if drawer
        .read(TRUSTS)
        .map_or(true, |text| text.is_some_and(|text| knows(text).is_none()))
    {
        let nobody = Memory::default().text()?;
        let written = drawer.write(TRUSTS, nobody.as_bytes());
        written.map_err(|error| failed(TRUSTS, error))?;
    }
    if drawer
        .read(COMPUTER)
        .map_or(true, |text| text.is_some_and(|text| own(text).is_none()))
    {
        let new = key::content(&Own::generate());
        let written = drawer.write(COMPUTER, new.as_bytes());
        written.map_err(|error| failed(COMPUTER, error))?;
    }
    Ok(())
}

pub(crate) enum Private {
    Files {
        /// The folder with this computer's key.
        state: Folder,
        key: PathBuf,
        /// The name of the file with the trusted keys, next to the key.
        memory: String,
    },
    Drawer(Arc<dyn Drawer>),
}

fn failed(name: &str, error: io::Error) -> Error {
    Error::Other(format!(
        "\"{name}\" of Doma Keys can't be read or written: {error}."
    ))
}

impl Private {
    /// The memory first and then the key, as with files: if the memory is missing later, this computer has forgotten something, which is not
    /// the same as never having known anybody.
    pub fn in_drawer(drawer: Arc<dyn Drawer>) -> Result<(Private, Own)> {
        let there = drawer
            .read(COMPUTER)
            .map_err(|error| failed(COMPUTER, error))?;
        let private = Private::Drawer(drawer);
        if let Some(text) = there {
            let own = std::str::from_utf8(&text).ok().and_then(key::first_key);
            let own = own.ok_or_else(|| Error::Damaged("The key of this computer".into()))?;
            return Ok((private, own));
        }
        if private.memory()?.is_none() {
            private.keep_memory(&Memory::default())?;
        }
        let own = Own::generate();
        private.keep_key(&own)?;
        Ok((private, own))
    }

    pub fn memory(&self) -> Result<Option<Memory>> {
        match self {
            Private::Files { state, memory, .. } => Memory::load(state, memory),
            Private::Drawer(drawer) => {
                let content = drawer.read(TRUSTS).map_err(|e| failed(TRUSTS, e))?;
                let content = content.map(|content| String::from_utf8_lossy(&content).into_owned());
                let memory = content.map(|text| Memory::parse(&text, &self.memory_name()));
                memory.transpose()
            }
        }
    }

    pub fn keep_memory(&self, new: &Memory) -> Result<()> {
        match self {
            Private::Files { state, memory, .. } => new.save(state, memory),
            Private::Drawer(_) if self.memory().is_ok_and(|old| old.as_ref() == Some(new)) => {
                Ok(())
            }
            Private::Drawer(drawer) => drawer
                .write(TRUSTS, new.text()?.as_bytes())
                .map_err(|e| failed(TRUSTS, e)),
        }
    }

    /// Takes the place of the one before.
    pub fn keep_key(&self, own: &Own) -> Result<()> {
        match self {
            Private::Files { key: path, .. } => key::write(path, own, Over::Anything).map(|_| ()),
            Private::Drawer(drawer) => drawer
                .write(COMPUTER, key::content(own).as_bytes())
                .map_err(|e| failed(COMPUTER, e)),
        }
    }

    /// For a sentence.
    pub fn memory_name(&self) -> String {
        match self {
            Private::Files { state, memory, .. } => state.path_of(memory).display().to_string(),
            Private::Drawer(_) => "The list of the computers that this one trusts".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Access, For, RecoveryKey, Secrets};

    #[test]
    fn a_computer_can_keep_its_key_somewhere_else_than_on_the_disk() {
        let root = tempfile::tempdir().unwrap();
        let drawer = Arc::new(InMemory::default());
        let words = RecoveryKey::generate();
        let first = Secrets::open_with(root.path(), drawer.clone()).unwrap();
        first.set_up("pc", &words).unwrap();
        first.encrypt_password("x", b"y", &For::All).unwrap();
        let again = Secrets::open_with(root.path(), drawer.clone()).unwrap();
        let allowed = Access::Allowed {
            computer: "pc".into(),
        };
        assert_eq!(again.access().unwrap(), allowed);
        assert_eq!(*again.read_password("x").unwrap(), b"y");
        // Another one, or one whose key nobody can open any more, never gets a new key in silence.
        let other = Secrets::open_with(root.path(), Arc::new(InMemory::default())).unwrap();
        assert_eq!(other.access().unwrap(), Access::NotAsked);
        drawer.write(COMPUTER, b"\xffnonsense").unwrap();
        assert!(Secrets::open_with(root.path(), drawer).is_err());
        // Nothing but what belongs into a repository is on the disk.
        let mut files: Vec<_> = std::fs::read_dir(root.path().join("secrets"))
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        files.sort();
        assert_eq!(files, ["keys.toml", "x.age"]);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
