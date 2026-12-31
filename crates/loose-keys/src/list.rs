//! The list of keys that lie around, in `~/.local/state/doma/loose-keys`. No key is in there, and none can be worked out of it.
//!
//! | File | What |
//! | --- | --- |
//! | `list.json` | The keys, what the owner is fine with, and where moved ones went |
//! | `seen` | Checksums of files without a key, as they were. They aren't read again until they change |
//! | `lock` | Whoever changes the list holds it |

use crate::read;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Nobody has more keys than fit in there.
const MOST: u64 = 16 * 1024 * 1024;
/// So many moves are remembered.
const MOVES: usize = 500;

/// Keys of one kind in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Key {
    /// As seen from the home folder. A stranger can have named it, so clean it before you show it.
    pub path: String,
    /// `AWS key`.
    pub what: String,
    #[serde(default = "one")]
    pub count: usize,
    /// When the file was changed last, in seconds since 1970.
    #[serde(default)]
    pub since: i64,
    /// Salted checksums, to know a key again.
    #[serde(default)]
    pub marks: Vec<String>,
    /// Git has the file in the history of its project, too.
    #[serde(default)]
    pub tracked: bool,
    /// The owner has seen it in the window, or a balloon has spoken of it.
    #[serde(default)]
    pub told: bool,
}

fn one() -> usize {
    1
}

/// The owner doesn't want to hear about this any more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fine {
    /// Whatever key of this kind is in that file. A program may get a new one every day.
    path: String,
    what: String,
    /// The same keys anywhere else.
    #[serde(default)]
    marks: Vec<String>,
}

/// Where a key went, for whoever looks for it in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub path: String,
    pub what: String,
    /// The name of the entry in Doma Keys.
    pub to: String,
    pub when: Timestamp,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct List {
    /// When Doma could have looked for the first time.
    pub first: Option<Timestamp>,
    /// The end of the last look.
    pub looked: Option<Timestamp>,
    /// That look came to a limit, and there may be more.
    pub is_cut_off: bool,
    salt: String,
    keys: Vec<Key>,
    fine: Vec<Fine>,
    pub moved: Vec<Moved>,
    /// What a newer version of Doma has written there.
    #[serde(flatten)]
    newer: Map<String, Value>,
}

impl List {
    /// The list as it is. One that is missing or broken is empty.
    pub fn read(state: &Path) -> List {
        let file = folder(state).join("list.json");
        let mut list: List = match read::read(&file, MOST) {
            Ok(content) => serde_json::from_slice(&content.bytes).unwrap_or_else(|error| {
                tracing::warn!("{} can't be read: {error}", file.display());
                List::default()
            }),
            Err(_) => List::default(),
        };
        if list.salt.len() != 32 {
            // Without its salt, no checksum in it means anything.
            list.keys.clear();
            list.fine.iter_mut().for_each(|fine| fine.marks.clear());
            list.salt = random();
        }
        list
    }

    /// Changes the list on the disk, one after the other. Nothing slow belongs into `change`.
    pub fn change<T>(state: &Path, change: impl FnOnce(&mut List) -> T) -> io::Result<T> {
        let file = folder(state).join("list.json");
        read::folder_for(&file)?;
        let alone = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(file.with_file_name("lock"))?;
        alone.lock()?;
        let mut list = List::read(state);
        let done = change(&mut list);
        list.moved.drain(..list.moved.len().saturating_sub(MOVES));
        read::replace(&file, &serde_json::to_vec_pretty(&list)?, 0o600)?;
        Ok(done)
    }

    /// Everything the owner hasn't settled yet, the newest last.
    pub fn open(&self) -> impl Iterator<Item = &Key> {
        self.keys.iter().filter(|key| !self.is_fine(key))
    }

    /// Those that nobody has spoken of yet.
    pub fn new_ones(&self) -> impl Iterator<Item = &Key> {
        self.open().filter(|key| !key.told)
    }

    /// Everything that was found, whether the owner is fine with it or not.
    pub fn all(&self) -> &[Key] {
        &self.keys
    }

