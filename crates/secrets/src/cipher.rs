//! Encrypting and opening. The files are ordinary age files that any age program opens with the right key.
//!
//! An age file doesn't say who can open it, so nobody could tell later whether a file has to be encrypted again. Doma
//! therefore adds a line of its own to the header, with the fingerprints of all readers. Other programs skip it, as the
//! format asks them to. It is covered by the header's checksum, which only somebody who can open the file can make.

use crate::key::{Own, Public};
use age::stream::{StreamReader, StreamWriter};
use age::{DecryptError, EncryptError};
use age_core::format::{FileKey, Stanza};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::io::{BufRead, Chain, Cursor, Read, Write};
use zeroize::Zeroizing;

/// The header line with the fingerprints.
const READERS: &str = "os.doma/readers";
/// Enough for more than a hundred computers. age reads a header again from its start for each of its lines, so a small
/// file with a great many of them would keep Doma busy for an hour.
const LONGEST_HEADER: usize = 256 * 1024;
const MOST_LINES: usize = 1024;

/// Why a file doesn't open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closed {
    /// It is encrypted for others.
    ForOthers,
    /// It isn't an age file, or it isn't complete.
    Damaged,
}

struct Group<'a>(&'a [&'a Public]);

impl age::Recipient for Group<'_> {
    fn wrap_file_key(
        &self,
        file_key: &FileKey,
    ) -> Result<(Vec<Stanza>, HashSet<String>), EncryptError> {
        let mut lines = Vec::with_capacity(self.0.len() + 1);
        let mut labels = HashSet::new();
        for reader in self.0 {
            let (wrapped, same_for_all) = age::Recipient::wrap_file_key(&reader.age, file_key)?;
            lines.extend(wrapped);
            labels = same_for_all;
        }
        lines.push(Stanza {
            tag: READERS.to_owned(),
            args: fingerprints(self.0).into_iter().collect(),
            body: Vec::new(),
        });
        Ok((lines, labels))
    }
}

pub(crate) fn fingerprints(readers: &[&Public]) -> BTreeSet<String> {
    readers.iter().map(|r| r.fingerprint()).collect()
}

/// Encrypts whatever is written to the result. Without a call to `finish`, the file is incomplete and doesn't open.
pub(crate) fn encrypt<W: Write>(
    readers: &[&Public],
    output: W,
) -> std::io::Result<StreamWriter<W>> {
    if readers.is_empty() {
        return Err(std::io::Error::other("nobody could read this"));
    }
    let group = Group(readers);
    age::Encryptor::with_recipients(std::iter::once(&group as &dyn age::Recipient))
        .map_err(|e| std::io::Error::other(e.to_string()))?
        .wrap_output(output)
}

/// Looks at the header lines and opens nothing.
struct Look(RefCell<Option<BTreeSet<String>>>);

impl age::Identity for Look {
    fn unwrap_stanza(&self, line: &Stanza) -> Option<Result<FileKey, DecryptError>> {
        if line.tag == READERS {
            *self.0.borrow_mut() = Some(line.args.iter().cloned().collect());
        }
        None
    }
}

/// The file from its start, with a header of a reasonable size.
type Checked<R> = Chain<Cursor<Vec<u8>>, R>;

/// Reads the header, and gives up if it is too long for age.
fn checked<R: BufRead>(mut file: R) -> Result<Checked<R>, Closed> {
    let mut header = Vec::new();
    for _ in 0..MOST_LINES {
        let start = header.len();
        let left = (LONGEST_HEADER - start) as u64;
        file.by_ref()
            .take(left)
            .read_until(b'\n', &mut header)
            .map_err(|_| Closed::Damaged)?;
        if !header.ends_with(b"\n") || header.len() == start {
            return Err(Closed::Damaged);
        }
        // The checksum is the last line.
        if header[start..].starts_with(b"---") {
            return Ok(Cursor::new(header).chain(file));
        }
    }
    Err(Closed::Damaged)
}

/// Who can open a file, by fingerprint. Empty if the file doesn't say, because another program made it.
pub(crate) fn readers(file: impl BufRead) -> Result<BTreeSet<String>, Closed> {
    let file = age::Decryptor::new_buffered(checked(file)?).map_err(|_| Closed::Damaged)?;
    let look = Look(RefCell::new(None));
    let _ = file.decrypt(std::iter::once(&look as &dyn age::Identity));
    Ok(look.0.into_inner().unwrap_or_default())
}

/// For whom this content is encrypted, by their fingerprints. It is another file each time, also if it has the same content for the same computers.
/// `None` if it is damaged.
pub fn readers_of(file: &[u8]) -> Option<BTreeSet<String>> {
    readers(file).ok()
}

/// Opens a file with any of these keys. What the result gives is checked piece by piece, so it only counts once it has
/// been read to the end.
pub(crate) fn open<R: BufRead>(keys: &[&Own], file: R) -> Result<StreamReader<Checked<R>>, Closed> {
    age::Decryptor::new_buffered(checked(file)?)
        .map_err(|_| Closed::Damaged)?
        .decrypt(keys.iter().map(|key| &key.age as &dyn age::Identity))
        .map_err(|e| match e {
            DecryptError::NoMatchingKeys => Closed::ForOthers,
            _ => Closed::Damaged,
        })
}

