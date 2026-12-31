//! The set of files that travels, and looking into one with nothing but the 24 words.
//!
//! | In the set | What |
//! | --- | --- |
//! | `secrets/keys.toml` | The owner's computers and the recovery key, see `doma-secrets` |
//! | `secrets/vault.age` | The key of the vault, for each of them. Signed by whoever made it |
//! | `entries/<digit>/<31 digits>` | An entry, sealed with that key |
//! | `mark` | Who has written this set, when, and what belongs to it. Sealed and signed |

use crate::disk::json;
use crate::entry::{Entry, Stamp};
use crate::keys::{SIGNED_AS, Written};
use crate::seal::{Closed, VaultKey};
use crate::{Error, Result};
use doma_secrets::RecoveryKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// A set of files, by their paths.
pub type Files = BTreeMap<String, Vec<u8>>;

pub const KEYS: &str = "secrets/keys.toml";
pub const KEY: &str = "secrets/vault.age";
pub const MARK: &str = "mark";
pub const ENTRIES: &str = "entries/";
const MARKED_AS: &str = "set of Doma Keys";
/// Nobody has so many. More would only keep the computer busy.
pub const MOST_FILES: usize = 20_000;
pub const LARGEST: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
pub struct Mark {
    /// Grows by one with each set. Two sets never have the same, because Git takes one after the other.
    pub counter: u64,
    pub at: Stamp,
    pub entries: String,
    /// The list of computers. A computer that asks to be let in changes that one without the key of the vault.
    pub keys: String,
    /// The signature of the computer that has written it. The key of the vault isn't enough: a computer that was removed has an earlier one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    proof: String,
}

impl Mark {
    /// What the mark of this set says, signed with `sign`.
    pub fn new(
        files: &Files,
        counter: u64,
        at: Stamp,
        sign: impl FnOnce(&str, &[u8]) -> String,
    ) -> Mark {
        let mut mark = Mark {
            counter,
            at,
            entries: digest(files),
            keys: hash(files.get(KEYS).map_or(&[], Vec::as_slice)),
            proof: String::new(),
        };
        mark.proof = sign(MARKED_AS, mark.statement().as_bytes());
        mark
    }

    fn statement(&self) -> String {
        let Stamp { time, by } = &self.at;
        let (counter, entries, keys) = (self.counter, &self.entries, &self.keys);
        format!("{counter}\n{time}\n{by}\n{entries}\n{keys}\n")
    }

    /// The number of a set. Whoever has the key can have written that, also a computer that was removed.
    pub fn counter_of(files: &Files, keys: &[&VaultKey]) -> Option<u64> {
        let mark = open_with(keys, MARK, files.get(MARK)?).ok()?;
        Some(serde_json::from_slice::<Mark>(&mark).ok()?.counter)
    }

    /// The mark of a set, if somebody has signed it whom `signer` knows. It has their name then, whatever it says itself.
    pub fn of(
        files: &Files,
        keys: &[&VaultKey],
        signer: impl FnOnce(&str, &[u8], &str) -> Option<String>,
    ) -> Option<Mark> {
        let mark = open_with(keys, MARK, files.get(MARK)?).ok()?;
        let mut mark: Mark = serde_json::from_slice(&mark).ok()?;
        mark.at.by = signer(MARKED_AS, mark.statement().as_bytes(), &mark.proof)?;
        Some(mark)
    }
}

/// Refuses what can't be a set, before anybody looks at each file.
pub fn check_size(files: &Files) -> Result<()> {
    if files.len() > MOST_FILES || files.values().any(|file| file.len() > LARGEST) {
        return Err(Error::Other(
            "What is in your repository can't be from Doma Keys. It is far too large.".into(),
        ));
    }
    Ok(())
}

pub fn is_entry(path: &str) -> bool {
    let digit = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    path.strip_prefix(ENTRIES)
        .and_then(|name| name.split_once('/'))
        .is_some_and(|(folder, name)| {
            folder.len() == 1 && name.len() == 31 && folder.bytes().chain(name.bytes()).all(digit)
        })
}

/// Says exactly which entries a set has, and which version of each.
pub fn digest(files: &Files) -> String {
    let mut hash = Sha256::new();
    for (path, file) in files.iter().filter(|(path, _)| path.starts_with(ENTRIES)) {
        hash.update(path.as_bytes());
        hash.update(b"\n");
        hash.update(Sha256::digest(file));
    }
    hex::encode(hash.finalize())
}

/// Says exactly what a set is, with everything in it. Compare it with [`crate::Vault::seen_there`].
pub fn digest_of_all(files: &Files) -> String {
    let mut all = Sha256::new();
    for (path, file) in files {
        all.update(path.as_bytes());
        all.update(b"\n");
        all.update(Sha256::digest(file));
    }
    hex::encode(all.finalize())
}

pub fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn sealed(key: &VaultKey, path: &str, entry: &Entry) -> Result<Vec<u8>> {
    key.seal(path, &json(entry)?)
}

fn open_with(keys: &[&VaultKey], path: &str, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, Closed> {
    let mut opened = keys.iter().map(|key| key.open(path, file));
    opened.find(Result::is_ok).unwrap_or(Err(Closed::Damaged))
}

pub fn opened(keys: &[&VaultKey], path: &str, file: &[u8]) -> Result<Entry, Closed> {
    let text = open_with(keys, path, file)?;
    serde_json::from_slice(&text).map_err(|_| Closed::Damaged)
}

/// A set that somebody has opened with the 24 words, without taking anything of it.
pub struct Set {
    /// Who has written it last, and when. `None` if that isn't signed.
    pub written: Option<Stamp>,
    /// The computers in it that the words vouch for.
    pub computers: Vec<String>,
    /// The key of the vault comes from the words or from one of these computers. **Otherwise a stranger can have made this set.** They would
    /// only need the public half of the recovery key.
    pub is_vouched: bool,
    /// So many entries don't open: the drive has damaged them, or they are from a newer Doma.
    pub unread: usize,
    pub(crate) entries: BTreeMap<String, Entry>,
}

impl std::fmt::Debug for Set {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Set")
            .field("written", &self.written)
            .field("computers", &self.computers)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Set {
    pub fn open(files: &Files, recovery: &RecoveryKey) -> Result<Set> {
        check_size(files)?;
        let (Some(list), Some(key)) = (files.get(KEYS), files.get(KEY)) else {
            return Err(Error::NothingThere);
        };
        let circle = recovery.circle(&text(list))?;
        let damaged = || Error::Other("The key of the vault is damaged.".into());
        let written = Written::parse(&recovery.open(key)?).ok_or_else(damaged)?;
        let current = written.current().ok_or_else(damaged)?;
        let statement = written.statement();
        let mut proofs = written.proofs.iter();
        let is_vouched = proofs.any(|proof| circle.signer(SIGNED_AS, &statement, proof).is_some());
        let keys = [&current.key];
        let mark = Mark::of(files, &keys, |what, text, proof| {
            circle.signer(what, text, proof)
        });
        let entries = files.iter().filter(|(path, _)| is_entry(path));
        let all = entries.clone().count();
        let entries: BTreeMap<String, Entry> = entries
            .filter_map(|(path, file)| Some((path.clone(), opened(&keys, path, file).ok()?)))
            .collect();
        Ok(Set {
            written: mark.map(|mark| mark.at),
            computers: circle.computers(),
            is_vouched,
            unread: all - entries.len(),
            entries,
        })
    }

    /// How many entries somebody would see.
    pub fn count(&self) -> usize {
        let entries = self.entries.values();
        entries.filter(|entry| crate::is_there(entry)).count()
    }
}
