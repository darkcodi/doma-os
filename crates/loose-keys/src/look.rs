//! The look itself: first at what is in the list, then at the places where programs keep their keys, then at the rest of the home
//! folder. Files that haven't changed since they were read are left alone.

use crate::list::{Key, List, Seen};
use crate::places::{self, Interest, PLACES, Place};
use crate::read::{self, Stamp};
use crate::walk::{Entry, Walk};
use crate::{kinds, words};
use doma_key_finder::{Found, Kind, Sure};
use jiff::Timestamp;
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The history of a shell can grow for years.
const LARGEST_KNOWN: u64 = 32 * 1024 * 1024;

/// How far a look goes. What it has found by then counts, and the next one goes on from there.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// Folders below the home folder. `~/Projects/shop` is 2 deep.
    pub depth: usize,
    pub entries: usize,
    /// Larger files are left out, but for those of [`PLACES`].
    pub largest: u64,
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            depth: 14,
            entries: 3_000_000,
            largest: 256 * 1024,
            time: Duration::from_secs(600),
        }
    }
}

/// Where to look.
#[derive(Debug, Clone, Copy)]
pub struct Where<'a> {
    pub home: &'a Path,
    /// Doma's folder, `~/.local/state/doma`.
    pub state: &'a Path,
    /// Files and folders that Protected files guards already. Nothing in there is opened.
    pub guarded: &'a [PathBuf],
}

/// Whether a file in which a program keeps its keys has none in it, such as after a move. False if nobody can say, or if it isn't one of these.
pub fn is_empty(home: &Path, path: &str) -> bool {
    let content = read::read(&home.join(path), LARGEST_KNOWN).ok();
    let values =
        content.and_then(|content| kinds::values(crate::way::way_of(path, ""), &content.bytes));
    values.is_some_and(|values| values.is_empty())
}

