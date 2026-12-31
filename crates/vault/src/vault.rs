//! All entries of this computer, and what it exchanges with the owner's other ones.
//!
//! # The files
//!
//! | In the set | What |
//! | --- | --- |
//! | `secrets/keys.toml` | The owner's computers and the recovery key, see `doma-secrets` |
//! | `secrets/vault.age` | The key of the vault, for each of them. Signed by whoever made it |
//! | `entries/<digit>/<31 digits>` | An entry, sealed with that key |
//! | `mark` | Who has written this set, when, and what belongs to it. Sealed, too |
//!
//! Beside that, a computer has small files that it shows to nobody: its own key, whom it trusts, the key of the vault, and what it has seen
//! last. They are in a [`Drawer`], and whoever makes that one seals them.

use crate::entry::{Entry, Stamp};
use crate::seal::{Closed, VaultKey, random};
use crate::{Error, Result};
use doma_secrets::{Access, Asking, Drawer, For, RecoveryKey, Secrets};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroizing;

/// A set of files, by their paths.
pub type Files = BTreeMap<String, Vec<u8>>;

const KEYS: &str = "secrets/keys.toml";
const KEY: &str = "secrets/vault.age";
const MARK: &str = "mark";
const ENTRIES: &str = "entries/";
/// The names of the files that only this computer has. `doma-secrets` has two more, [`doma_secrets::COMPUTER`] and
/// [`doma_secrets::TRUSTS`].
const OWN_KEYS: &str = "vault-key";
const SEEN: &str = "seen";
const SIGNED_AS: &str = "key of Doma Keys";
/// Nobody has so many. More would only keep the computer busy.
const MOST_FILES: usize = 20_000;
const LARGEST: usize = 1 << 20;

/// What the owner should know about the set that came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// It is older than what was there before. It was put back by hand, or somebody else did that.
    WentBack { there: Option<Stamp> },
    /// Files are missing in it, or there are others than its writer put there.
    NotWhole,
    /// These don't open. They were left out, and what this computer has stays.
    Strange(Vec<String>),
    /// The key of the vault wasn't made by a computer that this one or the recovery key knows.
    KeyFromStranger,
    /// Another computer has taken this one off the list. It keeps what it has, and gets nothing new until the owner
    /// lets it in again.
    Removed,
    /// This computer isn't one of those that have this set. [`Vault::enter`] or [`Vault::ask`] is the way in.
    NotIn,
}

#[derive(Serialize, Deserialize)]
struct Mark {
    /// Grows by one with each set. Two sets never have the same, because Git takes one after the other.
    counter: u64,
    at: Stamp,
    entries: String,
    /// The list of computers. A computer that asks to be let in changes that one without the key of the vault.
    keys: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    counter: u64,
    generation: u32,
    /// `keys.toml` as both sides had it last.
    keys: String,
}

/// What is in `vault.age`.
#[derive(Serialize, Deserialize)]
struct Written {
    /// One more each time that a computer is removed.
    generation: u32,
    key: Zeroizing<String>,
    proofs: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct Current {
    generation: u32,
    key: VaultKey,
}

/// `vault-key`: this computer's own copy of the key of the vault. So no list that comes from somewhere can close the vault here.
///
/// **An earlier key stays in it until the last file under it is sealed anew.** Otherwise a power cut in the middle would leave files that
/// nobody can open.
#[derive(Serialize, Deserialize)]
struct OwnKeys {
    /// The one that counts first.
    keys: Vec<OwnKey>,
}

#[derive(Serialize, Deserialize)]
struct OwnKey {
    generation: u32,
    key: Zeroizing<String>,
}

impl OwnKey {
    fn of(current: &Current) -> OwnKey {
        OwnKey {
            generation: current.generation,
            key: Zeroizing::new(hex::encode(current.key.bytes())),
        }
    }