/// Opens a small file at once.
pub(crate) fn open_all(keys: &[&Own], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, Closed> {
    let mut reader = open(keys, bytes)?;
    // A vector that grows leaves copies behind. The content is never longer than the file.
    let mut content = Zeroizing::new(Vec::with_capacity(bytes.len()));
    reader
        .read_to_end(&mut content)
        .map_err(|_| Closed::Damaged)?;
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(readers: &[&Public], content: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut writer = encrypt(readers, &mut out).unwrap();
        writer.write_all(content).unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn every_reader_can_open_it_and_nobody_else() {
        let (a, b, c) = (Own::generate(), Own::generate(), Own::generate());
        for content in [&b""[..], b"secret", &[7; 200_000]] {
            let file = sealed(&[&a.public, &b.public], content);
            assert_eq!(*open_all(&[&a], &file).unwrap(), content);
            assert_eq!(*open_all(&[&b], &file).unwrap(), content);
            assert_eq!(*open_all(&[&c, &b], &file).unwrap(), content);
            assert_eq!(open_all(&[&c], &file).unwrap_err(), Closed::ForOthers);
            assert!(content.len() < 3 || !file.windows(content.len()).any(|w| w == content));
        }
    }

    #[test]
    fn a_file_says_who_can_open_it() {
        let (a, b) = (Own::generate(), Own::generate());
        let file = sealed(&[&b.public, &a.public], b"x");
        assert_eq!(
            readers(&file[..]).unwrap(),
            fingerprints(&[&a.public, &b.public])
        );
    }

    #[test]
    fn files_of_other_programs_open_too() {
        let a = Own::generate();
        let file = age::encrypt(&a.public.age, b"by hand").unwrap();
        assert!(readers(&file[..]).unwrap().is_empty());
        assert_eq!(*open_all(&[&a], &file).unwrap(), b"by hand");
    }

    #[test]
    fn a_changed_or_cut_file_never_opens() {
        let a = Own::generate();
        let file = sealed(&[&a.public], b"a password that matters");
        for cut in 0..file.len() {
            assert_eq!(
                open_all(&[&a], &file[..cut]).unwrap_err(),
                Closed::Damaged,
                "cut at {cut}"
            );
        }
        for i in (0..file.len()).step_by(7) {
            let mut wrong = file.clone();
            wrong[i] ^= 1;
            assert!(open_all(&[&a], &wrong).is_err(), "changed at {i}");
        }
        let mut longer = file.clone();
        longer.push(0);
        assert!(open_all(&[&a], &longer).is_err());
    }

    #[test]
    fn nobody_can_pretend_that_others_can_read_a_file() {
        // Whoever changes the list of readers without being able to open the file breaks its checksum.
        let (a, b) = (Own::generate(), Own::generate());
        let file = sealed(&[&a.public], b"x");
        let (old, new) = (a.public.fingerprint(), b.public.fingerprint());
        let at = file
            .windows(old.len())
            .position(|w| w == old.as_bytes())
            .unwrap();
        let mut wrong = file.clone();
        wrong[at..at + new.len()].copy_from_slice(new.as_bytes());
        assert!(readers(&wrong[..]).unwrap().contains(&new));
        assert_eq!(open_all(&[&a], &wrong).unwrap_err(), Closed::Damaged);
    }

    #[test]
    fn nonsense_is_damaged_and_never_a_crash() {
        for junk in [
            &b""[..],
            b"\0",
            b"age-encryption.org/v1\n",
            b"age-encryption.org/v2\n-> x\n\n--- \n",
            &[b'-'; 5000],
        ] {
            assert_eq!(readers(junk).unwrap_err(), Closed::Damaged);
            assert_eq!(
                open_all(&[&Own::generate()], junk).unwrap_err(),
                Closed::Damaged
            );
        }
    }

    #[test]
    fn a_header_that_takes_age_forever_is_never_given_to_it() {
        let own = Own::generate();
        let start = b"age-encryption.org/v1\n".to_vec();
        let mut many_lines = start.clone();
        while many_lines.len() < LONGEST_HEADER / 2 {
            many_lines.extend(b"-> a b\n\n");
        }
        many_lines.extend(b"--- AAAA\n");
        let mut long_line = start;
        long_line.extend(b"-> ");
        long_line.resize(LONGEST_HEADER + 10, b'a');
        for file in [many_lines, long_line] {
            // Without the limits, the first one takes minutes.
            assert_eq!(checked(&file[..]).err(), Some(Closed::Damaged));
            assert_eq!(readers(&file[..]).unwrap_err(), Closed::Damaged);
            assert_eq!(open_all(&[&own], &file).unwrap_err(), Closed::Damaged);
        }
    }

    #[test]
    fn a_hundred_computers_fit() {
        let own = Own::generate();
        let file = sealed(&[&own.public; 101], b"x");
        assert!(readers(&file[..]).is_ok());
        assert_eq!(*open_all(&[&own], &file).unwrap(), b"x");
    }

    #[test]
    fn a_file_for_nobody_is_refused() {
        assert!(encrypt(&[], Vec::new()).is_err());
    }
}
