//! What oo7 had before Doma Keys: its files in `~/.local/share/keyrings/v1`, encrypted with the password of the sign-in. The desk hands them
//! over each time it comes, and oo7's own library reads them.
//!
//! **Nothing in here may lose a password.** So:
//!
//! - A file is sealed in `old/` before anybody tries to open it. One that opens with another password waits there, and apps hear that something
//!   is locked instead of that there is nothing ([`Old::waits`]).
//! - **oo7 never replaces what is here,** with one exception: an app has changed in an older Doma exactly what it had there when it was taken
//!   over, and nobody has changed it here. That is how a visit in an older Doma goes on here.
//! - Everything else that differs becomes an earlier value with a line in **To look at**. An older Doma without the old file has made a new
//!   key for Chromium, for example, and with that one, all that Chromium has saved here would be gone.
//! - After 30 days the files leave the home folder, because every program could copy them and try passwords elsewhere. They stay here.

use crate::disk::write;
use crate::saved::{Saved, from_vault, now, remove, to_text};
use doma_keys::{About, Files, Hint, Id, Kind, NewEntry, OldFile, Refusal, Secret, apps, field};
use doma_vault::VaultKey;
use jiff::Timestamp;
use oo7::file::UnlockedKeyring;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use zeroize::Zeroizing;

/// How each file of oo7 begins: this, the version, and the length of the random number that follows.
const BEGIN: &[u8; 22] = b"GnomeKeyring\n\r\0\n\x01\0\x20\0\0\0";
const NUMBER: usize = 32;
/// After that number, the file says how often the password is worked over. oo7 takes 100,000 times. **Every program can write a file that says
/// more,** and with the largest number, all of Doma Keys would wait for half an hour, after each sign-in.
const MOST_ROUNDS: u32 = 200_000;
/// So long the files stay in the home folder, too, for an older Doma.
const STAY: jiff::SignedDuration = apps::FITS;
/// So many wait at most for their password. Others stay where they are.
const MOST_WAITING: usize = 8;
/// The name of the list, beside the files.
const LIST: &str = "old/list";