    fn open(&self) -> Option<Current> {
        let mut key = Zeroizing::new([0; 32]);
        hex::decode_to_slice(self.key.as_bytes(), key.as_mut_slice()).ok()?;
        Some(Current {
            generation: self.generation,
            key: VaultKey::from_bytes(key),
        })
    }
}

struct Kept {
    entry: Entry,
    /// Stays as it is until the entry changes. Otherwise every file would be another one each time.
    sealed: Vec<u8>,
}

pub struct Vault {
    folder: PathBuf,
    own: Arc<dyn Drawer>,
    computer: String,
    secrets: Secrets,
    current: Current,
    /// Earlier keys, while there are files under them.
    earlier: Vec<Current>,
    /// Files that don't open. They stay as they are.
    unreadable: BTreeSet<String>,
    entries: BTreeMap<String, Kept>,
    seen: Seen,
    /// The set there isn't for this computer any more, so it has nothing to send.
    outside: bool,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("computer", &self.computer)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Written {
    fn statement(&self) -> Vec<u8> {
        [
            self.generation.to_string().as_bytes(),
            b"\n",
            self.key.as_bytes(),
        ]
        .concat()
    }

    fn current(&self) -> Option<Current> {
        let own = OwnKey {
            generation: self.generation,
            key: self.key.clone(),
        };
        own.open()
    }
}

impl Current {
    /// Which of two keys counts. If two computers were removed at the same moment, both sides choose the same one.
    fn wins_over(&self, other: &Current) -> bool {
        (self.generation, other.key.bytes()) > (other.generation, self.key.bytes())
    }
}

impl Vault {
    /// The first one of this computer, with a new key. **Nobody has typed the 24 words yet, so it is only here,** and nothing but `own` opens
    /// it. Refuses if there is anything already.
    pub fn new(folder: &Path, own: Arc<dyn Drawer>, computer: &str) -> Result<Vault> {
        let there = own.read(OWN_KEYS).map_err(own_failed)?.is_some();
        if there || folder.join(ENTRIES).exists() {
            return Err(Error::Other(
                "There are entries of Doma Keys here already.".into(),
            ));
        }
        make_folder(folder)?;
        let vault = Vault {
            folder: folder.into(),
            secrets: Secrets::open_with(folder, own.clone())?,
            own,
            computer: computer.into(),
            current: Current {
                generation: 1,
                key: VaultKey::generate()?,
            },
            earlier: Vec::new(),
            unreadable: BTreeSet::new(),
            entries: BTreeMap::new(),
            seen: Seen::default(),
            outside: false,
        };
        vault.keep_keys()?;
        Ok(vault)
    }

    /// The vault of this computer, as it is on the disk. Finishes what a power cut has interrupted.
    pub fn open(folder: &Path, own: Arc<dyn Drawer>, computer: &str) -> Result<Vault> {
        let damaged = || Error::Other("The key of your vault is damaged.".into());
        let keys = own.read(OWN_KEYS).map_err(own_failed)?;
        let keys: OwnKeys =
            serde_json::from_slice(&keys.ok_or_else(damaged)?).map_err(|_| damaged())?;
        let mut keys = keys.keys.iter().map(OwnKey::open);
        let current = keys.next().flatten().ok_or_else(damaged)?;
        let earlier: Vec<Current> = keys.flatten().collect();
        let seen = own.read(SEEN).map_err(own_failed)?.unwrap_or_default();
        make_folder(folder)?;
        let mut vault = Vault {
            folder: folder.into(),
            secrets: Secrets::open_with(folder, own.clone())?,
            own,
            computer: computer.into(),
            current,
            earlier,
            unreadable: BTreeSet::new(),
            entries: BTreeMap::new(),
            seen: serde_json::from_slice(&seen).unwrap_or_default(),
            outside: false,
        };
        vault.read_entries()?;
        if !vault.earlier.is_empty() {
            vault.seal_all()?;
        }
        Ok(vault)
    }

