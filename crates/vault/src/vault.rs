//! All entries of this computer.
//!
//! Its folder has the same files as the set in the repository (`set.rs`), apart from the mark. Beside that, a computer has small files that
//! it shows to nobody: its own key, whom it trusts, the key of the vault, and what it has seen last. They are in a [`Drawer`], and whoever
//! makes that one seals them.

use crate::disk::{finish, io, json, make_folder, read, write, write_all};
use crate::entry::{Entry, Stamp};
use crate::keys::{Current, OwnKeys, Removing, SIGNED_AS, Written};
use crate::seal::{is_newer, random};
use crate::set::{ENTRIES, Files, KEY, KEYS, LARGEST, MOST_FILES, is_entry, opened, sealed, text};
use crate::twice::{self, Whole};
use crate::{Error, Result};
use doma_secrets::{
    Access, Asking, COMPUTER, Drawer, For, RecoveryKey, Secrets, TRUSTS, is_usable,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The names of the files that only this computer has. `doma-secrets` has two more, [`doma_secrets::COMPUTER`] and
/// [`doma_secrets::TRUSTS`].
const OWN_KEYS: &str = "vault-key";
const SEEN: &str = "seen";
/// Beside the entries, with the same names below it.
const NEWER: &str = "newer/";
/// Those of them that nothing can make again. A [`Drawer`] on a disk keeps them [twice](crate::twice).
pub const NEEDED: [&str; 3] = [OWN_KEYS, COMPUTER, TRUSTS];

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Seen {
    pub counter: u64,
    /// Of the key in the set. What an earlier one has sealed doesn't count any more.
    pub generation: u32,
    /// `keys.toml` as both sides had it last.
    pub keys: String,
    /// The whole set as it was there last, by its checksum.
    pub there: String,
    /// The entries and computers of this one, as they were when a set with exactly those came back from there.
    pub together: String,
    /// What was there at the last look, by what it [says](Vault::says).
    pub lies_there: String,
    /// What this computer has said last, and in whose places it has put that back since. See [`Vault::has_news`].
    pub said: String,
    pub put_over: BTreeSet<String>,
    /// Who asks, and at which look that was new. One number more each time that somebody new does.
    pub asks: BTreeMap<String, u64>,
}

pub(crate) struct Kept {
    pub entry: Entry,
    /// Stays as it is until the entry changes. Otherwise every file would be another one each time.
    pub sealed: Vec<u8>,
}

/// What this computer and the set in the repository have to do with each other. Only for this moment, the next look says it anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Standing {
    #[default]
    In,
    /// The set isn't for this computer, so it has nothing to send.
    Outside,
    /// Both know the same 24 words, but the other one hasn't encrypted its key for this computer yet. Until it does, this one only adds
    /// itself to the list.
    Waits,
}

pub struct Vault {
    pub(crate) folder: PathBuf,
    own: Arc<dyn Drawer>,
    pub(crate) computer: String,
    pub(crate) secrets: Secrets,
    pub(crate) current: Current,
    /// Earlier keys, while there are files under them.
    earlier: Vec<Current>,
    /// A computer that is on its way out.
    removing: Option<Removing>,
    entries: BTreeMap<String, Kept>,
    /// Files from a newer Doma. They stay as they are, here and in the set. **On this disk they are beside the entries and not in their place:** an
    /// entry here can have a change that the other computer has never seen, and an update puts both together.
    pub(crate) newer: Files,
    /// Files that don't open. They stay as they are.
    unreadable: BTreeSet<String>,
    pub(crate) seen: Seen,
    pub(crate) standing: Standing,
    changed: BTreeSet<String>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("computer", &self.computer)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

fn own_failed(error: std::io::Error) -> Error {
    Error::Other(format!(
        "What only this computer has can't be read or written: {error}."
    ))
}

impl Vault {
    /// The vault of this computer. If there is nothing at all yet, it begins one with a new key. **Nobody has typed the 24 words then, so
    /// it is only here,** and nothing but `own` opens it.
    ///
    /// Entries without their key are [`Error::Damaged`], and never a new beginning. [`Vault::again`] is for that.
    pub fn begin(folder: &Path, own: Arc<dyn Drawer>, computer: &str) -> Result<Vault> {
        let there = own.read(OWN_KEYS).map_err(own_failed)?.is_some();
        match there || folder.join(ENTRIES).exists() || folder.join(KEY).exists() {
            true => Vault::open(folder, own, computer),
            false => Vault::new(folder, own, computer),
        }
    }

