//! The passwords that apps have saved, on the disk and in memory: one file for each in `apps/`, sealed with the key that stays while the
//! screen is locked. What oo7 had comes in through [`crate::old`], which keeps its files in `old/`.
//!
//! It knows nothing about who asks. `apps.rs` decides that, and `core.rs` asks the owner.

use crate::old::Old;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_keys::{About, Details, Earlier, Field, Hint, Id, Kind, NewEntry, Row, Secret, field};
use doma_vault::{Entry, Stamp, VaultKey, twice};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// More than anybody has. Without a limit, one program could fill the disk with them, and every app would have to wait for that.
const MOST: usize = 4096;
/// Of all together, with their earlier values. **They lie in memory,** and the unit gives the service only so much. Whoever fills that would end
/// it, and all other keys with it, and the next start would end in the same way.
const MOST_BYTES: usize = 32 << 20;
/// Most of them are smaller than this, with their earlier values. These always get in, also if one program has taken all the room.
const SMALL: usize = 8 << 10;
/// What a field keeps of its earlier values. Some apps save a new token every few minutes, and for a login that would be right for 30 days.
const MOST_EARLIER: usize = 10;
/// Of one password, with everything around it. Real ones have less than a hundredth of it.
pub const LONGEST: usize = 1 << 20;

pub struct Saved {
    folder: PathBuf,
    key: VaultKey,
    computer: String,
    apps: BTreeMap<Id, Entry>,
    /// How large each of them is, and all together may get.
    sizes: BTreeMap<Id, usize>,
    most: usize,
    /// So many files don't open.
    unreadable: u32,
    /// One of them is from a newer Doma, before the owner went back in History.
    has_newer: bool,
    pub(crate) old: Old,
}

fn full() -> io::Error {
    io::Error::new(
        ErrorKind::QuotaExceeded,
        "Apps have saved too many passwords.",
    )
}

fn gone() -> io::Error {
    io::Error::new(ErrorKind::NotFound, "There is no such password any more.")
}

pub(crate) fn from_vault(error: doma_vault::Error) -> io::Error {
    io::Error::other(error.to_string())
}

pub(crate) fn now() -> u64 {
    u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0)
}

fn time(at: u64) -> Timestamp {
    let time = i64::try_from(at).ok();
    let time = time.and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or(Timestamp::MAX)
}

fn millis(at: Timestamp) -> u64 {
    u64::try_from(at.as_millisecond()).unwrap_or(0)
}

pub(crate) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => File::open(path.parent().unwrap_or(Path::new("/")))?.sync_all(),
    }
}

impl Saved {
    /// `folder` is `/var/lib/doma-keys`, and `key` the one for passwords of apps.
    pub fn open(folder: &Path, key: VaultKey, computer: &str) -> io::Result<Saved> {
        let place = folder.join("apps");
        fs::create_dir_all(&place)?;
        let old = Old::open(folder, &key)?;
        let mut saved = Saved {
            folder: folder.into(),
            key,
            computer: computer.into(),
            apps: BTreeMap::new(),
            sizes: BTreeMap::new(),
            most: MOST_BYTES,
            unreadable: 0,
            has_newer: false,
            old,
        };
        // Also those that only have their second copy left.
        let mut ids = BTreeSet::new();
        let others = fs::read_dir(folder.join(twice::second("apps")));
        for file in fs::read_dir(&place)?.chain(others.into_iter().flatten()) {
            // Leftovers of a power cut have another name.
            ids.extend(Id::parse(&file?.file_name().to_string_lossy()));
        }
        for id in ids {
            match saved.read(&id) {
                Ok((entry, size)) => {
                    saved.sizes.insert(id.clone(), size);
                    saved.apps.insert(id, entry);
                }
                Err(why) => {
                    tracing::warn!("The password {id} of an app doesn't open: {why}");
                    saved.unreadable += 1;
                    let file = fs::read(saved.path(&id));
                    saved.has_newer |= file.is_ok_and(|file| doma_vault::is_newer(&file));
                }
            }
        }
        saved.tidy();
        Ok(saved)
    }

    fn path(&self, id: &Id) -> PathBuf {
        self.folder.join(name(id))
    }

    fn read(&self, id: &Id) -> io::Result<(Entry, usize)> {
        let whole = twice::look(&self.folder, &name(id), |file| self.opened(id, file))?;
        let whole = whole.ok_or_else(gone)?;
        whole.mend(&self.folder);
        Ok(whole.content)
    }

