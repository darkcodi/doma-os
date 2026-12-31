//! The small files that only this computer has: its key, whom it trusts, the key of the vault, what it has seen last, and `here.sealed`. All
//! of them are sealed with the half of the main key that a locked screen closes.
//!
//! The first three can't be made again before the 24 words are typed, so they are there [twice](doma_vault::twice).

use crate::core::Here;
use crate::disk::Disk;
use crate::slots::Key;
use doma_vault::{Drawer, NEEDED, VaultKey, twice};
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

    /// An older Doma only changes the first copy, and it leaves out this note each time that it opens. **So the second one can have a computer in it
    /// that was removed since.** Without the note file, nobody knows, and one that is a little too old is better than nothing.
    fn is_from_an_older_doma(&self) -> bool {
        let here = self.read(HERE).ok().flatten();
        let here: Option<Here> = here.and_then(|text| serde_json::from_slice(&text).ok());
        here.is_some_and(|here| !here.twice)
    }
}

impl Drawer for Own {
    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let damaged = || io::Error::new(ErrorKind::InvalidData, format!("\"{name}\" doesn't open"));
        let open = |sealed: &[u8]| self.key.open(name, sealed).ok();
        if !NEEDED.contains(&name) {
            let sealed = self.disk.read(name)?;
            return sealed
                .map(|sealed| open(&sealed).ok_or_else(damaged))
                .transpose();
        }
        let Some(whole) = twice::look(self.disk.folder(), name, open)? else {
            return Ok(None);
        };
        if whole.other.as_deref() == Some(name) && self.is_from_an_older_doma() {
            return Err(damaged());
        }
        whole.mend(self.disk.folder());
        Ok(Some(whole.content))
    }

    fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let sealed = self.key.seal(name, content).map_err(io::Error::other)?;
        match NEEDED.contains(&name) {
            true => twice::write(self.disk.folder(), name, &sealed, |sealed| {
                self.key.open(name, sealed).is_ok()
            }),
            false => self.disk.write(name, &sealed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::random;

    /// An older Doma knows only the first copy. If it has taken a computer off the list, the second one still has that one.
    #[test]
    fn a_second_copy_that_an_older_doma_has_left_behind_brings_nothing_back() {
        let folder = tempfile::tempdir().unwrap();
        let disk = Disk::at(folder.path()).unwrap();
        let own = Own::new(disk.clone(), &Key::new(random()));
        let sealed = |content: &[u8]| own.key.seal("trusts", content).unwrap();
        let read = || own.read("trusts").map(|text| text.unwrap().to_vec());
        own.write("trusts", b"pc and laptop").unwrap();
        own.write(HERE, br#"{"twice": true}"#).unwrap();
        disk.write("trusts", b"damaged").unwrap();
        assert_eq!(read().unwrap(), b"pc and laptop");

        // As it writes them.
        disk.write("trusts", &sealed(b"pc")).unwrap();
        own.write(HERE, b"{}").unwrap();
        disk.write("trusts", b"damaged").unwrap();
        assert!(read().is_err());
        assert_eq!(disk.read("trusts").unwrap().unwrap(), b"damaged");

        // If nothing is damaged, the second one follows as soon as this one is back.
        disk.write("trusts", &sealed(b"pc")).unwrap();
        assert_eq!(read().unwrap(), b"pc");
        own.write(HERE, br#"{"twice": true}"#).unwrap();
        disk.write("trusts", b"damaged").unwrap();
        assert_eq!(read().unwrap(), b"pc");
    }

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