    fn with(
        folder: &Path,
        own: Arc<dyn Drawer>,
        computer: &str,
        current: Current,
    ) -> Result<Vault> {
        make_folder(folder)?;
        Ok(Vault {
            folder: folder.into(),
            secrets: Secrets::open_with(folder, own.clone())?,
            own,
            computer: computer.into(),
            current,
            earlier: Vec::new(),
            removing: None,
            entries: BTreeMap::new(),
            newer: Files::new(),
            unreadable: BTreeSet::new(),
            seen: Seen::default(),
            standing: Standing::default(),
            changed: BTreeSet::new(),
        })
    }

    /// See [`Vault::begin`]. Refuses if there is anything already.
    pub fn new(folder: &Path, own: Arc<dyn Drawer>, computer: &str) -> Result<Vault> {
        let there = own.read(OWN_KEYS).map_err(own_failed)?.is_some();
        if there || folder.join(ENTRIES).exists() || folder.join(KEY).exists() {
            return Err(Error::Other(
                "There are entries of Doma Keys here already.".into(),
            ));
        }
        let vault = Vault::with(folder, own, computer, Current::first()?)?;
        vault.keep_keys()?;
        Ok(vault)
    }

    /// The vault as it is on the disk. Finishes what a power cut has interrupted.
    pub fn open(folder: &Path, own: Arc<dyn Drawer>, computer: &str) -> Result<Vault> {
        finish_here(folder);
        let keys = own.read(OWN_KEYS).map_err(own_failed)?;
        let keys = keys.ok_or(Error::Damaged)?;
        let keys: OwnKeys = serde_json::from_slice(&keys).map_err(|_| Error::Damaged)?;
        let (current, earlier) = keys.open().ok_or(Error::Damaged)?;
        // How far the others were isn't worth a closed vault. It is written after each look, so it is what a bad disk damages first. The next set
        // counts like the first one then.
        let seen = own.read(SEEN).unwrap_or_default().unwrap_or_default();
        let mut vault = Vault {
            earlier,
            removing: keys.removing,
            seen: serde_json::from_slice(&seen).unwrap_or_default(),
            ..Vault::with(folder, own, computer, current)?
        };
        if vault.list_from(KEYS).is_none() {
            // The list of computers is damaged. It opens nothing here, and the one that both sides had last is as good. **An older one would be
            // worse:** whoever is missing in it would count as taken off. So the second copy is only for a computer that has no repository yet.
            let last = Some(vault.seen.keys.clone().into_bytes());
            let last = last.filter(|last| !last.is_empty());
            if let Some(last) = last.or_else(|| vault.list_from(&twice::second(KEYS))) {
                write(&folder.join(KEYS), &last)?;
            }
        }
        vault.read_entries()?;
        let updated = vault.read_newer()?;
        // Before an earlier key goes. If the disk is full, for example, the next time does the rest. Nobody is locked out by that.
        let _ = vault.take_updated(updated);
        if let Access::Allowed { computer: before } = vault.access()?
            && before != computer
        {
            // This computer has another name by now. If another one is called like that already, such as the one whose setup has come here, this
            // one goes on under the name that the list has for it, until the other one is off the list. **Otherwise it would take the other one for
            // itself:** the owner could take off only this one, and never the one that is gone.
            if vault.secrets.rename_computer(&before, computer).is_err() {
                vault.computer = before;
            }
        }
        // A full disk closes nothing. What is left to do comes before the next set ([`Vault::take_in`]).
        let _ = vault.go_on();
        Ok(vault)
    }