    fn opened(&self, id: &Id, file: &[u8]) -> Option<(Entry, usize)> {
        let opened = self.key.open(&name(id), file).ok()?;
        Some((serde_json::from_slice(&opened).ok()?, opened.len()))
    }

    pub(crate) fn write(&mut self, id: Id, entry: Entry) -> io::Result<()> {
        let mut entry = short(entry, MOST_EARLIER);
        let mut text = Zeroizing::new(serde_json::to_vec(&entry)?);
        if text.len() > SMALL && !self.has_room(&id, text.len())? {
            entry = short(entry, 0);
            text = Zeroizing::new(serde_json::to_vec(&entry)?);
            let before = self.sizes.get(&id).copied().unwrap_or(0);
            if text.len() > before.max(SMALL) && !self.has_room(&id, text.len())? {
                return Err(full());
            }
        }
        let sealed = self.key.seal(&name(&id), &text).map_err(from_vault)?;
        twice::write(&self.folder, &name(&id), &sealed, |file| {
            self.opened(&id, file).is_some()
        })?;
        self.sizes.insert(id.clone(), text.len());
        self.apps.insert(id, entry);
        Ok(())
    }

    /// Whether this one can have such a size. What was deleted goes for it, the oldest first.
    fn has_room(&mut self, id: &Id, size: usize) -> io::Result<bool> {
        loop {
            let others = self.sizes.iter().filter(|(other, _)| *other != id);
            let others: usize = others.map(|(_, size)| size).sum();
            if others + size <= self.most {
                return Ok(true);
            }
            if !self.erase_a_deleted_one(id)? {
                return Ok(false);
            }
        }
    }

    fn erase_a_deleted_one(&mut self, but: &Id) -> io::Result<bool> {
        let others = self.apps.iter().filter(|(id, _)| *id != but);
        let deleted = others.filter_map(|(id, entry)| Some((entry.deleted()?.time, id)));
        let oldest = deleted.min().map(|(_, id)| id.clone());
        oldest.as_ref().map_or(Ok(()), |id| self.erase(id))?;
        Ok(oldest.is_some())
    }

    /// What was deleted 30 days ago goes.
    fn tidy(&mut self) {
        let old = now().saturating_sub(doma_vault::entry::KEPT_DELETED);
        let ended = |entry: &Entry| entry.deleted().is_some_and(|at| at.time < old);
        let ended = self.apps.iter().filter(|(_, entry)| ended(entry));
        let ended: Vec<Id> = ended.map(|(id, _)| id.clone()).collect();
        for id in ended {
            if let Err(why) = self.erase(&id) {
                tracing::warn!("A deleted password of an app stays: {why}");
            }
        }
    }

    // ---- What is there ----

    /// Whether something that somebody looks for can be here all the same: in a file of oo7 that waits for its password, or in one that only a
    /// newer Doma can read. An app that hears that there is nothing would make a new key, and the one before opens all that it has.
    pub fn can_have_more(&self) -> bool {
        self.has_newer || self.old.waits()
    }

    /// All of them, also deleted ones. `used` is for whoever writes that down.
    pub fn details(&self) -> Vec<Details> {
        let all = self.apps.iter();
        all.map(|(id, entry)| details(id, &Kind::App, entry))
            .collect()
    }

    pub fn one(&self, id: &Id) -> Option<Details> {
        Some(details(id, &Kind::App, self.apps.get(id)?))
    }

    pub fn value(&self, id: &Id, field: &str) -> Option<Secret> {
        self.apps.get(id)?.get(field).map(Secret::new)
    }

    /// The value that a field had since then.
    pub fn earlier(&self, id: &Id, field: &str, since: Timestamp) -> Option<Secret> {
        let entry = self.apps.get(id)?;
        let mut all = entry.earlier(field).iter();
        let value = all.find(|value| time(value.at.time) == since)?;
        value.text.as_deref().map(Secret::new)
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&Id, &Entry)> {
        self.apps.iter()
    }

    // ---- Changing it. `Ok` means that it is on the disk. ----