    fn read_entries(&mut self) -> Result<()> {
        let folders = std::fs::read_dir(self.folder.join(ENTRIES)).into_iter();
        for folder in folders.flatten().flatten() {
            for file in std::fs::read_dir(folder.path()).map_err(io(&folder.path()))? {
                let file = file.map_err(io(&folder.path()))?.path();
                let path = file.strip_prefix(&self.folder).ok().and_then(Path::to_str);
                let Some(path) = path.filter(|path| is_entry(path)) else {
                    continue;
                };
                let mut keys = vec![&self.current.key];
                keys.extend(self.earlier.iter().map(|earlier| &earlier.key));
                // One file that is damaged doesn't close the rest.
                let sealed = read(&file).unwrap_or_default();
                match opened(&keys, path, &sealed) {
                    Ok(entry) => {
                        self.entries.insert(path.into(), Kept { entry, sealed });
                    }
                    Err(_) => {
                        self.unreadable.insert(path.into());
                    }
                }
            }
        }
        Ok(())
    }

    /// So many files on this disk don't open. They stay as they are, and the next set or copy that has them brings them back.
    pub fn unreadable(&self) -> usize {
        self.unreadable.len()
    }

    /// Whether the 24 words open what is here ([`Access::Allowed`]). Until they are typed, one forgotten password would lose everything.
    pub fn access(&self) -> Result<Access> {
        Ok(self.secrets.access()?)
    }

    /// The owner has written the words down and typed them back. From now on they open everything here, and there is something to
    /// [send](Vault::to_send).
    ///
    /// Only if the owner's repository has no set of another computer. Otherwise [`Vault::enter`] is the way.
    pub fn set_words(&mut self, recovery: &RecoveryKey) -> Result<()> {
        self.secrets.set_up(&self.computer, recovery)?;
        self.write_key(Some(recovery), BTreeSet::new())
    }

    /// Joins the owner's other computers. With the 24 words it is let in right away. Without them, another computer must have allowed it
    /// after [`Vault::ask`]. What was here before joins theirs.
    pub fn enter(
        &mut self,
        recovery: Option<&RecoveryKey>,
        there: &Files,
        now: u64,
    ) -> Result<Vec<Notice>> {
        let (Some(_), Some(_)) = (there.get(KEYS), there.get(KEY)) else {
            return Err(Error::NothingThere);
        };
        for path in [KEYS, KEY] {
            write(&self.folder.join(path), &there[path])?;
        }
        if let Some(recovery) = recovery {
            self.secrets.recover(&self.computer, recovery)?;
        }
        let (current, trusted, proofs) =
            written(&self.secrets, &self.secrets.read_password("vault")?)
                .ok_or_else(|| Error::Other("The key of the vault is damaged.".into()))?;
        self.seen = Seen::default();
        self.outside = false;
        let mut notices = Vec::new();
        if current.key.bytes() != self.current.key.bytes() {
            let earlier = std::mem::replace(&mut self.current, current);
            self.earlier.insert(0, earlier);
            self.keep_keys()?;
        }
        if trusted {
            // Whoever comes later may know only this computer.
            self.write_key(recovery, proofs)?;
        } else {
            notices.push(Notice::KeyFromStranger);
        }
        if !self.earlier.is_empty() {
            self.seal_all()?;
        }
        notices.extend(self.take_in(there, now)?);
        Ok(notices)
    }

    /// Asks the owner's other computers to be let in, and says what to send. The code is for both screens.
    pub fn ask(&mut self, there: &Files) -> Result<(Asking, Files)> {
        let keys = there.get(KEYS).ok_or(Error::NothingThere)?;
        write(&self.folder.join(KEYS), keys)?;
        if let Some(key) = there.get(KEY) {
            write(&self.folder.join(KEY), key)?;
        }
        let asking = self.secrets.ask(&self.computer)?;
        let mut files = there.clone();
        files.insert(KEYS.into(), read(&self.folder.join(KEYS))?);
        Ok((asking, files))
    }

    /// Whether another computer has let this one in.
    pub fn is_let_in(&self, there: &Files) -> Result<bool> {
        let keys = there.get(KEYS).ok_or(Error::NothingThere)?;
        write(&self.folder.join(KEYS), keys)?;
        self.is_allowed()
    }

    pub fn asking(&self) -> Result<Vec<Asking>> {
        Ok(self.secrets.asking()?)
    }