    /// A list of computers in this file. `None` if there is none, or a damaged one.
    fn list_from(&self, path: &str) -> Option<Vec<u8>> {
        let list = read(&self.folder.join(path)).ok()?;
        (!list.is_empty() && is_usable(&text(&list))).then_some(list)
    }

    /// Goes on with what a power cut or a full disk has interrupted.
    pub(crate) fn go_on(&mut self) -> Result<()> {
        if self.removing.is_some() {
            return self.finish_removing(None);
        }
        if self.is_allowed()? {
            self.repair_key()?;
        }
        match !self.earlier.is_empty() && (self.newer.is_empty() || self.has_old_seals()) {
            true => self.seal_all(),
            false => Ok(()),
        }
    }

    /// The key of the vault on this computer is lost, but its files are there. The 24 words open them again.
    pub fn again(
        folder: &Path,
        own: Arc<dyn Drawer>,
        computer: &str,
        recovery: &RecoveryKey,
        now: u64,
    ) -> Result<Vault> {
        finish_here(folder);
        let files = Vault::files_here(folder, recovery)?;
        // Before anything is changed.
        crate::set::Set::open(&files, recovery)?;
        doma_secrets::forget_damaged(&*own)?;
        // This key opens nothing here, and `come_in` puts the right one in its place. **On the disk it would be a new beginning:** if the power
        // failed now, the next start would open with it, without any entry, and never ask for the words again.
        let mut vault = Vault::with(folder, own, computer, Current::first()?)?;
        vault.come_in(Some(recovery), &files, false, now)?;
        let updated = vault.read_newer()?;
        vault.take_updated(updated)?;
        // This was no look at the repository.
        vault.seen = Seen::default();
        vault.remember()?;
        Ok(vault)
    }

    /// This computer gets another key of its own, which was made for it somewhere else. Only a computer that belongs to nobody yet.
    pub(crate) fn becomes_another(&mut self, computer: &str, trusts: &str) -> Result<()> {
        let own = self.own.read(COMPUTER).map_err(own_failed)?;
        if own.is_some_and(|own| *own == *computer.as_bytes()) {
            // It has already. The power has failed after that.
            return Ok(());
        }
        if self.access()? != Access::NotSetUp {
            return Err(Error::Other(
                "This computer belongs to your other ones already.".into(),
            ));
        }
        // Whom it trusts first, as always.
        for (name, content) in [(TRUSTS, trusts), (COMPUTER, computer)] {
            self.own
                .write(name, content.as_bytes())
                .map_err(own_failed)?;
        }
        self.secrets = Secrets::open_with(&self.folder, self.own.clone())?;
        Ok(())
    }

    /// The set as it is on this disk, for whoever has nothing but the words. Of a file that is damaged, it is the second copy.
    pub fn files_here(folder: &Path, recovery: &RecoveryKey) -> Result<Files> {
        let mut files = Files::new();
        // If neither is whole, the one that is there says why.
        let mut take = |path: String, whole: Option<Vec<u8>>| {
            let file = whole.or_else(|| read(&folder.join(&path)).ok());
            files.extend(file.map(|file| (path, file)));
        };
        let whole = |path: &str, opens: &dyn Fn(&[u8]) -> bool| {
            let whole = twice::look(folder, path, |file| opens(file).then_some(()));
            whole.ok().flatten().map(|whole| whole.file)
        };
        let written = |file: &[u8]| Written::parse(&recovery.open(file).ok()?)?.current();
        take(KEYS.into(), whole(KEYS, &|list| is_usable(&text(list))));
        let key = whole(KEY, &|file| written(file).is_some());
        let current = key.as_deref().and_then(written);
        take(KEY.into(), key);
        for path in entries_in(folder)? {
            let opens = |file: &[u8]| {
                let current = current.as_ref();
                current.is_some_and(|current| current.key.open(&path, file).is_ok())
            };
            let file = whole(&path, &opens);
            take(path, file);
        }
        Ok(files)
    }