    pub fn add(&mut self, new: NewEntry) -> io::Result<Id> {
        if new.kind != Kind::App {
            return Err(io::Error::other("That isn't a password of an app."));
        }
        let now = now();
        let made = new.made.map_or(now, millis);
        let changed = new.changed.map_or(made.max(now), millis);
        let mut entry = Entry::new(new.kind.as_str(), self.at(made));
        for (field, value, until) in &new.earlier {
            entry.put(field, Some(value.reveal()), self.at(millis(*until)));
        }
        for (field, value) in &new.fields {
            // When it came from oo7, and not when it was made there.
            let at = if field == field::FROM { now } else { changed };
            entry.put(field, Some(value.reveal()), self.at(at));
        }
        self.add_entry(entry)
    }

    pub(crate) fn add_entry(&mut self, entry: Entry) -> io::Result<Id> {
        let id = Id::parse(&hex::encode(crate::slots::random::<16>())).ok_or_else(gone)?;
        // An app that makes a new one every minute has thousands of deleted ones.
        if self.apps.len() >= MOST && !self.erase_a_deleted_one(&id)? {
            return Err(full());
        }
        self.write(id.clone(), entry)?;
        Ok(id)
    }

    pub(crate) fn at(&self, time: u64) -> Stamp {
        let by = self.computer.clone();
        Stamp { time, by }
    }

    fn with(&mut self, id: &Id, what: impl FnOnce(&mut Entry, Stamp)) -> io::Result<()> {
        let mut entry = self.apps.get(id).cloned().ok_or_else(gone)?;
        let at = entry.next(now(), &self.computer);
        what(&mut entry, at);
        self.write(id.clone(), entry)
    }

    pub fn change(&mut self, id: &Id, fields: &[(String, Option<Secret>)]) -> io::Result<()> {
        self.with(id, |entry, at| {
            for (name, value) in fields {
                entry.set(name, value.as_ref().map(Secret::reveal), at.clone());
            }
        })
    }

    /// It can come back for 30 days.
    pub fn delete(&mut self, id: &Id) -> io::Result<()> {
        self.with(id, |entry, at| entry.delete(at))?;
        self.old.forget_hint(id)
    }

    pub fn bring_back(&mut self, id: &Id) -> io::Result<()> {
        self.with(id, |entry, at| entry.bring_back(at))
    }

    pub fn erase(&mut self, id: &Id) -> io::Result<()> {
        twice::remove(&self.folder, &name(id))?;
        self.apps.remove(id);
        self.sizes.remove(id);
        Ok(())
    }

    pub fn forget_earlier(&mut self, id: &Id) -> io::Result<()> {
        self.with(id, |entry, _| entry.forget_earlier())?;
        self.old.forget_hint(id)
    }

    // ---- For **To look at** ----

    pub fn hints(&self) -> Vec<Hint> {
        let mut hints = self.old.hints();
        if self.unreadable > self.old.ignored_unreadable() {
            let about = About::Unreadable(self.unreadable);
            hints.push(Hint { id: None, about });
        }
        hints
    }

    /// Whether it was one of these.
    pub fn ignore(&mut self, hint: &Hint) -> io::Result<bool> {
        match hint.about {
            About::Unreadable(count) if count == self.unreadable => {
                self.old.ignore_unreadable(count)?;
                Ok(true)
            }
            _ => self.old.ignore(hint),
        }
    }
}

/// Its file, and the name that is signed along.
fn name(id: &Id) -> String {
    format!("apps/{id}")
}

/// An app that saves often would have thousands of earlier values. `most` is how many of them stay.
fn short(entry: Entry, most: usize) -> Entry {
    let names: Vec<String> = entry.names().map(Into::into).collect();
    if names.iter().all(|name| entry.earlier(name).len() <= most) {
        return entry;
    }
    let mut short = Entry::new(&entry.kind, entry.made.clone());
    for name in &names {
        let now = entry.since(name).zip(entry.get(name));
        let now = now.map(|(at, text)| (at.clone(), Some(text)));
        let earlier = entry.earlier(name).iter().take(most);
        let earlier = earlier.map(|value| (value.at.clone(), value.text.as_deref()));
        for (at, text) in now.into_iter().chain(earlier) {
            short.put(name, text, at);
        }
    }
    if let Some(at) = entry.deleted() {
        short.delete(at.clone());
    }
    short
}