/// All that is known about the files. **Only add fields.**
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct List {
    /// By their checksum. There is one for each name, and a second one only while it waits.
    files: BTreeMap<String, Known>,
    /// Each new file of oo7 has a random number in front. One that began anew has another.
    begun: BTreeSet<String>,
    /// What oo7 had last: checksums of the attributes and of the password.
    had: BTreeMap<String, String>,
    /// These have another key among their earlier values.
    another: BTreeSet<String>,
    ignored_unreadable: u32,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Known {
    /// `login.keyring`
    name: String,
    /// Since when it lies here, or since it went back into the home folder.
    since: Timestamp,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    /// Everything in it is here.
    Taken,
    /// No password has opened it yet.
    Waits,
    /// The owner has said that it doesn't matter.
    Ignored,
    /// It isn't a file of oo7, or nothing is in it. It isn't kept here, and stays where it is.
    Nothing,
}

pub(crate) struct Old {
    folder: PathBuf,
    key: VaultKey,
    list: List,
    /// The last files that came aren't safe in here, because of a full disk, for example.
    are_missing: bool,
}

/// One entry of oo7.
struct Item {
    label: String,
    attributes: BTreeMap<String, String>,
    kind: String,
    secret: Zeroizing<Vec<u8>>,
    made: Timestamp,
    changed: Timestamp,
}

enum Opened {
    Items(Vec<Item>),
    OtherPassword,
    Broken(String),
}

impl Old {
    pub fn open(folder: &std::path::Path, key: &VaultKey) -> io::Result<Old> {
        fs::create_dir_all(folder.join("old"))?;
        let mut old = Old {
            folder: folder.into(),
            key: key.clone(),
            list: List::default(),
            are_missing: false,
        };
        match fs::read(folder.join(LIST)) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            // Without the list, everything that comes is compared once more, and nothing is lost by that.
            Err(why) => tracing::warn!("The list of what oo7 had can't be read: {why}"),
            Ok(file) => match old.key.open(LIST, &file) {
                Ok(text) => old.list = serde_json::from_slice(&text).unwrap_or_default(),
                Err(why) => tracing::warn!("The list of what oo7 had doesn't open: {why:?}"),
            },
        }
        Ok(old)
    }

    fn keep_list(&self) -> io::Result<()> {
        let text = serde_json::to_vec(&self.list)?;
        let sealed = self.key.seal(LIST, &text).map_err(from_vault)?;
        write(&self.folder.join(LIST), &sealed)
    }

    fn seal(&self, sum: &str, bytes: &[u8]) -> io::Result<()> {
        let name = place(sum);
        let sealed = self.key.seal(&name, bytes).map_err(from_vault)?;
        write(&self.folder.join(name), &sealed)
    }

    fn unseal(&self, sum: &str) -> io::Result<Zeroizing<Vec<u8>>> {
        let name = place(sum);
        let sealed = fs::read(self.folder.join(&name))?;
        let opened = self.key.open(&name, &sealed);
        opened.map_err(|why| io::Error::other(format!("{name}: {why:?}")))
    }

    fn seal_new(&mut self, files: Vec<OldFile>) -> io::Result<()> {
        let mut is_new = false;
        let files = files.into_iter();
        let files = files.map(|file| (apps::checksum(&file.bytes), file));
        let files: Vec<(String, OldFile)> = files.collect();
        // Remembered only so that nobody looks at it each time.
        let is_there = |sum: &String| files.iter().any(|(other, _)| other == sum);
        self.list
            .files
            .retain(|sum, file| file.state != State::Nothing || is_there(sum));
        for (sum, file) in files {
            if self.list.files.contains_key(&sum) || file.bytes.is_empty() {
                continue;
            }
            let state = match is_from_oo7(&file.bytes) {
                true => State::Waits,
                false => State::Nothing,
            };
            if state == State::Waits {
                if self.waiting().len() >= MOST_WAITING {
                    tracing::warn!("Too many files of oo7 wait for their password.");
                    continue;
                }
                self.seal(&sum, &file.bytes)?;
            }
            let known = Known {
                name: file.name,
                since: Timestamp::now(),
                state,
            };
            self.list.files.insert(sum, known);
            is_new = true;
        }
        match is_new {
            true => self.keep_list(),
            false => Ok(()),
        }
    }

    fn waiting(&self) -> Vec<String> {
        let files = self.list.files.iter();
        let waiting = files.filter(|(_, file)| file.state == State::Waits);
        waiting.map(|(sum, _)| sum.clone()).collect()
    }

    /// Whether something that somebody looks for can still be in there.
    pub fn waits(&self) -> bool {
        self.are_missing || !self.waiting().is_empty()
    }

    // ---- For **To look at** ----

    pub fn hints(&self) -> Vec<Hint> {
        let another = self.list.another.iter().filter_map(|id| Id::parse(id));
        let another = another.map(|id| Hint {
            id: Some(id),
            about: About::AnotherKey,
        });
        let waits = (!self.waiting().is_empty()).then_some(Hint {
            id: None,
            about: About::OldPasswords,
        });
        waits.into_iter().chain(another).collect()
    }

    pub fn ignore(&mut self, hint: &Hint) -> io::Result<bool> {
        match (&hint.id, &hint.about) {
            (Some(id), About::AnotherKey) => {
                self.forget_hint(id)?;
                Ok(true)
            }
            (None, About::OldPasswords) => {
                for sum in self.waiting() {
                    self.set(&sum, State::Ignored);
                }
                self.keep_list()?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub fn forget_hint(&mut self, id: &Id) -> io::Result<()> {
        match self.list.another.remove(id.as_str()) {
            true => self.keep_list(),
            false => Ok(()),
        }
    }

    pub fn ignored_unreadable(&self) -> u32 {
        self.list.ignored_unreadable
    }

    pub fn ignore_unreadable(&mut self, count: u32) -> io::Result<()> {
        self.list.ignored_unreadable = count;
        self.keep_list()
    }

    /// There is nothing in it that somebody could miss.
    fn put_away(&mut self, sum: &str) -> io::Result<()> {
        self.set(sum, State::Nothing);
        self.keep_list()?;
        remove(&self.folder.join(place(sum)))
    }

    fn set(&mut self, sum: &str, state: State) {
        if let Some(file) = self.list.files.get_mut(sum) {
            file.state = state;
        }
    }
}

fn place(sum: &str) -> String {
    format!("old/{}", &sum[..32])
}

impl Saved {
    /// Seals the files of oo7 that are new, and takes over those that this password opens, also of earlier times. `password` is the one of the
    /// last sign-in, if it is still at hand.
    pub fn take_old(&mut self, files: Vec<OldFile>, password: Option<&Secret>) -> io::Result<()> {
        if !files.is_empty() {
            self.old.are_missing = true;
            self.old.seal_new(files)?;
            self.old.are_missing = false;
        }
        match password {
            Some(password) => self.open_old(password).map(drop),
            None => Ok(()),
        }
    }

    /// The owner has typed the password that those files had.
    pub fn old_password(&mut self, password: &Secret) -> Result<(), Refusal> {
        if self.old.waiting().is_empty() {
            return Ok(());
        }
        let opened = self.open_old(password);
        let opened = opened.map_err(|error| Refusal::Other(format!("The disk said: {error}.")))?;
        match opened > 0 {
            true => Ok(()),
            false => Err(Refusal::Other(
                "This password doesn't open them either.".into(),
            )),
        }
    }

    /// Returns how many files this has opened.
    fn open_old(&mut self, password: &Secret) -> io::Result<usize> {
        let mut opened = 0;
        for sum in self.old.waiting() {
            let file = match self.old.unseal(&sum) {
                Ok(file) => file,
                Err(why) => {
                    // The desk brings it again if it still lies in the home folder.
                    tracing::warn!("A file of oo7 is gone: {why}");
                    self.old.list.files.remove(&sum);
                    self.old.keep_list()?;
                    continue;
                }
            };
            match open(&file, password) {
                // With nothing in it, every password is right.
                Opened::Items(items) if items.is_empty() => self.old.put_away(&sum)?,
                Opened::Items(items) => {
                    let begun = begun(&file);
                    let count = items.len();
                    for item in items {
                        self.take(item, &begun)?;
                    }
                    self.old.list.begun.insert(begun);
                    self.old.set(&sum, State::Taken);
                    // Last, so that a power cut before this does all of it again, and finds that nothing is new.
                    let before = self.old.replaced(&sum);
                    self.old.keep_list()?;
                    for sum in before {
                        remove(&self.folder().join(place(&sum)))?;
                    }
                    tracing::info!("Took over a file of oo7 with {count} passwords");
                    opened += 1;
                }
                Opened::OtherPassword => {
                    tracing::info!("A file of oo7 opens with another password");
                }
                Opened::Broken(why) => {
                    // oo7 couldn't read it either.
                    tracing::warn!("A file of oo7 can't be read: {why}");
                    self.old.put_away(&sum)?;
                }
            }
        }
        Ok(opened)
    }

    fn take(&mut self, item: Item, begun: &str) -> io::Result<()> {
        let attributes = serde_json::to_string(&item.attributes)?;
        let which = apps::checksum(serde_json::to_string(&plain(&item.attributes))?.as_bytes());
        let value = to_text(&item.secret);
        let sum = apps::checksum(value.reveal().as_bytes());
        let had = self.old.list.had.get(&which).cloned();
        let had_the_same = had.as_ref() == Some(&sum);
        let same = |entry: &doma_vault::Entry| {
            let own = entry.get(field::ATTRIBUTES);
            let own = own.and_then(|own| serde_json::from_str::<BTreeMap<_, _>>(own).ok());
            own.is_some_and(|own| plain(&own) == plain(&item.attributes))
        };
        let is_old = |entry: &doma_vault::Entry| entry.get(field::FROM) == Some(apps::FROM_OO7);
        let mut there: Vec<_> = self.entries().filter(|(_, entry)| same(entry)).collect();
        // What came from there goes first, because every program can save something with the attributes of another.
        there.sort_by_key(|(_, entry)| (!is_old(entry), entry.made.time));
        let was_deleted = there.iter().any(|(_, entry)| entry.deleted().is_some());
        let here = there.iter().find(|(_, entry)| entry.deleted().is_none());
        let here = here.map(|(id, entry)| ((*id).clone(), (*entry).clone()));
        match here {
            None if was_deleted && had_the_same => {}
            None => {
                let mut new = NewEntry::new(Kind::App, &item.label)
                    .with(field::FROM, apps::FROM_OO7)
                    .with(field::ATTRIBUTES, &attributes)
                    .with(field::CONTENT_TYPE, &item.kind)
                    .with_secret(field::SAVED, value);
                (new.made, new.changed) = (Some(item.made), Some(item.changed));
                self.add(new)?;
            }
            Some((id, mut entry)) => {
                let own = entry.get(field::SAVED).unwrap_or_default();
                let is_unchanged_here = had == Some(apps::checksum(own.as_bytes()));
                // Somebody can put an old copy of the home folder back. oo7 only writes seconds down.
                let since = entry.since(field::SAVED).map_or(0, |at| at.time / 1000);
                let is_later = u64::try_from(item.changed.as_second()).unwrap_or(0) >= since;
                let goes_on = self.old.list.begun.contains(begun) && is_unchanged_here && is_later;
                let is_known = own == value.reveal()
                    || had_the_same
                    || !goes_on
                        && entry
                            .earlier(field::SAVED)
                            .iter()
                            .any(|earlier| earlier.text.as_deref() == Some(value.reveal()));
                if is_known {
                    // Nothing new.
                } else if goes_on {
                    let at = entry.next(now(), &self.at(0).by);
                    entry.set(field::SAVED, Some(value.reveal()), at);
                    self.write(id, entry)?;
                } else {
                    let since = entry.since(field::SAVED).map_or(0, |at| at.time);
                    let changed = u64::try_from(item.changed.as_millisecond()).unwrap_or(0);
                    let mut time = changed.min(since.saturating_sub(1));
                    // The window names an earlier value by its time, and oo7 only knows seconds.
                    let there = |time| {
                        let mut earlier = entry.earlier(field::SAVED).iter();
                        earlier.any(|value| value.at.time == time)
                    };
                    while there(time) && time > 0 {
                        time -= 1;
                    }
                    let at = self.at(time);
                    entry.put(field::SAVED, Some(value.reveal()), at);
                    self.write(id.clone(), entry)?;
                    self.old.list.another.insert(id.to_string());
                }
            }
        }
        self.old.list.had.insert(which, sum);
        Ok(())
    }

    // ---- Out of the home folder, and back ----

    /// The checksums of the files that have been here for 30 days. **Only if the 24 words are typed,** which `core.rs` knows.
    pub fn old_may_go(&self) -> Vec<String> {
        let now = Timestamp::now();
        let files = self.old.list.files.iter();
        let ended = files.filter(|(_, file)| {
            file.state == State::Taken && now.duration_since(file.since) >= STAY
        });
        ended.map(|(sum, _)| sum.clone()).collect()
    }

    /// The files as they were, for the way back to an older Doma. From now on, they may lie in the home folder for 30 days again.
    pub fn old_files(&mut self) -> io::Result<Files> {
        let mut files = Files::default();
        let known = self.old.list.files.clone().into_iter();
        let mut known: Vec<(String, Known)> = known.collect();
        known.retain(|(_, file)| file.state != State::Nothing);
        // There can be several of one name, and the last one counts. One that waits is newer than the one that was taken. What doesn't matter to
        // the owner never takes the place of a good one.
        known.sort_by_key(|(_, file)| {
            let counts = match file.state {
                State::Nothing | State::Ignored => 0,
                State::Taken => 1,
                State::Waits => 2,
            };
            (counts, file.since)
        });
        let last: BTreeMap<String, String> = known
            .into_iter()
            .map(|(sum, file)| (file.name, sum))
            .collect();
        for (name, sum) in last {
            let bytes = self.old.unseal(&sum)?.to_vec();
            files.0.insert(name, doma_keys::Bytes(bytes));
            if let Some(file) = self.old.list.files.get_mut(&sum) {
                file.since = Timestamp::now();
            }
        }
        self.old.keep_list()?;
        Ok(files)
    }

    fn folder(&self) -> PathBuf {
        self.old.folder.clone()
    }
}

impl Old {
    /// Takes the one that `sum` has replaced off the list. Everything in it is here.
    fn replaced(&mut self, sum: &str) -> Vec<String> {
        let Some(name) = self.list.files.get(sum).map(|file| file.name.clone()) else {
            return Vec::new();
        };
        let files = self.list.files.iter();
        let before = files.filter(|(other, file)| {
            *other != sum && file.name == name && file.state == State::Taken
        });
        let before: Vec<String> = before.map(|(other, _)| other.clone()).collect();
        for sum in &before {
            self.list.files.remove(sum);
        }
        before
    }
}

/// The random number at the start of a file of oo7. It stays as long as the file is written again, also with another password.
fn begun(file: &[u8]) -> String {
    file.get(BEGIN.len()..BEGIN.len() + NUMBER)
        .map(hex::encode)
        .unwrap_or_default()
}

/// Whether it begins like one, and opens within a moment.
fn is_from_oo7(file: &[u8]) -> bool {
    let rounds = file
        .get(BEGIN.len() + NUMBER..)
        .and_then(<[u8]>::first_chunk);
    let rounds = rounds.map(|bytes| u32::from_le_bytes(*bytes));
    file.starts_with(BEGIN) && rounds.is_some_and(|rounds| rounds <= MOST_ROUNDS)
}

/// Some add what kind of text it is when they save something, and not when they look for it.
pub(crate) fn plain(attributes: &BTreeMap<String, String>) -> BTreeMap<&str, &str> {
    let all = attributes.iter().map(|(a, b)| (a.as_str(), b.as_str()));
    all.filter(|(name, _)| *name != oo7::CONTENT_TYPE_ATTRIBUTE)
        .collect()
}

/// The library only waits for the disk, but it does that in a way that needs a runtime. This may be called from within another one.
fn open(file: &[u8], password: &Secret) -> Opened {
    let opened = std::thread::scope(|scope| {
        let open = scope.spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(read(file, password))
        });
        open.join()
            .unwrap_or_else(|_| Err(io::Error::other("oo7's library gave up")))
    });
    opened.unwrap_or_else(|error| Opened::Broken(error.to_string()))
}

async fn read(file: &[u8], password: &Secret) -> io::Result<Opened> {
    // The library only reads files. This one is in memory, and nobody else can get at it.
    let flags = rustix::fs::MemfdFlags::CLOEXEC;
    let mut copy = File::from(rustix::fs::memfd_create("oo7", flags)?);
    copy.write_all(file)?;
    let path = format!("/proc/self/fd/{}", copy.as_raw_fd());
    let password = oo7::Secret::blob(password.reveal().as_bytes());
    let ring = match UnlockedKeyring::load(&path, Some(password)).await {
        Ok(ring) => ring,
        Err(oo7::file::Error::IncorrectSecret) => return Ok(Opened::OtherPassword),
        Err(error) => return Ok(Opened::Broken(error.to_string())),
    };
    let all = match ring.all_items().await {
        Ok(all) => all,
        Err(error) => return Ok(Opened::Broken(error.to_string())),
    };
    let mut items = Vec::new();
    for item in all {
        let item = match item {
            Ok(item) => item,
            // Nobody could read this one before either.
            Err(error) => {
                tracing::warn!("A password in a file of oo7 can't be read: {error}");
                continue;
            }
        };
        let attributes: BTreeMap<_, _> = item.attributes().clone().into_iter().collect();
        let kind = attributes.get(oo7::CONTENT_TYPE_ATTRIBUTE).cloned();
        let time = |at: std::time::Duration| {
            let seconds = i64::try_from(at.as_secs()).unwrap_or(0);
            Timestamp::from_second(seconds).unwrap_or(Timestamp::UNIX_EPOCH)
        };
        items.push(Item {
            label: item.label().into(),
            secret: Zeroizing::new(item.secret().as_bytes().to_vec()),
            kind: kind.unwrap_or_else(|| "text/plain".into()),
            made: time(item.created()),
            changed: time(item.modified()),
            attributes,
        });
    }
    // The same thing twice: the newer one counts, and goes last.
    items.sort_by_key(|item| item.changed);
    Ok(Opened::Items(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saved::tests::key;
    use crate::saved::to_bytes;
    use std::path::Path;

    /// oo7 itself, with a file of its own.
    struct Ring(PathBuf);

    impl Ring {
        fn save(&self, password: &str, items: &[(&str, &str)]) -> Vec<OldFile> {
            let runtime = tokio::runtime::Builder::new_current_thread().build();
            runtime.unwrap().block_on(async {
                let password = Some(oo7::Secret::text(password));
                let ring = UnlockedKeyring::load(&self.0, password).await.unwrap();
                for (app, secret) in items {
                    let secret = oo7::Secret::text(secret);
                    ring.create_item(app, &[("application", *app)], secret, true)
                        .await
                        .unwrap();
                }
                ring.write().await.unwrap();
            });
            self.file()
        }

        fn file(&self) -> Vec<OldFile> {
            let name = self.0.file_name().unwrap().to_string_lossy();
            vec![OldFile {
                name: name.into(),
                bytes: fs::read(&self.0).unwrap(),
            }]
        }
    }

    fn at(folder: &Path) -> Saved {
        Saved::open(&folder.join("keys"), key(), "pc").unwrap()
    }

    fn values(saved: &Saved, app: &str) -> Vec<String> {
        let mut found = Vec::new();
        for details in saved.details() {
            if apps::attributes(&details)["application"] != app || details.row.deleted.is_some() {
                continue;
            }
            let id = &details.row.id;
            let field = details.fields.iter().find(|one| one.name == field::SAVED);
            let earlier = field.unwrap().earlier.iter();
            let earlier = earlier.map(|one| saved.earlier(id, field::SAVED, one.since));
            let now = saved.value(id, field::SAVED);
            for value in [now].into_iter().chain(earlier) {
                let text = to_bytes(&value.unwrap()).unwrap().to_vec();
                found.push(String::from_utf8(text).unwrap());
            }
        }
        found
    }

    fn set(saved: &mut Saved, app: &str, value: &str) {
        let of_app = |details: &doma_keys::Details| apps::attributes(details)["application"] == app;
        let id = saved.details().into_iter().find(of_app).unwrap().row.id;
        let value = Some(to_text(value.as_bytes()));
        saved.change(&id, &[(field::SAVED.into(), value)]).unwrap();
    }

    fn amber() -> Secret {
        Secret::new("amber")
    }

    #[test]
    fn everything_of_oo7_arrives_once_and_stays_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let file = ring.save("amber", &[("mail", "sesame"), ("chromium", "open")]);
        let mut saved = at(folder.path());
        saved.take_old(file.clone(), Some(&amber())).unwrap();
        for _ in 0..2 {
            assert_eq!(saved.details().len(), 2);
            assert_eq!(values(&saved, "mail"), ["sesame"]);
            assert_eq!(values(&saved, "chromium"), ["open"]);
            assert!(saved.hints().is_empty() && !saved.old.waits());
            saved = at(folder.path());
            saved.take_old(file.clone(), Some(&amber())).unwrap();
        }
        let details = &saved.details()[0];
        assert_eq!(details.row.from, apps::FROM_OO7);
        assert_eq!(details.row.about, "", "nobody knows who has saved it");
        assert_eq!(
            apps::of(details).len(),
            apps::attributes(details)["application"].len()
        );
        assert_eq!(
            saved.old_files().unwrap().0["login.keyring"].0,
            file[0].bytes
        );
    }

    #[test]
    fn a_file_with_another_password_waits_and_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let file = ring.save("ember", &[("mail", "sesame")]);
        let mut saved = at(folder.path());
        saved.take_old(file.clone(), None).unwrap();
        assert!(saved.old.waits(), "nobody has typed anything");
        saved.take_old(file.clone(), Some(&amber())).unwrap();
        let mut saved = at(folder.path());
        assert!(saved.old.waits() && saved.details().is_empty());
        let hint = Hint {
            id: None,
            about: About::OldPasswords,
        };
        assert_eq!(saved.hints(), std::slice::from_ref(&hint));
        let wrong = saved.old_password(&amber()).unwrap_err();
        assert!(!wrong.to_string().contains("amber"));
        saved.old_password(&Secret::new("ember")).unwrap();
        assert_eq!(values(&saved, "mail"), ["sesame"]);
        assert!(saved.hints().is_empty());

        // Another one, and the owner doesn't care. The file stays.
        let file = Ring(folder.path().join("work.keyring")).save("blue", &[("a", "b")]);
        saved.take_old(file.clone(), Some(&amber())).unwrap();
        assert!(saved.ignore(&hint).unwrap() && !saved.old.waits());
        saved.take_old(file, Some(&amber())).unwrap();
        assert!(saved.hints().is_empty());
        assert_eq!(saved.old_files().unwrap().0.len(), 2);
    }

    #[test]
    fn a_visit_in_an_older_doma_goes_on_here() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let mut saved = at(folder.path());
        let file = ring.save("amber", &[("mail", "one"), ("chat", "x"), ("news", "n")]);
        saved.take_old(file, Some(&amber())).unwrap();
        set(&mut saved, "chat", "y");
        // Over there, Mail has a new token, and somebody has found a new app. The password of the account has changed, too.
        ring.save("amber", &[("mail", "two"), ("notes", "new")]);
        let file = ring.file();
        saved.take_old(file, Some(&amber())).unwrap();
        assert_eq!(values(&saved, "mail"), ["two", "one"]);
        assert_eq!(values(&saved, "chat"), ["y", "x"], "it was changed here");
        assert_eq!(values(&saved, "notes"), ["new"]);
        assert_eq!(values(&saved, "news"), ["n"]);
        assert!(saved.hints().is_empty());
        assert_eq!(saved.old_files().unwrap().0.len(), 1, "only the newest");

        // Both have changed it, so what is here counts, and the other one isn't lost.
        set(&mut saved, "mail", "three");
        let file = ring.save("amber", &[("mail", "four")]);
        saved.take_old(file, Some(&amber())).unwrap();
        let mail = values(&saved, "mail");
        assert_eq!(mail[0], "three");
        assert!(mail.contains(&"four".to_owned()) && mail.contains(&"two".to_owned()));
        let hints = saved.hints();
        assert_eq!(hints[0].about, About::AnotherKey);
        assert!(saved.ignore(&hints[0]).unwrap() && saved.hints().is_empty());
    }

    #[test]
    fn a_key_that_an_older_doma_has_made_anew_never_replaces_the_one_here() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = at(folder.path());
        let file = Ring(folder.path().join("login.keyring")).save("amber", &[("chromium", "one")]);
        saved.take_old(file, Some(&amber())).unwrap();
        // The file had left the home folder. oo7 began anew, and so did Chromium.
        let other = folder.path().join("other");
        fs::create_dir(&other).unwrap();
        let ring = Ring(other.join("login.keyring"));
        for _ in 0..2 {
            let file = ring.save("amber", &[("chromium", "two")]);
            saved.take_old(file, Some(&amber())).unwrap();
            assert_eq!(values(&saved, "chromium"), ["one", "two"]);
        }
        assert_eq!(saved.hints().len(), 1);
        // It has changed again over there, and that still isn't a reason.
        let file = ring.save("amber", &[("chromium", "three")]);
        saved.take_old(file, Some(&amber())).unwrap();
        let mut all = values(&saved, "chromium");
        assert_eq!(all[0], "one");
        // All of this happened within a second, and each one still has a time of its own.
        all.sort();
        assert_eq!(all, ["one", "three", "two"]);
    }

    #[test]
    fn what_was_deleted_here_doesnt_come_back() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let mut saved = at(folder.path());
        let file = ring.save("amber", &[("mail", "one")]);
        saved.take_old(file, Some(&amber())).unwrap();
        let id = saved.details()[0].row.id.clone();
        saved.delete(&id).unwrap();
        // The file is another one by now, and Mail's is the same.
        let file = ring.save("amber", &[("chat", "x")]);
        saved.take_old(file, Some(&amber())).unwrap();
        assert!(values(&saved, "mail").is_empty());
        // Mail was set up again over there.
        let file = ring.save("amber", &[("mail", "two")]);
        saved.take_old(file, Some(&amber())).unwrap();
        assert_eq!(values(&saved, "mail"), ["two"]);
    }

    #[test]
    fn the_files_leave_after_a_month_and_only_what_is_here() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = at(folder.path());
        let file = Ring(folder.path().join("login.keyring")).save("amber", &[("mail", "one")]);
        let sum = apps::checksum(&file[0].bytes);
        let other = Ring(folder.path().join("work.keyring")).save("blue", &[("a", "b")]);
        saved.take_old(file, Some(&amber())).unwrap();
        saved.take_old(other, Some(&amber())).unwrap();
        assert!(saved.old_may_go().is_empty());
        for file in saved.old.list.files.values_mut() {
            file.since -= jiff::SignedDuration::from_hours(31 * 24);
        }
        assert_eq!(saved.old_may_go(), [sum], "nobody has opened the other one");
        // Back in the home folder, for an older Doma.
        saved.old_files().unwrap();
        assert!(saved.old_may_go().is_empty());
    }

    /// Every program can put something there. It would fill the disk, and the window could get the good ones back only together with it.
    #[test]
    fn what_nobody_can_use_takes_no_room_here() {
        let folder = tempfile::tempdir().unwrap();
        let mut saved = at(folder.path());
        let good = Ring(folder.path().join("login.keyring")).save("amber", &[("mail", "one")]);
        saved.take_old(good.clone(), Some(&amber())).unwrap();
        let empty = Ring(folder.path().join("empty.keyring")).save("blue", &[]);
        saved.take_old(empty, Some(&amber())).unwrap();
        for at in 0..MOST_WAITING + 3 {
            let mut bytes = BEGIN.to_vec();
            // More rounds than anybody would wait for.
            bytes.resize(100, 0xff);
            bytes.push(at as u8);
            let mut files =
                Ring(folder.path().join(format!("{at}.keyring"))).save("blue", &[("a", "b")]);
            files.push(OldFile {
                name: format!("nonsense-{at}.keyring"),
                bytes,
            });
            saved.take_old(files, None).unwrap();
        }
        let on_disk = || {
            fs::read_dir(folder.path().join("keys/old"))
                .unwrap()
                .count()
        };
        // The good one, those that wait, and the list.
        assert_eq!(on_disk(), 1 + MOST_WAITING + 1);
        assert_eq!(saved.old.list.files.len(), 1 + MOST_WAITING + 1);
        let back = saved.old_files().unwrap().0;
        assert_eq!(back.len(), 1 + MOST_WAITING);
        assert!(back["login.keyring"].0 == good[0].bytes);
    }

    #[test]
    fn nonsense_and_half_a_file_dont_stand_in_the_way() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let whole = ring.save("amber", &[("mail", "one")]).remove(0).bytes;
        let mut saved = at(folder.path());
        for bytes in [b"nonsense".to_vec(), Vec::new(), whole[..60].to_vec()] {
            let name = "login.keyring".into();
            let file = vec![OldFile { name, bytes }];
            saved.take_old(file, Some(&amber())).unwrap();
            assert!(!saved.old.waits() && saved.details().is_empty());
        }
        saved.take_old(ring.file(), Some(&amber())).unwrap();
        assert_eq!(values(&saved, "mail"), ["one"]);
        let on_disk = fs::read_dir(folder.path().join("keys/old")).unwrap();
        assert_eq!(on_disk.count(), 2, "the good one and the list");
        // Neither of them says anything.
        for file in fs::read_dir(folder.path().join("keys/old")).unwrap() {
            let file = fs::read(file.unwrap().path()).unwrap();
            for word in ["keyring", "Gnome", "mail"] {
                assert!(!file.windows(word.len()).any(|part| part == word.as_bytes()));
            }
        }
    }

    #[test]
    fn without_the_list_everything_is_compared_once_more() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let mut saved = at(folder.path());
        let file = ring.save("amber", &[("mail", "one"), ("chat", "x")]);
        saved.take_old(file.clone(), Some(&amber())).unwrap();
        set(&mut saved, "mail", "two");
        fs::write(folder.path().join("keys/old/list"), "broken").unwrap();
        let mut saved = at(folder.path());
        saved.take_old(file, Some(&amber())).unwrap();
        assert_eq!(saved.details().len(), 2);
        assert_eq!(values(&saved, "mail"), ["two", "one"]);
        assert!(saved.hints().is_empty());
    }

    #[test]
    fn a_file_that_would_take_hours_to_open_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let mut file = ring.save("amber", &[("mail", "one")]).remove(0);
        // How often the password is worked over stands in the file, and every program can write one.
        assert_eq!(file.bytes[54..58], 100_000_u32.to_le_bytes());
        file.bytes[54..58].copy_from_slice(&u32::MAX.to_le_bytes());
        let (send, done) = std::sync::mpsc::channel();
        let mut saved = at(folder.path());
        std::thread::spawn(move || {
            saved.take_old(vec![file], Some(&amber())).unwrap();
            let _ = send.send(saved.old.waits());
        });
        let waits = done.recv_timeout(std::time::Duration::from_secs(20));
        assert_eq!(waits, Ok(false), "everything else waits for this");
    }

    #[test]
    fn until_a_file_is_safe_here_nobody_hears_that_there_is_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let file = ring.save("amber", &[("mail", "one")]);
        let mut saved = at(folder.path());
        // As with a full disk, nothing can be written there.
        let place = folder.path().join("keys/old");
        fs::remove_dir(&place).unwrap();
        fs::write(&place, "").unwrap();
        assert!(saved.take_old(file.clone(), Some(&amber())).is_err());
        assert!(saved.old.waits());
        fs::remove_file(&place).unwrap();
        fs::create_dir(&place).unwrap();
        saved.take_old(file, Some(&amber())).unwrap();
        assert!(!saved.old.waits());
        assert_eq!(values(&saved, "mail"), ["one"]);
    }

    #[test]
    fn the_file_that_opened_goes_back_and_not_what_somebody_has_put_in_its_place() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let good = ring.save("amber", &[("mail", "one")]);
        let mut saved = at(folder.path());
        saved.take_old(good.clone(), Some(&amber())).unwrap();
        // One without an end, and one whose password nobody knows. The owner has said that this doesn't matter.
        for bytes in [b"nonsense".to_vec(), good[0].bytes[..90].to_vec()] {
            let name = "login.keyring".into();
            let file = vec![OldFile { name, bytes }];
            saved.take_old(file, Some(&amber())).unwrap();
        }
        fs::create_dir(folder.path().join("other")).unwrap();
        let other = Ring(folder.path().join("other/login.keyring"));
        let other = other.save("blue", &[("mail", "x")]);
        saved.take_old(other.clone(), Some(&amber())).unwrap();
        let back = |saved: &mut Saved| saved.old_files().unwrap().0["login.keyring"].0.clone();
        assert!(back(&mut saved) == other[0].bytes, "it still waits");
        let hint = Hint {
            id: None,
            about: About::OldPasswords,
        };
        assert!(saved.ignore(&hint).unwrap());
        assert!(back(&mut saved) == good[0].bytes);
    }

    #[test]
    fn a_home_folder_from_an_old_copy_brings_no_old_value_back() {
        let folder = tempfile::tempdir().unwrap();
        let ring = Ring(folder.path().join("login.keyring"));
        let mut saved = at(folder.path());
        let before = ring.save("amber", &[("mail", "one")]);
        saved.take_old(before.clone(), Some(&amber())).unwrap();
        let after = ring.save("amber", &[("mail", "two")]);
        saved.take_old(after, Some(&amber())).unwrap();
        assert_eq!(values(&saved, "mail"), ["two", "one"]);
        // All of this happens within a second, and oo7 only writes seconds down. So the visit was ten seconds later.
        let there = saved.entries().next();
        let (id, mut entry) = there
            .map(|(id, entry)| (id.clone(), entry.clone()))
            .unwrap();
        let two = to_text(b"two");
        entry.put(field::SAVED, Some(two.reveal()), saved.at(now() + 10_000));
        saved.write(id, entry).unwrap();
        saved.take_old(before, Some(&amber())).unwrap();
        assert_eq!(values(&saved, "mail")[0], "two");
        assert!(saved.hints().is_empty());
    }
}