    fn read_entries(&mut self) -> Result<()> {
        let mut others = Files::new();
        for path in entries_in(&self.folder)? {
            let mut keys = vec![&self.current.key];
            keys.extend(self.earlier.iter().map(|earlier| &earlier.key));
            let open = |sealed: &[u8]| opened(&keys, &path, sealed).ok();
            // One file that is damaged doesn't close the rest.
            if let Ok(Some(whole)) = twice::look(&self.folder, &path, open) {
                let Whole {
                    content,
                    file,
                    other,
                } = whole;
                others.extend(other.map(|other| (other, file.clone())));
                let (entry, sealed) = (content, file);
                self.entries.insert(path, Kept { entry, sealed });
                continue;
            }
            let sealed = read(&self.folder.join(&path)).unwrap_or_default();
            if is_newer(&sealed) {
                self.newer.insert(path, sealed);
            } else {
                self.unreadable.insert(path);
            }
        }
        for damaged in others.keys().filter(|path| is_entry(path)) {
            tracing::warn!("The disk has damaged {damaged}. Its second copy takes its place.");
        }
        // All of them after an update of a Doma that had only one of each. If the disk is full, the next start does it.
        let _ = write_all(&self.folder, others.iter());
        Ok(())
    }

    /// What a newer Doma on another computer has written. Gives back what this one can read by now, because it was updated.
    fn read_newer(&mut self) -> Result<Vec<(String, Entry)>> {
        let folder = self.folder.join(NEWER);
        let mut updated = Vec::new();
        for path in entries_in(&folder)? {
            let sealed = read(&folder.join(&path)).unwrap_or_default();
            let mut keys = vec![&self.current.key];
            keys.extend(self.earlier.iter().map(|earlier| &earlier.key));
            match opened(&keys, &path, &sealed) {
                Ok(entry) => updated.push((path, entry)),
                Err(_) if is_newer(&sealed) => {
                    self.newer.insert(path, sealed);
                }
                // The other computer still has it.
                Err(_) => {}
            }
        }
        Ok(updated)
    }

    /// Puts it together with what this computer has.
    fn take_updated(&mut self, updated: Vec<(String, Entry)>) -> Result<()> {
        for (path, theirs) in updated {
            let both = match self.get(&path) {
                Some(mine) => mine.merge(&theirs),
                None => theirs,
            };
            self.keep(path.clone(), both)?;
            let file = self.folder.join(NEWER).join(&path);
            std::fs::remove_file(&file).map_err(io(&file))?;
        }
        Ok(())
    }

    /// A file from a newer Doma, for the others and for the update of this one.
    pub(crate) fn put_newer(&mut self, path: String, file: Vec<u8>) -> Result<()> {
        write(&self.folder.join(NEWER).join(&path), &file)?;
        self.newer.insert(path, file);
        Ok(())
    }

    /// Whether an entry was sealed with an earlier key.
    fn has_old_seals(&self) -> bool {
        let mut entries = self.entries.values();
        entries.any(|kept| !self.current.key.is_for(&kept.sealed))
    }

    /// So many files on this disk don't open. They stay as they are, and the next set or copy that has them brings them back.
    pub fn unreadable(&self) -> usize {
        self.unreadable.len()
    }

    /// So many entries are from a newer Doma on another computer. This one hands them on as they are.
    pub fn newer(&self) -> usize {
        self.newer.len()
    }

    /// The names of the entries behind [`Vault::newer`] and [`Vault::unreadable`]. Nobody here knows what is in them, and there is one.
    pub fn locked(&self) -> impl Iterator<Item = &str> {
        let names = self.newer.keys().chain(&self.unreadable);
        names.map(String::as_str)
    }

    /// Whether the 24 words open what is here ([`Access::Allowed`]). Until they are typed, one forgotten password would lose everything.
    pub fn access(&self) -> Result<Access> {
        Ok(self.secrets.access()?)
    }