/// Looks at everything that has changed, and puts it into the list. It can take minutes, and lets everything else on the computer go
/// first. `stop` ends it early.
pub fn look(places: &Where, limits: &Limits, stop: &AtomicBool) -> io::Result<List> {
    std::thread::scope(|scope| {
        // A thread of its own, because nobody may raise a priority again.
        let look = scope.spawn(|| {
            step_back();
            go_through(places, limits, stop)
        });
        look.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// The lowest priority for the processor and the disk, for this thread alone.
fn step_back() {
    const PROCESS: libc::c_int = 1;
    const IDLE: libc::c_int = 3 << 13;
    // Neither is worth giving up for.
    let _ = rustix::process::setpriority_process(None, 19);
    // SAFETY: it only takes numbers.
    let _ = unsafe { libc::syscall(libc::SYS_ioprio_set, PROCESS, 0, IDLE) };
}

fn go_through(places: &Where, limits: &Limits, stop: &AtomicBool) -> io::Result<List> {
    // Its salt has to be on the disk before the first checksum is made with it.
    let list = List::change(places.state, |list| list.clone())?;
    let before = Seen::read(places.state);
    let walk = walk(places, limits, stop);
    let mut found = known_ones(&list, &walk);
    let mut done: HashSet<(u64, u64)> = std::mem::take(&mut found.done);
    let mut keys = found.keys;
    let mut seen = Seen::default();
    let is_whole = walk.run(|entry| {
        // The same file at a second place, too.
        if !done.insert(entry.stamp.file) {
            return;
        }
        let mark = Seen::mark(&entry.path, &entry.stamp);
        if before.has(mark) {
            return seen.add(mark);
        }
        let Ok(content) = read::read(&walk.home.join(&entry.path), limits.largest) else {
            return;
        };
        let more = in_file(&list, &entry, &content.bytes);
        match more.is_empty() {
            true => seen.add(mark),
            false => keys.extend(more),
        }
    });
    if !is_whole {
        seen.join(before);
    }
    seen.save(places.state)?;
    List::change(places.state, |list| {
        list.put(keys);
        list.looked = Some(Timestamp::now());
        list.is_cut_off = !is_whole;
        list.clone()
    })
}

/// Looks only at what is in the list and whether it is still true. That takes no time, so the window does it.
pub fn check(places: &Where) -> io::Result<List> {
    let stop = AtomicBool::new(false);
    let list = List::change(places.state, |list| list.clone())?;
    let found = known_ones(&list, &walk(places, &Limits::default(), &stop));
    let fresh = |key: &Key| {
        found
            .keys
            .iter()
            .find(|new| (&new.path, &new.what) == (&key.path, &key.what))
            .cloned()
    };
    List::change(places.state, |now| {
        // Something else may have changed the list meanwhile.
        let known = |key: &&Key| {
            list.all()
                .iter()
                .any(|old| (&old.path, &old.what) == (&key.path, &key.what))
        };
        let keys = now.all().iter().filter_map(|key| {
            if known(&key) {
                fresh(key)
            } else {
                Some(key.clone())
            }
        });
        let keys = keys.collect();
        now.put(keys);
        now.clone()
    })
}

fn walk<'a>(places: &Where<'a>, limits: &Limits, stop: &'a AtomicBool) -> Walk<'a> {
    Walk {
        home: places.home,
        elsewhere: doma_packages::elsewhere(),
        guarded: places.guarded,
        depth: limits.depth,
        entries: limits.entries,
        largest: limits.largest,
        ends: Instant::now() + limits.time,
        stop,
    }
}

struct KnownOnes {
    keys: Vec<Key>,
    /// The files that were read for it.
    done: HashSet<(u64, u64)>,
}

/// The files in the list, and those where programs keep their keys.
fn known_ones(list: &List, walk: &Walk) -> KnownOnes {
    let mut found = KnownOnes {
        keys: Vec::new(),
        done: HashSet::new(),
    };
    let listed = list.all().iter().map(|key| (&*key.path, key.tracked));
    let places = PLACES.iter().map(|place| (place.path, false));
    let mut paths: BTreeMap<&str, bool> = BTreeMap::new();
    for (path, tracked) in listed.chain(places) {
        *paths.entry(path).or_default() |= tracked;
    }
    for (path, tracked) in paths {
        let whole = walk.home.join(path);
        // A list that somebody has changed doesn't lead out of the home folder.
        if path.starts_with('/')
            || path.split('/').any(|part| part == "..")
            || walk.is_guarded(&whole)
        {
            continue;
        }
        let Ok(content) = read::read(&whole, LARGEST_KNOWN) else {
            continue;
        };
        if !found.done.insert(content.stamp.file) {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let entry = Entry {
            path: path.into(),
            in_project: project_part(walk.home, path).into(),
            interest: places::interest(name),
            stamp: content.stamp,
            tracked,
        };
        found.keys.extend(in_file(list, &entry, &content.bytes));
    }
    found
}

/// The path as seen from the project that it is in. A project in a folder `tests` isn't a test.
fn project_part<'a>(home: &Path, path: &'a str) -> &'a str {
    let ends = path.match_indices('/').map(|(at, _)| at);
    let project = ends.rev().find(|at| {
        home.join(&path[..*at])
            .join(".git")
            .symlink_metadata()
            .is_ok()
    });
    project.map_or(path, |at| &path[at + 1..])
}

/// The keys in one file, one for each kind.
fn in_file(list: &List, entry: &Entry, bytes: &[u8]) -> Vec<Key> {
    let place = places::known(&entry.path);
    let mut all: Vec<(String, Zeroizing<Vec<u8>>)> = Vec::new();
    match place.and_then(|place| kinds::values(place.way, bytes)) {
        Some(values) => {
            let what = place.map_or("", |place| place.what);
            all.extend(
                values
                    .into_iter()
                    .map(|value| (what.into(), Zeroizing::new(value.reveal().into()))),
            );
        }
        None => {
            // A small database of a program is no text, but its keys stand in there as they are.
            let plain = (place.is_some() && doma_key_finder::is_binary(bytes)).then(|| {
                let letters = bytes
                    .iter()
                    .map(|byte| if *byte == 0 { b' ' } else { *byte });
                Zeroizing::new(letters.collect::<Vec<u8>>())
            });
            let bytes = plain.as_deref().map_or(bytes, |plain| plain);
            let found = doma_key_finder::find(&entry.in_project, bytes).into_iter();
            let found = found.filter(|found| counts(found, entry.interest, place));
            all.extend(found.map(|found| {
                (
                    what(&found, entry, place, bytes),
                    Zeroizing::new(bytes[found.range].to_vec()),
                )
            }));
        }
    }
    let mut keys: BTreeMap<String, Key> = BTreeMap::new();
    for (what, value) in all {
        let key = keys
            .entry(what)
            .or_insert_with_key(|what| new(entry, what, &entry.stamp));
        let mark = list.mark(&value);
        if !key.marks.contains(&mark) {
            key.marks.push(mark);
        }
    }
    for key in keys.values_mut() {
        key.count = count(key);
    }
    keys.into_values().collect()
}

fn new(entry: &Entry, what: &str, stamp: &Stamp) -> Key {
    Key {
        path: entry.path.clone(),
        what: what.into(),
        count: 1,
        since: stamp.modified.0,
        marks: Vec::new(),
        tracked: entry.tracked,
        told: false,
    }
}

/// An AWS key has two halves, its ID and its secret, and people call both together one key.
fn count(key: &Key) -> usize {
    match &*key.what {
        "AWS key" => key.marks.len().div_ceil(2),
        // A sign-in with several tokens is one sign-in.
        what if what.ends_with("sign-in") || what == "Google key" => 1,
        _ => key.marks.len(),
    }
}

/// Whether this is worth a line. In a file of any kind, a value with a telling name is often nothing, so there it has to look like a
/// key of somebody.
fn counts(found: &Found, interest: Interest, place: Option<&Place>) -> bool {
    let is_named = matches!(found.kind, Kind::Password | Kind::Token | Kind::Secret);
    // Nothing opens with it without the passphrase.
    !found.locked
        && found.sure >= Sure::Likely
        && (!is_named || interest == Interest::Values || place.is_some())
}

/// What the owner calls it.
fn what(found: &Found, entry: &Entry, place: Option<&Place>, bytes: &[u8]) -> String {
    if let Some(place) = place.filter(|place| !place.what.is_empty()) {
        return place.what.into();
    }
    let name = entry.path.rsplit('/').next().unwrap_or_default();
    let is_for_ssh = entry.path.starts_with(".ssh/") || name.starts_with("id_");
    match found.kind {
        Kind::PrivateKey if is_for_ssh => Kind::Ssh.name().into(),
        Kind::PrivateKey if kinds::is_google_service(bytes) => "Google key".into(),
        kind => words::kind(kind),
    }
}
