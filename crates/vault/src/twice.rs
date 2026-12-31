//! What nothing could make again is on the disk twice, so that a damaged file takes nothing with it: the second copy is in `second/`, below the same
//! name.
//!
//! **The second copy is written first,** and both have the same bytes. So at every moment one of them is whole, and the second one is never older
//! than the first: it can't bring back a computer that was removed, or a key from before that. As long as the first one opens, it counts.
//!
//! An older Doma only knows the first one and goes on with that. Afterwards, the second one follows it.

use crate::disk::put;
use crate::seal::has_newer_start;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

/// Where the second copies are.
pub const FOLDER: &str = "second/";

pub fn second(name: &str) -> String {
    format!("{FOLDER}{name}")
}

/// A file that opens.
pub struct Whole<T> {
    pub content: T,
    pub file: Vec<u8>,
    /// The name of the other copy, if that one is damaged, gone, or older.
    pub other: Option<String>,
}

/// The copy that counts. `None` if there has never been one, and an error if there is something that doesn't open. **It changes nothing.**
/// [`Whole::mend`] comes next.
pub fn look<T>(
    folder: &Path,
    name: &str,
    open: impl Fn(&[u8]) -> Option<T>,
) -> io::Result<Option<Whole<T>>> {
    let whole = |file: Vec<u8>, content, other| {
        Ok(Some(Whole {
            content,
            file,
            other,
        }))
    };
    let first = fs::read(folder.join(name));
    let other = fs::read(folder.join(second(name)));
    if let Ok(file) = &first
        && let Some(content) = open(file)
    {
        let is_same = other.is_ok_and(|other| other == *file);
        return whole(first?, content, (!is_same).then(|| second(name)));
    }
    // One of a newer Doma isn't damaged. It stays, and what an earlier one has left beside it doesn't count.
    let is_newer = |other: &[u8]| {
        first
            .as_ref()
            .is_ok_and(|first| has_newer_start(first, other))
    };
    if let Ok(file) = &other
        && !is_newer(file)
        && let Some(content) = open(file)
    {
        return whole(other?, content, Some(name.into()));
    }
    match (first, other) {
        (Err(first), Err(second)) => match (first.kind(), second.kind()) {
            (ErrorKind::NotFound, ErrorKind::NotFound) => Ok(None),
            (ErrorKind::NotFound, _) => Err(second),
            _ => Err(first),
        },
        _ => Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("\"{name}\" doesn't open"),
        )),
    }
}

impl<T> Whole<T> {
    /// Writes the other copy anew. A full disk closes nothing: the next look does it then.
    pub fn mend(&self, folder: &Path) {
        let Some(other) = &self.other else {
            return;
        };
        if !other.starts_with(FOLDER) {
            tracing::warn!("The disk has damaged {other}. Its second copy takes its place.");
        }
        if let Err(why) = put(&folder.join(other), &self.file) {
            tracing::warn!("{other} can't be written again: {why}");
        }
    }
}

/// Returns only once both are on the disk. After an error, what was there before counts. `opens` tells a damaged file from a good one.
pub fn write(
    folder: &Path,
    name: &str,
    file: &[u8],
    opens: impl Fn(&[u8]) -> bool,
) -> io::Result<()> {
    let (first, other) = (folder.join(name), folder.join(second(name)));
    let written = put(&other, file).and_then(|()| put(&first, file));
    if written.is_err() {
        // Nobody may find tomorrow what somebody has just heard isn't there. With only one copy, that one counts.
        match fs::read(&first) {
            Ok(before) if before != file && opens(&before) => {
                if put(&other, &before).is_err() {
                    let _ = fs::remove_file(&other);
                }
            }
            Err(why) if why.kind() == ErrorKind::NotFound => {
                let _ = fs::remove_file(&other);
            }
            // It is in its place all the same, or it was damaged before.
            _ => {}
        }
    }
    written
}