    pub(crate) fn is_allowed(&self) -> Result<bool> {
        Ok(matches!(self.access()?, Access::Allowed { .. }))
    }

    /// The name of this computer, as the others see it.
    pub fn computer(&self) -> &str {
        &self.computer
    }

    pub fn computers(&self) -> Result<Vec<String>> {
        Ok(self.secrets.computers()?)
    }

    pub fn asking(&self) -> Result<Vec<Asking>> {
        let came = |number: &str| self.seen.asks.get(number).copied().unwrap_or(u64::MAX);
        Ok(self.secrets.asking_since(came)?)
    }

    // ---- The key ----

    /// `None` if there is none, after the power has failed while the words were typed.
    pub(crate) fn written(&self) -> Result<Option<Written>> {
        if !self.folder.join(KEY).exists() {
            return Ok(None);
        }
        let file = read(&self.folder.join(KEY))?;
        let content = self.secrets.decrypt(KEY, &file)?;
        Ok(Written::parse(&content))
    }

    pub(crate) fn proofs(&self) -> Result<BTreeSet<String>> {
        Ok(self
            .written()?
            .map(|written| written.proofs)
            .unwrap_or_default())
    }

    /// Writes the key of the vault for every computer, signed by this one and by whoever has signed it before.
    pub(crate) fn write_key(
        &self,
        recovery: Option<&RecoveryKey>,
        proofs: BTreeSet<String>,
    ) -> Result<()> {
        let mut written = Written::new(&self.current, proofs);
        let statement = written.statement();
        written
            .proofs
            .insert(self.secrets.sign(SIGNED_AS, &statement));
        if let Some(recovery) = recovery {
            written.proofs.insert(recovery.sign(SIGNED_AS, &statement));
        }
        self.secrets
            .encrypt_password("vault", &json(&written)?, &For::All)?;
        Ok(())
    }

    /// The others get the key that counts here. The power has failed before that, or the disk has damaged the file.
    fn repair_key(&self) -> Result<()> {
        let is_current = |file: &[u8]| {
            let content = self.secrets.decrypt(KEY, file).ok()?;
            let written = Written::parse(&content)?.current()?;
            written.is(&self.current).then_some(())
        };
        match twice::look(&self.folder, KEY, is_current) {
            Ok(Some(whole)) => {
                whole.mend(&self.folder);
                Ok(())
            }
            _ => self.write_key(None, BTreeSet::new()),
        }
    }

    /// The second copies of the list and the key of the set follow the first ones. `doma-secrets` writes those, and it knows of no others.
    pub(crate) fn seconds_follow(&self) {
        if let Some(list) = self.list_from(KEYS)
            && !twice::are_same(&self.folder, KEYS)
        {
            let _ = write(&self.folder.join(twice::second(KEYS)), &list);
        }
        if self.is_allowed().unwrap_or_default() {
            let _ = self.repair_key();
        }
    }

    pub(crate) fn keep_keys(&self) -> Result<()> {
        let all = std::iter::once(&self.current).chain(&self.earlier);
        let all = OwnKeys::new(all, self.removing.as_ref());
        self.own.write(OWN_KEYS, &json(&all)?).map_err(own_failed)
    }

    /// From now on, this key counts. It is on the disk before anything is sealed with it, and the earlier one stays until nothing is any
    /// more. [`Vault::seal_all`] comes afterwards. **If the disk is full, the one from before goes on.** Nobody could open tomorrow what somebody
    /// saves today with a key that is only in memory.
    pub(crate) fn take_key(&mut self, new: Current) -> Result<()> {
        self.earlier
            .insert(0, std::mem::replace(&mut self.current, new));
        let kept = self.keep_keys();
        if kept.is_err() {
            self.current = self.earlier.remove(0);
        }
        kept
    }