    fn is_fine(&self, key: &Key) -> bool {
        self.fine.iter().any(|fine| {
            let is_same =
                !key.marks.is_empty() && key.marks.iter().all(|mark| fine.marks.contains(mark));
            is_same || (&fine.path, &fine.what) == (&key.path, &key.what)
        })
    }

    /// **Don't warn again.**
    pub fn be_fine_with(&mut self, path: &str, what: &str) {
        let marks = self
            .keys
            .iter()
            .filter(|key| (&*key.path, &*key.what) == (path, what));
        let marks = marks.flat_map(|key| key.marks.clone()).collect();
        self.fine
            .retain(|fine| (&*fine.path, &*fine.what) != (path, what));
        self.fine.push(Fine {
            path: path.into(),
            what: what.into(),
            marks,
        });
    }

    /// All of these were spoken of.
    pub fn tell(&mut self, keys: &[Key]) {
        let is_one = |key: &Key| {
            keys.iter()
                .any(|told| (&told.path, &told.what) == (&key.path, &key.what))
        };
        self.keys
            .iter_mut()
            .filter(|key| is_one(key))
            .for_each(|key| key.told = true);
    }

    pub fn note_move(&mut self, path: &str, what: &str, to: &str) {
        self.moved.push(Moved {
            path: path.into(),
            what: what.into(),
            to: to.into(),
            when: Timestamp::now(),
        });
    }

    /// Puts what was found into the list. What was known and is still there keeps what the owner knows about it.
    pub(crate) fn put(&mut self, mut found: Vec<Key>) {
        for key in &mut found {
            let known = |old: &Key| (&old.path, &old.what) == (&key.path, &key.what);
            key.told = self.keys.iter().any(|old| known(old) && old.told);
        }
        found.sort_by(|a, b| {
            (a.since, &a.path, &a.what)
                .cmp(&(b.since, &b.path, &b.what))
                .reverse()
        });
        self.keys = found;
    }

    /// The checksum of a key, short enough that it fits to many wrong ones, too.
    pub(crate) fn mark(&self, key: &[u8]) -> String {
        let mut mark = doma_key_finder::mark(self.salt.as_bytes(), key);
        mark.truncate(16);
        mark
    }
}

pub fn folder(state: &Path) -> PathBuf {
    state.join("loose-keys")
}

