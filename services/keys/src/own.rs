//! The small files that only this computer has: its key, whom it trusts, the key of the vault, what it has seen last, and `here.sealed`. All
//! of them are sealed with the half of the main key that a locked screen closes.

use crate::disk::Disk;
use crate::slots::Key;
use doma_vault::{Drawer, VaultKey};
use std::io::{self, ErrorKind};
use zeroize::Zeroizing;

/// What stays on this computer, see [`crate::core::Here`].
pub const HERE: &str = "here.sealed";

pub struct Own {
    disk: Disk,
    key: VaultKey,
}

impl Own {
    pub fn new(disk: Disk, key: &Key) -> Own {
        Own {
            disk,
            key: VaultKey::from_bytes(key.clone()),
        }
    }

    /// Whether there is a vault that this key belongs to.
    pub fn is_there(&self) -> io::Result<bool> {
        Ok(self.disk.read("vault-key")?.is_some())
    }
}

impl Drawer for Own {
    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(sealed) = self.disk.read(name)? else {
            return Ok(None);
        };
        let opened = self.key.open(name, &sealed);
        let why = format!("\"{name}\" doesn't open");
        opened
            .map(Some)
            .map_err(|_| io::Error::new(ErrorKind::InvalidData, why))
    }

    fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let sealed = self.key.seal(name, content).map_err(io::Error::other)?;
        self.disk.write(name, &sealed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::random;

    #[test]
    fn nothing_of_it_is_on_the_disk_in_plain_and_a_missing_file_isnt_a_broken_one() {
        let folder = tempfile::tempdir().unwrap();
        let disk = Disk::at(folder.path()).unwrap();
        let own = Own::new(disk.clone(), &Key::new(random()));
        assert_eq!(own.read("computer").unwrap(), None);
        own.write("computer", b"AGE-SECRET-KEY-1").unwrap();
        assert_eq!(
            **own.read("computer").unwrap().unwrap(),
            *b"AGE-SECRET-KEY-1"
        );
        let there = disk.read("computer").unwrap().unwrap();
        assert!(!there.windows(6).any(|part| part == b"SECRET"));
        // Nobody can give one file the name of another.
        disk.write("vault-key", &there).unwrap();
        assert!(own.read("vault-key").is_err());
        let other = Own::new(disk, &Key::new(random()));
        assert!(other.read("computer").is_err());
    }
}