    /// Seals everything with the key that counts, and only then lets go of the earlier ones. What a newer Doma has sealed with one of them can't
    /// be sealed anew before the update, so they stay for that.
    pub(crate) fn seal_all(&mut self) -> Result<()> {
        for (path, kept) in &mut self.entries {
            kept.sealed = sealed(&self.current.key, path, &kept.entry)?;
        }
        crate::disk::go_on(&self.folder, is_here)?;
        let both = twice::both(self.files());
        write_all(&self.folder, both.iter().map(|(path, file)| (path, *file)))?;
        // The files that are still in those places need the earlier key.
        crate::disk::go_on(&self.folder, is_here)?;
        if self.newer.is_empty() {
            self.earlier.clear();
        }
        self.keep_keys()?;
        self.seconds_follow();
        Ok(())
    }

    pub(crate) fn set_removing(&mut self, removing: Option<Removing>) {
        self.removing = removing;
    }

    pub(crate) fn removing(&self) -> Option<&Removing> {
        self.removing.as_ref()
    }

    pub(crate) fn remember(&self) -> Result<()> {
        self.own.write(SEEN, &json(&self.seen)?).map_err(own_failed)
    }

    /// Encrypts something for the 24 words, such as what opens the rest of this computer. `None` before they are typed.
    pub fn for_recovery(&self, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
        if !self.is_allowed()? {
            return Ok(None);
        }
        Ok(Some(self.secrets.encrypt_for_recovery(bytes)?))
    }

    /// The mark of the 24 words, as it is on their paper: `7C429B16D830`.
    pub fn recovery_id(&self) -> Result<Option<String>> {
        Ok(self.secrets.recovery_id()?)
    }

    // ---- The entries ----

    pub(crate) fn stamp(&self, now: u64) -> Stamp {
        Stamp {
            time: now,
            by: self.computer.clone(),
        }
    }

    /// Everything that the owner has, also what is deleted.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.all().filter(|(_, entry)| crate::is_there(entry))
    }