    pub fn allow(&self, asking: &Asking) -> Result<()> {
        self.secrets.allow(asking)?;
        let proofs = self.proofs()?;
        self.write_key(None, proofs)
    }

    pub fn computers(&self) -> Result<Vec<String>> {
        Ok(self.secrets.computers()?)
    }

    /// Takes a computer off the list, because it was lost or sold. It has read everything, so [`Vault::known_to`] says
    /// what to change. From now on there is another key, so it can neither read nor write what comes after this.
    pub fn remove_computer(&mut self, computer: &str, now: u64) -> Result<()> {
        if computer == self.computer || !self.computers()?.iter().any(|known| known == computer) {
            return Err(Error::Other(format!(
                "{computer} isn't one of your other computers."
            )));
        }
        // The new key is on the disk before anything is sealed with it, and the earlier one stays until nothing is any more.
        let new = Current {
            generation: self.current.generation + 1,
            key: VaultKey::generate()?,
        };
        self.earlier
            .insert(0, std::mem::replace(&mut self.current, new));
        self.keep_keys()?;
        self.secrets.remove_computer(computer)?;
        self.write_key(None, BTreeSet::new())?;
        self.seal_all()?;
        let mut lost = Entry::new("removed-computer", self.stamp(now));
        lost.set("title", Some(computer), self.stamp(now));
        self.add(lost)?;
        Ok(())
    }

    /// Entries with a password or key from before the last computer was removed.
    pub fn known_to_removed(&self) -> Vec<&str> {
        let all = || self.entries.iter();
        let removed = all().filter(|(_, kept)| kept.entry.kind == "removed-computer");
        let Some(last) = removed.map(|(_, kept)| kept.entry.made.time).max() else {
            return Vec::new();
        };
        let known = all().filter(|(_, kept)| {
            let entry = &kept.entry;
            let kind = doma_keys::Kind::parse(&entry.kind);
            let mut fields = entry
                .names()
                .filter(|name| doma_keys::is_secret(&kind, name));
            entry.deleted().is_none()
                && fields.any(|name| entry.since(name).is_some_and(|at| at.time <= last))
        });
        known.map(|(name, _)| name.as_str()).collect()
    }

    fn proofs(&self) -> Result<BTreeSet<String>> {
        let written = written(&self.secrets, &self.secrets.read_password("vault")?);
        Ok(written.map(|(_, _, proofs)| proofs).unwrap_or_default())
    }

    fn write_key(&self, recovery: Option<&RecoveryKey>, proofs: BTreeSet<String>) -> Result<()> {
        let mut written = Written {
            generation: self.current.generation,
            key: Zeroizing::new(hex::encode(self.current.key.bytes())),
            proofs,
        };
        let statement = Zeroizing::new(written.statement());
        written
            .proofs
            .insert(self.secrets.sign(SIGNED_AS, &statement));
        if let Some(recovery) = recovery {
            written.proofs.insert(recovery.sign(SIGNED_AS, &statement));
        }
        let text = Zeroizing::new(json(&written)?);
        self.secrets.encrypt_password("vault", &text, &For::All)?;
        Ok(())
    }

    fn keep_keys(&self) -> Result<()> {
        let all = std::iter::once(&self.current).chain(&self.earlier);
        let all = OwnKeys {
            keys: all.map(OwnKey::of).collect(),
        };
        let text = Zeroizing::new(json(&all)?);
        self.own.write(OWN_KEYS, &text).map_err(own_failed)
    }

    /// Seals everything with the key that counts, and only then lets go of the earlier ones.
    fn seal_all(&mut self) -> Result<()> {
        for (path, kept) in &mut self.entries {
            kept.sealed = sealed(&self.current.key, path, &kept.entry)?;
        }
        let all = self.entries.iter();
        write_all(&self.folder, all.map(|(path, kept)| (path, &kept.sealed)))?;
        self.earlier.clear();
        self.keep_keys()
    }

    fn stamp(&self, now: u64) -> Stamp {
        Stamp {
            time: now,
            by: self.computer.clone(),
        }
    }