fn random() -> String {
    let mut bytes = [0u8; 16];
    let mut done = 0;
    while done < bytes.len() {
        match rustix::rand::getrandom(&mut bytes[done..], rustix::rand::GetRandomFlags::empty()) {
            Ok(more) => done += more,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("the kernel has no random numbers: {error}"),
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Files that had no key in them, by a checksum of their place, size and times. Another version of Doma knows other keys, and looks at
/// all of them again.
#[derive(Debug, Default)]
pub(crate) struct Seen(HashSet<u64>);

/// 32 MB of them.
const MOST_SEEN: usize = 4_000_000;

impl Seen {
    fn head() -> u64 {
        short(env!("CARGO_PKG_VERSION").as_bytes())
    }

    pub fn read(state: &Path) -> Seen {
        let content = read::read(&folder(state).join("seen"), 8 * (MOST_SEEN as u64 + 1));
        let bytes = content.map(|content| content.bytes).unwrap_or_default();
        let (numbers, _) = bytes.as_chunks::<8>();
        let mut numbers = numbers.iter().map(|one| u64::from_le_bytes(*one));
        match numbers.next() == Some(Seen::head()) {
            true => Seen(numbers.collect()),
            false => Seen::default(),
        }
    }

    pub fn save(&self, state: &Path) -> io::Result<()> {
        let file = folder(state).join("seen");
        read::folder_for(&file)?;
        let mut numbers: Vec<u64> = self.0.iter().copied().take(MOST_SEEN).collect();
        numbers.sort_unstable();
        numbers.insert(0, Seen::head());
        let bytes: Vec<u8> = numbers
            .iter()
            .flat_map(|number| number.to_le_bytes())
            .collect();
        read::replace(&file, &bytes, 0o600)
    }

    pub fn mark(path: &str, stamp: &read::Stamp) -> u64 {
        short(
            format!(
                "{path}\0{}\0{}\0{:?}\0{:?}",
                stamp.file.1, stamp.size, stamp.modified, stamp.changed
            )
            .as_bytes(),
        )
    }

    pub fn has(&self, mark: u64) -> bool {
        self.0.contains(&mark)
    }

    pub fn add(&mut self, mark: u64) {
        self.0.insert(mark);
    }

    pub fn join(&mut self, other: Seen) {
        self.0.extend(other.0);
    }
}

fn short(bytes: &[u8]) -> u64 {
    let sum = Sha256::digest(bytes);
    u64::from_le_bytes(sum[..8].try_into().expect("eight bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str, what: &str, mark: &str) -> Key {
        let (path, what, marks) = (path.into(), what.into(), vec![mark.into()]);
        Key {
            path,
            what,
            count: 1,
            since: 1,
            marks,
            tracked: false,
            told: false,
        }
    }

    fn names<'a>(keys: impl Iterator<Item = &'a Key>) -> Vec<&'a str> {
        keys.map(|key| &*key.path).collect()
    }

    #[test]
    fn nothing_is_said_twice_and_a_key_that_is_fine_stays_quiet() {
        let state = tempfile::tempdir().unwrap();
        let state = state.path();
        let found = || vec![key("a/.env", "AWS key", "1"), key("b", "SSH key", "2")];
        List::change(state, |list| list.put(found())).unwrap();
        let list = List::read(state);
        assert_eq!(names(list.new_ones()), ["b", "a/.env"]);
        List::change(state, |list| list.tell(&found()[..1])).unwrap();
        assert_eq!(names(List::read(state).new_ones()), ["b"]);
        List::change(state, |list| list.be_fine_with("a/.env", "AWS key")).unwrap();
        // The same key somewhere else, another one in the same place, and one of another kind.
        let more = [
            key("c/.env", "AWS key", "1"),
            key("a/.env", "AWS key", "3"),
            key("a/.env", "Stripe key", "4"),
        ];
        List::change(state, |list| {
            list.put(found().into_iter().skip(1).chain(more).collect())
        })
        .unwrap();
        let list = List::read(state);
        let mut open: Vec<_> = list.open().map(|key| (&*key.path, &*key.what)).collect();
        open.sort();
        assert_eq!(open, [("a/.env", "Stripe key"), ("b", "SSH key")]);
        assert_eq!(list.all().len(), 4);
    }

    #[test]
    fn a_broken_list_is_empty_and_a_newer_one_keeps_what_is_new() {
        let state = tempfile::tempdir().unwrap();
        let file = folder(state.path()).join("list.json");
        read::folder_for(&file).unwrap();
        for broken in ["", "[]", "{\"keys\": 3}", "{\"keys\": [{\"path\": 1}]}"] {
            std::fs::write(&file, broken).unwrap();
            assert_eq!(List::read(state.path()).all(), []);
        }
        std::fs::write(&file, "{\"asleep\": 7}").unwrap();
        List::change(state.path(), |list| {
            list.put(vec![key("a", "SSH key", "1")])
        })
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"asleep\": 7"), "{text}");
        let salt = List::read(state.path()).salt;
        assert_eq!(salt, List::read(state.path()).salt);
        assert_eq!(salt.len(), 32);
    }

    #[test]
    fn what_was_seen_counts_for_this_version_only() {
        let state = tempfile::tempdir().unwrap();
        let mut seen = Seen::default();
        seen.add(7);
        seen.save(state.path()).unwrap();
        assert!(Seen::read(state.path()).has(7) && !Seen::read(state.path()).has(8));
        let file = folder(state.path()).join("seen");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes[0] ^= 1;
        std::fs::write(&file, bytes).unwrap();
        assert!(!Seen::read(state.path()).has(7));
    }
}