/// Everything about an entry but its secrets.
pub fn details(id: &Id, kind: &Kind, entry: &Entry) -> Details {
    let names: Vec<&str> = entry.names().collect();
    let is_secret = |name: &str| doma_keys::is_secret(kind, name);
    let field = |name: &&str| {
        let since = entry.since(name)?;
        let earlier = entry.earlier(name).iter().map(|value| Earlier {
            since: time(value.at.time),
            on: value.at.by.clone(),
            is_gone: value.text.is_none(),
        });
        Some(Field {
            name: (*name).into(),
            value: entry.get(name).filter(|_| !is_secret(name)).map(Into::into),
            since: time(since.time),
            on: since.by.clone(),
            is_gone: false,
            earlier: earlier.collect(),
        })
    };
    let made = time(entry.made.time);
    let changed = names.iter().filter_map(|name| entry.since(name)).max();
    Details {
        row: Row {
            changed: changed.map_or(made, |at| time(at.time)),
            deleted: entry.deleted().map(|at| time(at.time)),
            ..Row::of(id.clone(), kind, &names, |name| entry.get(name), made)
        },
        fields: names.iter().filter_map(field).collect(),
    }
}

/// An app may save any bytes, and a field has text.
pub fn to_text(bytes: &[u8]) -> Secret {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    BASE64_STANDARD.encode_string(bytes, &mut text);
    Secret::new(text)
}