/// The second one first. Otherwise a power cut in between would bring it back.
pub fn remove(folder: &Path, name: &str) -> io::Result<()> {
    for path in [folder.join(second(name)), folder.join(name)] {
        match fs::remove_file(&path) {
            Err(why) if why.kind() == ErrorKind::NotFound => continue,
            done => done?,
        }
        fs::File::open(path.parent().unwrap_or(folder))?.sync_all()?;
    }
    Ok(())
}

/// Many files with their second copies, for [`crate::disk::write_all`].
pub(crate) fn both<'a>(
    files: impl Iterator<Item = (&'a String, &'a Vec<u8>)> + Clone,
) -> Vec<(String, &'a Vec<u8>)> {
    let others = files.clone().map(|(name, file)| (second(name), file));
    others
        .chain(files.map(|(name, file)| (name.clone(), file)))
        .collect()
}

/// Whether both are there and the same.
pub fn are_same(folder: &Path, name: &str) -> bool {
    let read = |name: &str| fs::read(folder.join(name)).ok();
    read(name).is_some_and(|first| read(&second(name)) == Some(first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultKey;
    use doma_secrets::stops;

    const NAME: &str = "vault-key";

    struct Disk {
        folder: tempfile::TempDir,
        key: VaultKey,
    }

    impl Disk {
        fn new() -> Disk {
            Disk {
                folder: tempfile::tempdir().unwrap(),
                key: VaultKey::generate().unwrap(),
            }
        }

        fn open(&self, file: &[u8]) -> Option<Vec<u8>> {
            Some(self.key.open(NAME, file).ok()?.to_vec())
        }

        fn write(&self, content: &str) -> io::Result<()> {
            let file = self.key.seal(NAME, content.as_bytes()).unwrap();
            write(self.folder.path(), NAME, &file, |file| {
                self.open(file).is_some()
            })
        }

        /// What the next start finds.
        fn look(&self) -> io::Result<Option<String>> {
            let whole = look(self.folder.path(), NAME, |file| self.open(file))?;
            Ok(whole.map(|whole| {
                whole.mend(self.folder.path());
                String::from_utf8(whole.content).unwrap()
            }))
        }

        fn copies(&self) -> [io::Result<Vec<u8>>; 2] {
            [NAME.to_owned(), second(NAME)].map(|name| fs::read(self.folder.path().join(name)))
        }

        fn damage(&self, name: &str, with: &[u8]) {
            fs::write(self.folder.path().join(name), with).unwrap();
        }
    }

    /// One that isn't written at all, one that takes the place of another, and one that comes back from its second copy meanwhile.
    #[test]
    fn a_power_cut_at_any_step_leaves_the_old_one_or_the_new_one_in_both_places() {
        for before in [None, Some("before")] {
            for damaged in [None, Some(NAME.to_owned()), Some(second(NAME))] {
                for step in 0.. {
                    let disk = Disk::new();
                    if let Some(before) = before {
                        disk.write(before).unwrap();
                        if let Some(damaged) = &damaged {
                            disk.damage(damaged, b"");
                        }
                    }
                    stops::after(Some(step));
                    let written = disk.write("after");
                    // The power is off from here on. Whoever could still say something has said it.
                    let is_cut = stops::has_failed();
                    stops::after(None);
                    assert_eq!(written.is_ok(), !is_cut);
                    // At this very moment, one damaged file more takes nothing with it, unless one was damaged already.
                    let found = disk.look().unwrap();
                    match written {
                        Ok(()) => assert_eq!(found.as_deref(), Some("after")),
                        Err(_) => assert!(
                            found.as_deref() == before
                                || before.is_some() && found.as_deref() == Some("after"),
                            "{found:?}"
                        ),
                    }
                    let [first, other] = disk.copies();
                    assert_eq!(first.ok(), other.ok(), "both are the same again");
                    if !is_cut {
                        assert!(step >= 2);
                        break;
                    }
                }
            }
        }
    }

    /// Between any two steps, the disk also damages one of the two. The second one is never older than the first.
    #[test]
    fn after_a_power_cut_the_second_one_is_never_older() {
        for step in 0..2 {
            let disk = Disk::new();
            disk.write("before").unwrap();
            let file = disk.key.seal(NAME, b"after").unwrap();
            // Without what comes after an error, because nothing comes after a power cut.
            if step > 0 {
                put(&disk.folder.path().join(second(NAME)), &file).unwrap();
            }
            assert_eq!(disk.copies().map(Result::unwrap)[0], {
                let whole = look(disk.folder.path(), NAME, |file| disk.open(file)).unwrap();
                whole.unwrap().file
            });
            disk.damage(NAME, b"");
            let expected = ["before", "after"][step];
            assert_eq!(disk.look().unwrap().as_deref(), Some(expected));
        }
    }

    #[test]
    fn with_a_changed_byte_anywhere_the_other_one_counts_and_mends_it() {
        let disk = Disk::new();
        disk.write("one").unwrap();
        let good = disk.copies()[0].as_ref().unwrap().clone();
        for name in [NAME.to_owned(), second(NAME)] {
            for place in 0..good.len() {
                // Another version is a changed byte, too: 1 becomes 3.
                for change in [1, 2, 0x80] {
                    let mut damaged = good.clone();
                    damaged[place] ^= change;
                    disk.damage(&name, &damaged);
                    assert_eq!(
                        disk.look().unwrap().as_deref(),
                        Some("one"),
                        "{name} {place}"
                    );
                    assert!(are_same(disk.folder.path(), NAME));
                }
            }
        }
        for length in [0, 1, good.len() / 2, good.len() - 1] {
            disk.damage(NAME, &good[..length]);
            assert_eq!(disk.look().unwrap().as_deref(), Some("one"));
        }
        assert_eq!(disk.copies().map(Result::unwrap), [good.clone(), good]);
    }

    #[test]
    fn what_is_damaged_twice_is_an_error_and_stays_as_it_is() {
        let disk = Disk::new();
        assert!(disk.look().unwrap().is_none());
        disk.write("one").unwrap();
        for (first, other) in [(&b""[..], &b"x"[..]), (b"half", b"half")] {
            disk.damage(NAME, first);
            disk.damage(&second(NAME), other);
            assert_eq!(disk.look().unwrap_err().kind(), ErrorKind::InvalidData);
            assert_eq!(disk.copies().map(Result::unwrap), [first, other]);
        }
        // Only one of them is left, and that one is damaged.
        fs::remove_file(disk.folder.path().join(NAME)).unwrap();
        assert!(disk.look().is_err());
    }

    /// This one was there after an update, and the owner has gone back since.
    #[test]
    fn a_file_of_a_newer_doma_isnt_damaged() {
        let disk = Disk::new();
        disk.write("before").unwrap();
        disk.damage(NAME, b"DOMA KEYS 2\nin another way");
        assert!(disk.look().is_err());
        assert_eq!(
            disk.copies()[0].as_ref().unwrap(),
            b"DOMA KEYS 2\nin another way"
        );
    }

    #[test]
    fn what_was_removed_stays_away() {
        for step in 0..2 {
            let disk = Disk::new();
            disk.write("one").unwrap();
            if step == 0 {
                remove(disk.folder.path(), NAME).unwrap();
                remove(disk.folder.path(), NAME).unwrap();
                assert!(disk.look().unwrap().is_none());
            } else {
                // Cut in the middle: nobody was told that it is gone, and it isn't.
                fs::remove_file(disk.folder.path().join(second(NAME))).unwrap();
                assert_eq!(disk.look().unwrap().as_deref(), Some("one"));
                assert!(are_same(disk.folder.path(), NAME));
            }
        }
    }
}