    /// Everything, also what is deleted.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Entry)> {
        let entries = self.entries.iter();
        entries.map(|(name, kept)| (name.as_str(), &kept.entry))
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name).map(|kept| &kept.entry)
    }

    pub fn add(&mut self, entry: Entry) -> Result<String> {
        let mut names = self.add_all(vec![entry])?;
        names.pop().ok_or(Error::Gone)
    }

    /// Adds many at once, as after an import. All of them, or none.
    pub fn add_all(&mut self, entries: Vec<Entry>) -> Result<Vec<String>> {
        let mut new = Vec::with_capacity(entries.len());
        for entry in entries {
            // In 16 folders, because Git writes the whole list of a folder again for each change in it.
            let name = hex::encode(random::<16>()?.as_slice());
            let path = format!("{ENTRIES}{}/{}", &name[..1], &name[1..]);
            let sealed = sealed(&self.current.key, &path, &entry)?;
            new.push((path, Kept { entry, sealed }));
        }
        write_all(
            &self.folder,
            new.iter().map(|(path, kept)| (path, &kept.sealed)),
        )?;
        let names = new.iter().map(|(path, _)| path.clone()).collect();
        self.entries.extend(new);
        Ok(names)
    }

    /// A name for an entry that isn't there yet.
    pub(crate) fn new_name() -> Result<String> {
        let name = hex::encode(random::<16>()?.as_slice());
        Ok(format!("{ENTRIES}{}/{}", &name[..1], &name[1..]))
    }

    /// Puts new and changed entries on the disk together. All of them, or none if it is full.
    pub(crate) fn put_all(&mut self, entries: BTreeMap<String, Entry>) -> Result<()> {
        let mut new = Vec::with_capacity(entries.len());
        for (path, entry) in entries {
            let sealed = sealed(&self.current.key, &path, &entry)?;
            new.push((path, Kept { entry, sealed }));
        }
        write_all(
            &self.folder,
            new.iter().map(|(path, kept)| (path, &kept.sealed)),
        )?;
        self.entries.extend(new);
        Ok(())
    }

    /// Changes an entry. The closure gets the time that this change has.
    pub fn change(
        &mut self,
        name: &str,
        now: u64,
        change: impl FnOnce(&mut Entry, Stamp),
    ) -> Result<()> {
        let mut entry = self.get(name).ok_or(Error::Gone)?.clone();
        let at = entry.next(now, &self.computer);
        change(&mut entry, at);
        self.keep(name.into(), entry)
    }

    /// For a copy, which knows the names already.
    pub(crate) fn put(&mut self, name: String, entry: Entry) -> Result<()> {
        if !is_entry(&name) {
            return Err(Error::Other("This copy isn't from Doma Keys.".into()));
        }
        self.keep(name, entry)
    }

    fn keep(&mut self, name: String, entry: Entry) -> Result<()> {
        let sealed = sealed(&self.current.key, &name, &entry)?;
        write(&self.folder.join(&name), &sealed)?;
        self.entries.insert(name, Kept { entry, sealed });
        Ok(())
    }