pub fn to_bytes(text: &Secret) -> Option<Zeroizing<Vec<u8>>> {
    let text = text.reveal();
    // As large as it can get, so that it never moves and leaves a copy behind.
    let mut bytes = Zeroizing::new(vec![0; text.len().div_ceil(4) * 3]);
    let length = BASE64_STANDARD.decode_slice(text, &mut bytes).ok()?;
    bytes.truncate(length);
    Some(bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn key() -> VaultKey {
        VaultKey::from_bytes(zeroize::Zeroizing::new([7; 32]))
    }

    fn mail(password: &str) -> NewEntry {
        NewEntry::new(Kind::App, "Mail for sam@example.org")
            .with(field::APP, "doma-mail")
            .with(field::ATTRIBUTES, "{\"application\":\"doma-mail\"}")
            .with_secret(field::SAVED, to_text(password.as_bytes()))
    }

    #[test]
    fn what_an_app_saves_is_there_after_a_restart_and_the_disk_has_none_of_it_in_plain() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Saved::open(folder.path(), key(), "pc").unwrap();
        let mut saved = open();
        let id = saved.add(mail("sesame")).unwrap();
        let on_disk = fs::read(folder.path().join(format!("apps/{id}"))).unwrap();
        for word in ["sesame", "c2VzYW1l", "Mail", "sam@"] {
            let word = word.as_bytes();
            assert!(!on_disk.windows(word.len()).any(|part| part == word));
        }
        let saved = open();
        let value = saved.value(&id, field::SAVED).unwrap();
        assert_eq!(**to_bytes(&value).unwrap(), *b"sesame");
        let details = saved.one(&id).unwrap();
        assert_eq!(details.row.about, "doma-mail");
        assert_eq!(saved.details(), std::slice::from_ref(&details));
        let shown = format!("{details:?}{:?}", saved.hints());
        assert!(!shown.contains("c2VzYW1l") && !shown.contains("sesame"));

        // Another key opens nothing, and says so.
        let other = VaultKey::from_bytes(zeroize::Zeroizing::new([8; 32]));
        let other = Saved::open(folder.path(), other, "pc");
        let other = other.unwrap();
        assert!(other.details().is_empty());
        let unreadable = Hint {
            id: None,
            about: About::Unreadable(1),
        };
        assert_eq!(other.hints(), [unreadable]);
    }

    #[test]
    fn one_file_that_doesnt_open_is_left_out_and_said() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Saved::open(folder.path(), key(), "pc").unwrap();
        let mut saved = open();
        let first = saved.add(mail("one")).unwrap();
        let second = saved.add(mail("two")).unwrap();
        let place = |name: &str| folder.path().join("apps").join(name);
        // Under another name it is another entry.
        fs::copy(place(first.as_str()), place(second.as_str())).unwrap();
        fs::remove_dir_all(folder.path().join("second")).unwrap();
        fs::write(place(&format!("{first}.new")), "half").unwrap();
        let mut saved = open();
        assert_eq!(saved.details().len(), 1);
        let hint = saved.hints().remove(0);
        assert_eq!(hint.about, About::Unreadable(1));
        assert!(saved.ignore(&hint).unwrap());
        assert!(open().hints().is_empty());
        assert!(place(second.as_str()).exists(), "it stays as it is");
    }

    #[test]
    fn what_a_newer_doma_has_saved_isnt_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Saved::open(folder.path(), key(), "pc").unwrap();
        let id = open().add(mail("sesame")).unwrap();
        let file = folder.path().join(format!("apps/{id}"));
        fs::write(&file, "damaged").unwrap();
        assert!(!open().can_have_more());
        fs::write(&file, "DOMA KEYS 2\nof next year").unwrap();
        let saved = open();
        assert!(saved.can_have_more() && saved.details().is_empty());
        let about = About::Unreadable(1);
        assert_eq!(saved.hints(), [Hint { id: None, about }]);
        assert_eq!(fs::read(&file).unwrap(), b"DOMA KEYS 2\nof next year");
    }

    #[test]
    fn an_app_that_saves_every_minute_keeps_ten_earlier_ones() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = Saved::open(folder.path(), key(), "pc").unwrap();
        let id = saved.add(mail("0")).unwrap();
        for number in 1..40 {
            let value = Some(to_text(number.to_string().as_bytes()));
            saved.change(&id, &[(field::SAVED.into(), value)]).unwrap();
        }
        let details = saved.one(&id).unwrap();
        let field = details.fields.iter().find(|one| one.name == field::SAVED);
        let earlier = &field.unwrap().earlier;
        assert_eq!(earlier.len(), MOST_EARLIER);
        let before = saved.earlier(&id, field::SAVED, earlier[0].since).unwrap();
        assert_eq!(**to_bytes(&before).unwrap(), *b"38");
        saved.forget_earlier(&id).unwrap();
        let details = saved.one(&id).unwrap();
        assert!(details.fields.iter().all(|field| field.earlier.is_empty()));
    }

    #[test]
    fn a_deleted_one_can_come_back() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = Saved::open(folder.path(), key(), "pc").unwrap();
        let id = saved.add(mail("sesame")).unwrap();
        saved.delete(&id).unwrap();
        assert!(saved.one(&id).unwrap().row.deleted.is_some());
        saved.bring_back(&id).unwrap();
        assert!(saved.one(&id).unwrap().row.deleted.is_none());
        saved.erase(&id).unwrap();
        assert!(saved.one(&id).is_none() && saved.delete(&id).is_err());
        assert_eq!(fs::read_dir(folder.path().join("apps")).unwrap().count(), 0);
        let login = NewEntry::login("x", "x", "x", Secret::new("x"));
        assert!(saved.add(login).is_err());
    }

    /// All of them lie in memory. Whoever fills that ends the service, and it would end again each time that it starts.
    #[test]
    fn no_program_can_save_more_than_fits_and_everybody_else_still_changes_theirs() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = Saved::open(folder.path(), key(), "pc").unwrap();
        saved.most = 1 << 20;
        let mail = saved.add(mail("one")).unwrap();
        let gone = saved.add(self::mail("gone")).unwrap();
        saved.delete(&gone).unwrap();
        let large = || {
            NewEntry::new(Kind::App, "large")
                .with(field::APP, "evil")
                .with_secret(field::SAVED, to_text(&[7; 1 << 16]))
        };
        let mut added = Vec::new();
        let refused = loop {
            match saved.add(large()) {
                Ok(id) => added.push(id),
                Err(why) => break why,
            }
            assert!(added.len() < 100, "there is no end to it");
        };
        assert_eq!(refused.kind(), ErrorKind::QuotaExceeded);
        assert!(saved.one(&gone).is_none(), "what was deleted goes first");
        // A new value for the same thing, again and again.
        for _ in 0..20 {
            let value = to_text(&[8; 1 << 16]);
            let changed = saved.change(&added[0], &[(field::SAVED.into(), Some(value))]);
            changed.unwrap();
        }
        let new = |text: &str| [(field::SAVED.to_owned(), Some(to_text(text.as_bytes())))];
        saved.change(&mail, &new("two")).unwrap();
        let saved = Saved::open(folder.path(), key(), "pc").unwrap();
        let value = saved.value(&mail, field::SAVED).unwrap();
        assert_eq!(**to_bytes(&value).unwrap(), *b"two");
        let on_disk = fs::read_dir(folder.path().join("apps")).unwrap();
        let on_disk: u64 = on_disk
            .map(|file| file.unwrap().metadata().unwrap().len())
            .sum();
        assert!(on_disk < (1 << 20) + (1 << 17), "{on_disk}");
    }
}