    /// With those that are only for the vault.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&str, &Entry)> {
        let entries = self.entries.iter();
        entries.map(|(name, kept)| (name.as_str(), &kept.entry))
    }

    pub(crate) fn files(&self) -> impl Iterator<Item = (&String, &Vec<u8>)> + Clone {
        self.entries.iter().map(|(name, kept)| (name, &kept.sealed))
    }

    pub(crate) fn file_of(&self, name: &str) -> Option<&Vec<u8>> {
        self.entries.get(name).map(|kept| &kept.sealed)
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
            new.push(self.kept(path_of(&name), entry)?);
        }
        let names = new.iter().map(|(path, _)| path.clone()).collect();
        self.put_kept(new)?;
        Ok(names)
    }

    /// An entry with its file, which isn't on the disk yet.
    pub(crate) fn kept(&self, path: String, entry: Entry) -> Result<(String, Kept)> {
        let sealed = sealed(&self.current.key, &path, &entry)?;
        // The owner's other computers would refuse the whole set because of it.
        if sealed.len() > LARGEST {
            return Err(Error::Other(
                "This is too large for Doma Keys. An entry can have about a megabyte.".into(),
            ));
        }
        if self.entries.len() + 10 > MOST_FILES && !self.entries.contains_key(&path) {
            return Err(Error::Other("Doma Keys is full.".into()));
        }
        Ok((path, Kept { entry, sealed }))
    }

    pub(crate) fn put_kept(&mut self, new: Vec<(String, Kept)>) -> Result<()> {
        crate::disk::go_on(&self.folder, is_here)?;
        match &new[..] {
            [(path, one)] => self.write_entry(path, &one.sealed)?,
            _ => {
                let both = twice::both(new.iter().map(|(path, kept)| (path, &kept.sealed)));
                write_all(&self.folder, both.iter().map(|(path, file)| (path, *file)))?;
            }
        }
        for (path, _) in &new {
            self.unreadable.remove(path);
            self.changed.insert(path.clone());
        }
        self.entries.extend(new);
        Ok(())
    }

    /// Which entries are other ones since the last call of this.
    pub fn take_changed(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.changed)
    }

    /// A name for an entry that isn't there yet.
    pub(crate) fn new_name() -> Result<String> {
        let name = hex::encode(random::<16>()?.as_slice());
        Ok(format!("{ENTRIES}{}/{}", &name[..1], &name[1..]))
    }

    /// Puts new and changed entries on the disk together. All of them, or none if it is full.
    pub fn put_all(&mut self, entries: BTreeMap<String, Entry>) -> Result<()> {
        let mut new = Vec::with_capacity(entries.len());
        for (path, entry) in entries {
            if !is_entry(&path) {
                return Err(Error::Other("This isn't the name of an entry.".into()));
            }
            self.can_change(&path)?;
            new.push(self.kept(path, entry)?);
        }
        self.put_kept(new)
    }

    /// What this Doma can't read, it can't change either without losing something.
    pub fn can_change(&self, name: &str) -> Result<()> {
        if self.newer.contains_key(name) {
            return Err(Error::Other(
                "A newer Doma has changed this entry on another computer. Update this one first."
                    .into(),
            ));
        }
        if self.unreadable.contains(name) {
            return Err(Error::Other(
                "This entry can't be read here. Your other computer or an encrypted copy brings it back.".into(),
            ));
        }
        Ok(())
    }

    /// Changes an entry. The closure gets the time that this change has.
    pub fn change(
        &mut self,
        name: &str,
        now: u64,
        change: impl FnOnce(&mut Entry, Stamp),
    ) -> Result<()> {
        self.can_change(name)?;
        let mut entry = self.get(name).ok_or(Error::Gone)?.clone();
        let at = entry.next(now, &self.computer);
        change(&mut entry, at);
        self.keep(name.into(), entry)
    }

    pub(crate) fn keep(&mut self, name: String, entry: Entry) -> Result<()> {
        if self.get(&name) == Some(&entry) {
            return Ok(());
        }
        let (name, kept) = self.kept(name, entry)?;
        crate::disk::go_on(&self.folder, is_here)?;
        self.write_entry(&name, &kept.sealed)?;
        self.unreadable.remove(&name);
        self.changed.insert(name.clone());
        self.entries.insert(name, kept);
        Ok(())
    }

    fn write_entry(&self, path: &str, sealed: &[u8]) -> Result<()> {
        let opens = |file: &[u8]| opened(&[&self.current.key], path, file).is_ok();
        twice::write(&self.folder, path, sealed, opens).map_err(io(&self.folder.join(path)))
    }
}

/// An entry of this disk, or the second copy of one.
fn is_here(path: &str) -> bool {
    is_entry(path.strip_prefix(twice::FOLDER).unwrap_or(path))
}

/// What a power cut has interrupted. Whatever is wrong with the disk, what is there still opens.
fn finish_here(folder: &Path) {
    let (second, newer) = (twice::second(ENTRIES), format!("{NEWER}{ENTRIES}"));
    let _ = finish(folder, &[ENTRIES, &second, &newer], is_here);
}

/// `entries/0/123…`
pub(crate) fn path_of(digits: &str) -> String {
    let (first, rest) = digits.split_at(1);
    format!("{ENTRIES}{first}/{rest}")
}

/// The names of all entries in this folder, also of those that only have their second copy left.
fn entries_in(folder: &Path) -> Result<BTreeSet<String>> {
    let mut found = names_in(folder)?;
    found.extend(names_in(&folder.join(twice::FOLDER))?);
    Ok(found)
}

fn names_in(folder: &Path) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let folders = std::fs::read_dir(folder.join(ENTRIES)).into_iter();
    for inner in folders.flatten().flatten() {
        for file in std::fs::read_dir(inner.path()).map_err(io(&inner.path()))? {
            let file = file.map_err(io(&inner.path()))?.path();
            let path = file.strip_prefix(folder).ok().and_then(Path::to_str);
            found.extend(path.filter(|path| is_entry(path)).map(Into::into));
        }
    }
    Ok(found)
}