    /// Takes in what the owner's other computers have done. Whatever comes, nothing that this computer has is lost.
    pub fn take_in(&mut self, there: &Files, now: u64) -> Result<Vec<Notice>> {
        if there.len() > MOST_FILES || there.values().any(|file| file.len() > LARGEST) {
            return Err(Error::Other(
                "What is in your repository can't be from Doma Keys. It is far too large.".into(),
            ));
        }
        match self.access()? {
            Access::Allowed { .. } => self.outside = false,
            Access::Removed => {
                self.outside = true;
                return Ok(vec![Notice::Removed]);
            }
            _ => return Ok(vec![Notice::NotIn]),
        }
        let mut notices = Vec::new();
        let theirs = self.take_in_keys(there, &mut notices)?;
        // It can't check that, because it can't open anything there any more. So nothing here changes.
        let listed = there
            .get(KEYS)
            .is_none_or(|list| self.secrets.is_listed(&text(list)));
        self.outside = !self.is_allowed()? || !listed && notices.contains(&Notice::KeyFromStranger);
        if self.outside {
            return Ok(vec![Notice::Removed]);
        }
        let mut keys = vec![&self.current.key];
        keys.extend(&theirs);

        let mark = mark_of(there, &keys);
        match &mark {
            Some(mark) if mark.counter >= self.seen.counter => {
                if mark.entries != digest(there) {
                    notices.push(Notice::NotWhole);
                }
                self.seen.counter = mark.counter;
            }
            mark if self.seen.counter > 0 => notices.push(Notice::WentBack {
                there: mark.as_ref().map(|mark| mark.at.clone()),
            }),
            _ => {}
        }

        let mut strange = Vec::new();
        let mut new = Vec::new();
        for (path, file) in there {
            if [KEYS, KEY, MARK].contains(&path.as_str()) {
                continue;
            }
            let mine = self.entries.get(path);
            if mine.is_some_and(|mine| mine.sealed == *file) {
                continue;
            }
            let Some(theirs) = Some(path)
                .filter(|path| is_entry(path))
                .and_then(|path| opened(&keys, path, file).ok())
            else {
                strange.push(path.clone());
                continue;
            };
            let mut both = match mine {
                Some(mine) => mine.entry.merge(&theirs),
                None => theirs.clone(),
            };
            both.tidy(now);
            if mine.is_some_and(|mine| mine.entry == both) {
                continue;
            }
            // The file as it came, if it says the same. Then there is nothing to send.
            let sealed = match both == theirs && self.current.key.open(path, file).is_ok() {
                true => file.clone(),
                false => sealed(&self.current.key, path, &both)?,
            };
            new.push((
                path.clone(),
                Kept {
                    entry: both,
                    sealed,
                },
            ));
        }
        write_all(
            &self.folder,
            new.iter().map(|(path, kept)| (path, &kept.sealed)),
        )?;
        for (path, _) in &new {
            self.unreadable.remove(path);
        }
        self.entries.extend(new);
        if !strange.is_empty() {
            notices.push(Notice::Strange(strange));
        }
        self.remember()?;
        Ok(notices)
    }

    /// The list of computers and the key of the vault. Returns the key that the set was sealed with, if it may count.
    fn take_in_keys(
        &mut self,
        there: &Files,
        notices: &mut Vec<Notice>,
    ) -> Result<Option<VaultKey>> {
        let mine = self.list()?;
        let theirs = there.get(KEYS).map(|file| text(file));
        // Everybody who can write to the repository can write to the list. So at first, it can only add computers, and
        // those count only if somebody has signed them whom this computer trusts.
        if let Some(theirs) = theirs.as_ref().filter(|theirs| **theirs != mine) {
            match doma_secrets::add_keys(&mine, theirs) {
                Ok(both) => self.put_list(&both)?,
                Err(error @ doma_secrets::Error::Newer) => return Err(error.into()),
                // Somebody has damaged it. Ours takes its place.
                Err(_) => notices.push(Notice::NotWhole),
            }
        }
        let key = self.take_in_key(there, notices)?;
        let mut keys = vec![&self.current.key];
        keys.extend(&key);
        // Who has sealed the mark has the key of the vault. Now the list can also take computers away.
        if let (Some(mark), Some(theirs)) = (mark_of(there, &keys), theirs)
            && mark.keys == hash(theirs.as_bytes())
            && mark.counter >= self.seen.counter
        {
            let mine = self.list()?;
            if theirs != mine {
                self.put_list(&doma_secrets::merge_keys(&self.seen.keys, &mine, &theirs)?)?;
            }
            self.seen.keys = theirs;
        }
        Ok(key)
    }

    fn list(&self) -> Result<String> {
        Ok(text(&read(&self.folder.join(KEYS))?))
    }

    fn put_list(&self, list: &str) -> Result<()> {
        write(&self.folder.join(KEYS), list.as_bytes())?;
        if self.is_allowed()? {
            // Finishes the list, and encrypts the key of the vault for whoever is on it now.
            self.secrets.refresh()?;
        }
        Ok(())
    }

    fn is_allowed(&self) -> Result<bool> {
        Ok(matches!(self.access()?, Access::Allowed { .. }))
    }

    fn take_in_key(
        &mut self,
        there: &Files,
        notices: &mut Vec<Notice>,
    ) -> Result<Option<VaultKey>> {
        let Some(file) = there.get(KEY) else {
            return Ok(None);
        };
        if *file == read(&self.folder.join(KEY))? {
            return Ok(None);
        }
        let theirs = match self.secrets.decrypt(KEY, file) {
            Ok(content) => written(&self.secrets, &content),
            Err(_) => None,
        };
        let Some((theirs, true, mut proofs)) = theirs else {
            // A computer that has just come in can't open the file from before, which wasn't for it. It has the key from
            // the recovery key, though, and then the rest opens with it.
            if mark_of(there, &[&self.current.key]).is_none() {
                notices.push(Notice::KeyFromStranger);
            }
            return Ok(None);
        };
        // A computer that was removed still has the old key. What it writes with that doesn't count any more, once the
        // new key was there.
        if theirs.generation < self.seen.generation {
            return Ok(None);
        }
        let key = theirs.key.clone();
        if theirs.key.bytes() == self.current.key.bytes() {
            let mine = self.proofs()?;
            if proofs.is_superset(&mine) {
                // Two files for the same key. Take theirs, or both sides would send their own for ever.
                write(&self.folder.join(KEY), file)?;
                self.secrets.refresh()?;
            } else {
                proofs.extend(mine);
                self.write_key(None, proofs)?;
            }
        } else if theirs.wins_over(&self.current) {
            self.earlier
                .insert(0, std::mem::replace(&mut self.current, theirs));
            self.keep_keys()?;
            self.write_key(None, proofs)?;
            self.seal_all()?;
        }
        Ok(Some(key))
    }

    /// The whole set as it should be there, or `None` if it is like that already.
    pub fn to_send(&self, there: &Files, now: u64) -> Result<Option<Files>> {
        // Without the 24 words, nobody else could open it.
        if self.outside || !self.is_allowed()? {
            return Ok(None);
        }
        let mut files = Files::new();
        for path in [KEYS, KEY] {
            files.insert(path.into(), read(&self.folder.join(path))?);
        }
        let entries = self.entries.iter();
        files.extend(entries.map(|(path, kept)| (path.clone(), kept.sealed.clone())));
        let same = there.len() == files.len() + 1
            && files
                .iter()
                .all(|(path, file)| there.get(path) == Some(file));
        let whole = mark_of(there, &[&self.current.key]).is_some_and(|mark| {
            mark.entries == digest(there)
                && mark.keys == hash(&there[KEYS])
                && mark.counter >= self.seen.counter
        });
        if same && whole {
            return Ok(None);
        }
        let mark = Mark {
            counter: self.seen.counter + 1,
            at: self.stamp(now),
            entries: digest(&files),
            keys: hash(&files[KEYS]),
        };
        files.insert(MARK.into(), self.current.key.seal(MARK, &json(&mark)?)?);
        Ok(Some(files))
    }

    /// The set is there now. Only call it once the repository has said so.
    pub fn sent(&mut self, files: &Files) -> Result<()> {
        let mark = mark_of(files, &[&self.current.key]).ok_or(Error::NothingThere)?;
        self.seen = Seen {
            counter: mark.counter,
            generation: self.current.generation,
            keys: text(&files[KEYS]),
        };
        self.remember()
    }

    fn remember(&self) -> Result<()> {
        self.own.write(SEEN, &json(&self.seen)?).map_err(own_failed)
    }

    /// Who has written the set last, and when. For the owner, before a new computer believes it.
    pub fn written_by(&self, there: &Files) -> Option<Stamp> {
        mark_of(there, &[&self.current.key]).map(|mark| mark.at)
    }

    pub(crate) fn secrets(&self) -> &Secrets {
        &self.secrets
    }
}

fn own_failed(error: std::io::Error) -> Error {
    Error::Other(format!(
        "What only this computer has can't be read or written: {error}."
    ))
}

/// The key, whether somebody whom this computer trusts has signed it, and all signatures.
fn written(secrets: &Secrets, content: &[u8]) -> Option<(Current, bool, BTreeSet<String>)> {
    let written: Written = serde_json::from_slice(content).ok()?;
    let statement = Zeroizing::new(written.statement());
    let trusted = written.proofs.iter().any(|proof| {
        secrets
            .is_signed(SIGNED_AS, &statement, proof)
            .unwrap_or_default()
    });
    Some((written.current()?, trusted, written.proofs))
}

fn is_entry(path: &str) -> bool {
    let digit = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    path.strip_prefix(ENTRIES)
        .and_then(|name| name.split_once('/'))
        .is_some_and(|(folder, name)| {
            folder.len() == 1 && name.len() == 31 && folder.bytes().chain(name.bytes()).all(digit)
        })
}

/// Says exactly which entries a set has, and which version of each.
fn digest(files: &Files) -> String {
    let mut hash = Sha256::new();
    for (path, file) in files.iter().filter(|(path, _)| path.starts_with(ENTRIES)) {
        hash.update(path.as_bytes());
        hash.update(b"\n");
        hash.update(Sha256::digest(file));
    }
    hex::encode(hash.finalize())
}

fn mark_of(there: &Files, keys: &[&VaultKey]) -> Option<Mark> {
    let mark = open_with(keys, MARK, there.get(MARK)?).ok()?;
    serde_json::from_slice(&mark).ok()
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn sealed(key: &VaultKey, path: &str, entry: &Entry) -> Result<Vec<u8>> {
    key.seal(path, &Zeroizing::new(json(entry)?))
}

fn open_with(keys: &[&VaultKey], path: &str, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, Closed> {
    let mut opened = keys.iter().map(|key| key.open(path, file));
    opened.find(Result::is_ok).unwrap_or(Err(Closed::Damaged))
}

fn opened(keys: &[&VaultKey], path: &str, file: &[u8]) -> Result<Entry, Closed> {
    let text = open_with(keys, path, file)?;
    serde_json::from_slice(&text).map_err(|_| Closed::Damaged)
}

fn json(what: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(what).map_err(|e| Error::Other(format!("This can't be written: {e}.")))
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.to_owned();
    move |error| Error::Io { path, error }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(io(path))
}

fn make_folder(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(io(path))
}

/// Beside its place first, and then there in one step.
fn write(path: &Path, content: &[u8]) -> Result<()> {
    let beside = beside(path)?;
    let mut file = std::fs::File::create(&beside).map_err(io(&beside))?;
    file.write_all(content).map_err(io(&beside))?;
    file.sync_data().map_err(io(&beside))?;
    std::fs::rename(&beside, path).map_err(io(path))?;
    // Only then the new name is on the disk, too. Somebody deletes an old file after this.
    let folder = path.parent().unwrap_or(Path::new("/"));
    let folder = std::fs::File::open(folder).map_err(io(folder))?;
    folder.sync_all().map_err(io(path))
}

/// The same for many files. The disk is asked once and not for each of them, which takes seconds with a few hundred.
fn write_all<'a>(
    folder: &Path,
    files: impl Iterator<Item = (&'a String, &'a Vec<u8>)> + Clone,
) -> Result<()> {
    if files.clone().next().is_none() {
        return Ok(());
    }
    for (path, content) in files.clone() {
        let beside = beside(&folder.join(path))?;
        std::fs::write(&beside, content).map_err(io(&beside))?;
    }
    let disk = std::fs::File::open(folder).map_err(io(folder))?;
    rustix::fs::syncfs(&disk).map_err(|e| io(folder)(e.into()))?;
    for (path, _) in files {
        let path = folder.join(path);
        std::fs::rename(beside(&path)?, &path).map_err(io(&path))?;
    }
    // The new names.
    rustix::fs::syncfs(&disk).map_err(|e| io(folder)(e.into()))
}

fn beside(path: &Path) -> Result<PathBuf> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    make_folder(folder)?;
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    Ok(folder.join(name))
}
