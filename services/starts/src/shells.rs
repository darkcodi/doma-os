//! Whether a shell has read what root knows. The guard asks this before it believes that the owner has typed something
//! (`services/guard/src/typed.rs`): a line in `~/.bashrc` can run `sudo` by itself, or put something in front of the next one.
//!
//! Nobody is kept from writing anywhere, and nothing is read as long as nobody types `sudo`. Then the files of that kind of shell are
//! compared with the list of what may start ([`crate::kept`]). A file has changed if one of these is true:
//!
//! 1. **It isn't what the list has.**
//! 2. **It has changed since the shell started,** whatever is in it now. A line in it can put the old text back as soon as the shell has read
//!    it. No program of the owner can set the time that the kernel notes for this (`ctime`), unlike the one that `touch` sets. So an older
//!    tab asks as well: nobody can tell whether it has read the file from before, or one that was changed once more afterwards.
//! 3. **It has gone,** or a folder on the way to it. The kernel keeps no time for that, so it tells this program about each one (inotify).
//!
//! The same goes for programs that take the place of one of the system, because they are in a folder that comes first in `PATH`, and for
//! variables with which the first shell has started.
//!
//! The owner can say that a change was theirs ([`Shells::vouch`]). Without a list, whatever is older than this program counts as known.
//!
//! **What it can't see:** files that another file reads, if they are no scripts that the list knows by name, what `nix develop` runs in a
//! project, and settings of other terminals. A folder that is there for less than a moment can be missed, too.

use crate::kept::{State, Store, Vouched};
use crate::look::{self, Below, System, ends_with_one, matches};
use crate::places::{self, Counts, PLACES, Place, What};
use doma_guard::clean;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use rustix::time::{ClockId, clock_gettime};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A command that looks typed.
#[derive(Debug, Clone, Default)]
pub struct Typed {
    /// The shells between it and the terminal, by the names of their programs, and how long after the start of the computer each has started.
    pub shells: Vec<(String, Duration)>,
    /// When the command itself has started.
    pub began: Duration,
    /// Where it runs.
    pub folder: PathBuf,
    /// With which environment the first shell has started, and the command.
    pub first: Vec<String>,
    pub now: Vec<String>,
    /// That of the session, if the shell belongs to one.
    pub session: Vec<String>,
}

/// Something that isn't as root knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: Kind,
    /// As people read it, and cleaned: `~/.bashrc`, `LD_PRELOAD`.
    pub name: String,
    path: PathBuf,
    /// What it was when somebody was asked about it. Whatever comes later is another change.
    stamp: String,
    print: Option<String>,
    number: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    /// A variable that the first shell has got.
    Variable,
    /// Too much has changed at once.
    Lost,
    /// Nobody could look.
    Unknown,
}

impl Change {
    /// For whoever has no time to wait for the answer.
    pub fn unknown() -> Change {
        Change {
            kind: Kind::Unknown,
            name: String::new(),
            path: PathBuf::new(),
            stamp: String::new(),
            print: None,
            number: 0,
        }
    }
}

/// For the window and for the terminal: `~/.bashrc has changed since you signed in.`
pub fn sentence(changes: &[Change]) -> String {
    let of = |kind: Kind| changes.iter().filter(move |change| change.kind == kind);
    let files: Vec<&str> = of(Kind::File).map(|change| change.name.as_str()).collect();
    let files = match files[..] {
        [] => None,
        [one] => Some(format!("{one} has changed since you signed in.")),
        [one, two] => Some(format!("{one} and {two} have changed since you signed in.")),
        [one, two, ..] => Some(format!(
            "{one}, {two} and {} more have changed since you signed in.",
            files.len() - 2
        )),
    };
    let variable = of(Kind::Variable).next();
    let variable = variable.map(|one| format!("Something has set {} for your shell.", one.name));
    let lost = of(Kind::Lost).next().map(|_| {
        "So much has changed in your home folder at once that Doma couldn't follow.".to_owned()
    });
    let unknown = of(Kind::Unknown)
        .next()
        .map(|_| "Doma can't look at the files of your shell right now.".to_owned());
    let all = [files, variable, lost, unknown];
    all.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Whether the owner can say that all of it was them.
pub fn can_be_theirs(changes: &[Change]) -> bool {
    changes.iter().all(|change| change.kind != Kind::Unknown)
}

/// Lets a shell or a program load something. A list of files or folders is harmless if all of them belong to root.
const LISTS: [&str; 7] = [
    "BASH_ENV",
    "ENV",
    "FPATH",
    "INPUTRC",
    "LD_AUDIT",
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
];
/// The shell runs what is in them.
const COMMANDS: [&str; 6] = ["PROMPT_COMMAND", "PS0", "PS1", "PS2", "PS4", "SHELLOPTS"];

/// So much of what has gone is remembered.
const MOST_GONE: usize = 1000;
const MOST_KNOWN: usize = 10_000;

const SCRIPT: Place = Place {
    at: "",
    ends: &[],
    what: What::Script,
    counts: Counts::All,
};
const PROGRAM: Place = Place {
    at: "",
    ends: &[],
    what: What::Program,
    counts: Counts::NameOfProgram,
};
const NIX_PROFILES: [&str; 2] = [".nix-profile", ".local/state/nix/profile"];

/// Whether this kind of shell reads this by itself, or something that runs in each of them.
fn reads(shell: &str, at: &str) -> bool {
    let starts = |all: &[&str]| all.iter().any(|start| at.starts_with(start));
    if at.contains("direnv") {
        return true;
    }
    let is = |name: &str| shell.starts_with(name);
    if is("zsh") {
        starts(&[".z", ".config/zsh/"])
    } else if is("fish") {
        at.contains("/fish/")
    } else if is("nu") {
        at.contains("/nushell/")
    } else if is("elvish") {
        at.contains("/elvish/")
    } else if is("xonsh") {
        starts(&[".xonsh", ".config/xonsh/"])
    } else {
        // bash, and those that read a part of the same.
        starts(&[
            ".bash",
            ".profile",
            ".inputrc",
            ".config/bash_completion",
            ".local/share/bash-completion",
        ])
    }
}

/// Whether something of this place can matter here at all.
fn is_watched(place: &Place) -> bool {
    place.what == What::Shell
        || place.at.contains("direnv")
        || matches!(place.counts, Counts::NameOfProgram)
}

/// Whether a path is one that this place means, or a folder on the way to it.
fn is_on_the_way(place: &Place, path: &Path, is_folder: bool) -> bool {
    let name = path.file_name().unwrap_or_default().as_bytes();
    let mut parts = place.at.split('/').peekable();
    for part in path {
        match parts.next() {
            Some("**") => return is_folder || ends_with_one(name, place.ends),
            Some(pattern) if matches(pattern.as_bytes(), part.as_bytes()) => {}
            _ => return false,
        }
    }
    match parts.peek() {
        Some(_) => is_folder,
        None => !is_folder && ends_with_one(name, place.ends),
    }
}

#[derive(Default)]
struct Memory {
    /// What the owner has vouched for, or what this program has seen before anybody could change it.
    fine: HashMap<PathBuf, String>,
    /// The checksum for each stamp, so that nothing is read twice. None: nothing in it counts.
    prints: HashMap<PathBuf, (String, Option<String>)>,
    /// What each folder of the system has.
    programs: HashMap<PathBuf, BTreeSet<Vec<u8>>>,
    state: Option<State>,
    /// What the list was when it was read.
    read: String,
    folders: HashMap<i32, PathBuf>,
    gone: BTreeMap<PathBuf, u64>,
    lost: Option<u64>,
    /// Counts what has gone.
    number: u64,
}

pub struct Shells {
    home: PathBuf,
    /// Without one, everything happens with the rights of this process, as in a test.
    owner: Option<(u32, u32)>,
    system: System,
    store: Store,
    /// When this program has started, in the time of files.
    since: i128,
    kernel: OwnedFd,
    memory: Mutex<Memory>,
}

fn nanoseconds(clock: ClockId) -> i128 {
    let now = clock_gettime(clock);
    i128::from(now.tv_sec) * 1_000_000_000 + i128::from(now.tv_nsec)
}

impl Shells {
    pub fn new(
        home: PathBuf,
        owner: Option<(u32, u32)>,
        system: System,
        store: Store,
    ) -> io::Result<Shells> {
        let shells = Shells {
            home,
            owner,
            system,
            store,
            since: nanoseconds(ClockId::Realtime),
            kernel: inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?,
            memory: Mutex::default(),
        };
        shells.watch(&mut shells.memory());
        Ok(shells)
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Readable when something has gone or a folder has come. Call [`Shells::follow`] then.
    pub fn kernel(&self) -> BorrowedFd<'_> {
        self.kernel.as_fd()
    }

    /// Takes what the kernel has to say. Whoever asks for changes does that first, so nothing is late.
    pub fn follow(&self) {
        self.hear(&mut self.memory());
    }

    /// Watches every folder on the way to a place that is there now. The kernel does nothing for one that it watches already.
    fn watch(&self, memory: &mut Memory) {
        let mut folders = BTreeSet::from([PathBuf::new()]);
        for place in PLACES.iter().filter(|place| is_watched(place)) {
            let mut folder = PathBuf::new();
            let mut parts = place.at.split('/').peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_some() {
                    folder.push(part);
                    folders.insert(folder.clone());
                } else if part == "**" {
                    let below = fs::read_dir(self.home.join(&folder)).into_iter().flatten();
                    let below = below.flatten().filter(|entry| entry.path().is_dir());
                    folders.extend(below.take(100).map(|entry| folder.join(entry.file_name())));
                }
            }
        }
        let what = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::ONLYDIR;
        for folder in folders {
            let Ok(number) = inotify::add_watch(&self.kernel, self.home.join(&folder), what) else {
                continue;
            };
            if memory.folders.get(&number) == Some(&folder) {
                continue;
            }
            // Another folder is there now, for example because this one is kept since a moment ago.
            let old = memory.folders.iter().find(|(_, path)| **path == folder);
            if let Some(old) = old.map(|(number, _)| *number) {
                memory.folders.remove(&old);
                let _ = inotify::remove_watch(&self.kernel, old);
            }
            memory.folders.insert(number, folder);
        }
    }

    fn hear(&self, memory: &mut Memory) {
        let mut buffer = [MaybeUninit::uninit(); 16 << 10];
        let mut reader = inotify::Reader::new(&self.kernel, &mut buffer);
        let mut has_new = false;
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => break,
                Err(error) => {
                    tracing::warn!("Nobody notices any more what goes: {error}");
                    break;
                }
            };
            let what = event.events();
            memory.number += 1;
            if what.contains(ReadFlags::QUEUE_OVERFLOW) {
                memory.lost = Some(memory.number);
                has_new = true;
                continue;
            }
            if what.contains(ReadFlags::IGNORED) {
                memory.folders.remove(&event.wd());
                continue;
            }
            let (Some(name), Some(folder)) = (event.file_name(), memory.folders.get(&event.wd()))
            else {
                continue;
            };
            let path = folder.join(OsStr::from_bytes(name.to_bytes()));
            let is_folder = what.contains(ReadFlags::ISDIR);
            let mut all = PLACES.iter().filter(|place| is_watched(place));
            // A link can lead to a folder, too.
            if !all.any(|place| {
                is_on_the_way(place, &path, is_folder) || is_on_the_way(place, &path, true)
            }) {
                continue;
            }
            if what.intersects(ReadFlags::DELETE | ReadFlags::MOVED_FROM) {
                if memory.gone.len() < MOST_GONE {
                    memory.gone.insert(path, memory.number);
                } else {
                    memory.lost = Some(memory.number);
                }
            } else {
                has_new = true;
            }
        }
        if has_new {
            self.watch(memory);
        }
    }

    /// The list, as it is now. None if nobody looks after it.
    fn read_list(&self, memory: &mut Memory) {
        let now = self.store.stamp();
        if memory.read != now || now.is_empty() {
            memory.state = self.store.peek();
            memory.read = now;
        }
    }

    /// What has changed for this command. Empty if the owner has really typed it, as far as anybody can tell. This opens files, so don't
    /// call it where others wait.
    pub fn changed(&self, typed: &Typed) -> Vec<Change> {
        let mut memory = self.memory();
        self.hear(&mut memory);
        self.watch(&mut memory);
        self.read_list(&mut memory);
        let memory = &mut *memory;
        // Root opens nothing in a home folder. The rights of a thread are its own, and this one ends right after it.
        let looked = std::thread::scope(|scope| {
            let look = move || {
                self.owner.map(become_somebody).transpose()?;
                Ok::<_, io::Error>(self.look(typed, memory))
            };
            let thread = std::thread::Builder::new().name("look".into());
            let thread = thread.spawn_scoped(scope, look)?;
            let looked = thread.join();
            looked.unwrap_or_else(|_| Err(io::Error::other("It has ended early.")))
        });
        looked.unwrap_or_else(|error| {
            tracing::error!("Nobody can look at the files of a shell: {error}");
            vec![Change::unknown()]
        })
    }

    fn look(&self, typed: &Typed, memory: &mut Memory) -> Vec<Change> {
        let mut eye = Eye {
            shells: self,
            memory,
            // The start of a process is in hundredths of a second, and the clock of files isn't that exact either.
            started: nanoseconds(ClockId::Realtime) - nanoseconds(ClockId::Boottime) - 10_000_000,
            found: BTreeMap::new(),
        };
        eye.see_files(typed);
        eye.see_scripts(typed);
        eye.see_programs(typed);
        eye.see_what_is_gone(typed);
        let mut found: Vec<Change> = eye.found.into_values().collect();
        found.extend(self.variables(typed, memory));
        if let Some(number) = memory.lost {
            found.push(Change {
                kind: Kind::Lost,
                number,
                ..Change::unknown()
            });
        }
        found
    }

    /// Those with which the first shell has started. All others have theirs from that one, and it is looked at, too.
    fn variables(&self, typed: &Typed, memory: &Memory) -> Vec<Change> {
        let changes = typed.first.iter().filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            let is_list = LISTS.contains(&name);
            let loads = is_list
                || COMMANDS.contains(&name)
                || name.starts_with("BASH_FUNC_")
                || name == "HOME";
            if !loads || value.is_empty() || typed.session.contains(line) {
                return None;
            }
            let parts = || {
                value
                    .split([':', ' '])
                    .filter(|part| !part.is_empty())
                    .map(Path::new)
            };
            let is_harmless = match name {
                "HOME" => Path::new(value) == self.home,
                _ => is_list && parts().all(|part| self.belongs_to_root(part)),
            };
            let path = PathBuf::from(format!("${name}"));
            let is_vouched = memory.fine.get(&path).is_some_and(|known| known == value);
            (!is_harmless && !is_vouched).then(|| Change {
                kind: Kind::Variable,
                name: clean(name.trim_end_matches("%%"), 40),
                path,
                stamp: value.to_owned(),
                ..Change::unknown()
            })
        });
        changes.collect()
    }

    /// Whether only root can change what is there. Whatever is in the home folder can lead somewhere else tomorrow.
    fn belongs_to_root(&self, path: &Path) -> bool {
        let is_roots = |about: fs::Metadata| about.uid() == 0 && about.mode() & 0o002 == 0;
        path.is_absolute()
            && !path.starts_with(&self.home)
            && fs::metadata(path).is_ok_and(is_roots)
    }

    /// Where files of this place are for this command. Programs look somewhere else if a variable says so.
    fn folders<'a>(&self, at: &'a str, typed: &Typed) -> Vec<(PathBuf, &'a str)> {
        let mut folders = vec![(PathBuf::new(), at)];
        for (name, usual) in [
            ("XDG_CONFIG_HOME", ".config/"),
            ("XDG_DATA_HOME", ".local/share/"),
            ("ZDOTDIR", ""),
        ] {
            let Some(rest) = at.strip_prefix(usual) else {
                continue;
            };
            if usual.is_empty() && !at.starts_with(".z") {
                continue;
            }
            for value in values(&typed.first, name).chain(values(&typed.now, name)) {
                let folder = Path::new(value);
                let folder = folder.strip_prefix(&self.home).unwrap_or(folder);
                let known = (folder.to_owned(), rest);
                if !value.is_empty() && folder != Path::new(usual) && !folders.contains(&known) {
                    folders.push(known);
                }
            }
        }
        folders
    }

    /// The owner says that these were them. From now on, they are known, until something changes again. Returns what the list should have, too,
    /// so that this counts tomorrow as well.
    pub fn vouch(&self, changes: &[Change]) -> Vec<Vouched> {
        let mut memory = self.memory();
        if memory.fine.len() > MOST_KNOWN {
            memory.fine.clear();
        }
        let mut all = Vec::new();
        for change in changes {
            match change.kind {
                Kind::Unknown => {}
                Kind::Lost => {
                    if memory.lost.is_some_and(|number| number <= change.number) {
                        memory.lost = None;
                    }
                }
                Kind::Variable | Kind::File => {
                    if !change.stamp.is_empty() {
                        memory
                            .fine
                            .insert(change.path.clone(), change.stamp.clone());
                    }
                    let gone = memory.gone.get(&change.path);
                    if gone.is_some_and(|number| *number <= change.number) {
                        memory.gone.remove(&change.path);
                    }
                    all.extend(change.print.clone().map(|print| Vouched {
                        path: Below::of(&change.path),
                        print,
                    }));
                }
            }
        }
        all
    }
}

/// All values of a variable. There can be several, and not every program takes the same one.
fn values<'a>(lines: &'a [String], name: &str) -> impl Iterator<Item = &'a str> {
    let of = move |line: &'a String| line.split_once('=').filter(|(own, _)| *own == name);
    lines.iter().filter_map(of).map(|(_, value)| value)
}

/// From here on, this thread gets only at those files that this user can get at.
fn become_somebody((user, group): (u32, u32)) -> io::Result<()> {
    // SAFETY: These calls only set something about this thread. Each returns what was there before.
    let now = unsafe {
        libc::setfsgid(group);
        libc::setfsuid(user);
        (libc::setfsgid(u32::MAX), libc::setfsuid(u32::MAX))
    };
    match now == (group as i32, user as i32) {
        true => Ok(()),
        false => Err(io::Error::other("The rights of the owner can't be taken.")),
    }
}

struct Eye<'a> {
    shells: &'a Shells,
    memory: &'a mut Memory,
    /// When the computer has started, in the time of files.
    started: i128,
    found: BTreeMap<PathBuf, Change>,
}

impl Eye<'_> {
    /// The first of the shells that read this, because the others are younger.
    fn first(typed: &Typed, at: &str) -> Option<Duration> {
        let readers = typed.shells.iter().filter(|(name, _)| reads(name, at));
        readers.map(|(_, since)| *since).min()
    }

    fn see_files(&mut self, typed: &Typed) {
        for place in PLACES {
            let Some(first) = Self::first(typed, place.at) else {
                continue;
            };
            for (folder, rest) in self.shells.folders(place.at, typed) {
                match look::files(&self.shells.home, &folder, rest, place) {
                    Ok(files) => {
                        for path in files {
                            self.see(place, &path, first);
                        }
                    }
                    // Nobody has written that many, but direnv keeps all of them.
                    Err(folder) => {
                        let stamp = look::stamp(&self.shells.home.join(&folder));
                        let stamp = stamp.unwrap_or_default().0;
                        if self.memory.fine.get(&folder) != Some(&stamp) {
                            self.note(&folder, stamp, None, 0);
                        }
                    }
                }
            }
        }
    }

    /// Scripts that one of these files names, such as `~/.cargo/env`.
    fn see_scripts(&mut self, typed: &Typed) {
        let Some(state) = &self.memory.state else {
            return;
        };
        let scripts = state.allowed.iter().filter_map(|one| {
            let first = Self::first(typed, one.because.as_ref()?.as_str())?;
            (one.what == What::Script).then_some((one.path.path()?, first))
        });
        for (path, first) in scripts.collect::<Vec<_>>() {
            self.see(&SCRIPT, &path, first);
        }
    }

    fn see_programs(&mut self, typed: &Typed) {
        for line in values(&typed.first, "PATH").chain(values(&typed.now, "PATH")) {
            let mut passed: Vec<PathBuf> = Vec::new();
            for folder in line.split(':') {
                let folder = typed.folder.join(folder);
                if self.shells.system.programs.contains(&folder) {
                    // Whatever comes after this one takes nobody's place.
                    if folder.ends_with("sw/bin") {
                        break;
                    }
                    passed.push(folder);
                } else if !self.shells.belongs_to_root(&folder) {
                    self.see_folder(&folder, &passed, typed.began);
                }
            }
        }
    }

    fn see_folder(&mut self, folder: &Path, passed: &[PathBuf], began: Duration) {
        let home = &self.shells.home;
        let profile = |own: &&&str| folder.starts_with(home.join(**own));
        if let Some(own) = NIX_PROFILES.iter().find(profile) {
            let place = PLACES.iter().find(|place| place.at == *own);
            if let Some(place) = place {
                self.see(place, Path::new(own), began);
            }
            return;
        }
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        for name in entries.map(|entry| entry.file_name()).take(10_000) {
            if self.is_of_the_system(name.as_bytes(), passed) {
                let path = folder.join(name);
                let path = path.strip_prefix(home).unwrap_or(&path).to_owned();
                self.see(&PROGRAM, &path, began);
            }
        }
    }

    /// Whether the system has a program of this name, and none in a folder that comes earlier.
    fn is_of_the_system(&mut self, name: &[u8], passed: &[PathBuf]) -> bool {
        let known = &mut self.memory.programs;
        let mut has = |folder: &PathBuf| {
            // Each system is another folder.
            let real = fs::canonicalize(folder).unwrap_or_default();
            let names = known
                .entry(real)
                .or_insert_with_key(|real| look::names(std::slice::from_ref(real), 0));
            names.contains(name)
        };
        let mut all = self.shells.system.programs.iter();
        !passed.iter().any(&mut has) && all.any(has)
    }

    fn see_what_is_gone(&mut self, typed: &Typed) {
        let gone: Vec<(PathBuf, u64)> = self
            .memory
            .gone
            .iter()
            .map(|(path, number)| (path.clone(), *number))
            .collect();
        for (path, number) in gone {
            let mut places = PLACES.iter().filter(|place| {
                is_on_the_way(place, &path, false) || is_on_the_way(place, &path, true)
            });
            let matters = places.any(|place| match place.counts {
                // A folder of programs, or one of them.
                Counts::NameOfProgram => {
                    let name = path.file_name().unwrap_or_default().as_bytes();
                    is_on_the_way(place, &path, true) || self.is_of_the_system(name, &[])
                }
                _ => Self::first(typed, place.at).is_some(),
            });
            if matters {
                self.note(&path, String::new(), None, number);
            }
        }
    }

    /// Looks at one file that was read or run at this time. `path` is below the home folder, or a whole one.
    fn see(&mut self, place: &Place, path: &Path, at: Duration) {
        let full = self.shells.home.join(path);
        let Some((stamp, changed)) = look::stamp(&full) else {
            return;
        };
        // fish writes this file all the time, and what counts in it stays the same.
        let is_late = changed > self.started + at.as_nanos() as i128
            && !matches!(place.counts, Counts::Lines(_));
        if self.memory.fine.get(path) == Some(&stamp) {
            return;
        }
        let below = Below::of(path);
        let Some(state) = &self.memory.state else {
            if changed > self.shells.since {
                self.note(path, stamp, None, 0);
            }
            return;
        };
        let known = state.allowed(&below, None);
        if known.is_some_and(|known| known.stamp == stamp) {
            return;
        }
        let prints = known.map(|known| known.prints.clone()).unwrap_or_default();
        let print = self.print(place, path, &stamp);
        let is_known = print.as_ref().is_none_or(|print| prints.contains(print));
        if is_late || !is_known {
            self.note(path, stamp, print, 0);
        }
    }

    /// As in the list. None if nothing in it counts, such as a file with nothing but comments.
    fn print(&mut self, place: &Place, path: &Path, stamp: &str) -> Option<String> {
        if let Some((known, print)) = self.memory.prints.get(path)
            && known == stamp
        {
            return print.clone();
        }
        let system = &self.shells.system;
        let (programs, apps) = match place.counts {
            Counts::NameOfProgram => {
                let name = path.file_name().unwrap_or_default().as_bytes();
                (BTreeSet::from([name.to_vec()]), BTreeSet::new())
            }
            Counts::NixProfile => (
                look::names(&system.programs, 0),
                look::names(&system.apps, 4),
            ),
            _ => Default::default(),
        };
        let thing = look::one(&self.shells.home, system, (programs, apps), place, path);
        let print = thing.map(|thing| thing.print);
        if self.memory.prints.len() > MOST_KNOWN {
            self.memory.prints.clear();
        }
        let known = (stamp.to_owned(), print.clone());
        self.memory.prints.insert(path.to_owned(), known);
        print
    }

    fn note(&mut self, path: &Path, stamp: String, print: Option<String>, number: u64) {
        let full = self.shells.home.join(path);
        // This file only names the one that counts.
        let named = places::stays(&path.to_string_lossy()).then(|| match look::read(&full) {
            Some(look::Content::Whole(text)) => String::from_utf8(text).ok(),
            _ => None,
        });
        let shown = named.flatten().map_or(full, |text| text.trim().into());
        let name = match shown.strip_prefix(&self.shells.home) {
            Ok(path) => format!("~/{}", path.display()),
            Err(_) => shown.display().to_string(),
        };
        let change = self.found.entry(path.to_owned()).or_insert(Change {
            kind: Kind::File,
            name: clean(&name, 120),
            path: path.to_owned(),
            stamp,
            print,
            number,
        });
        change.number = change.number.max(number);
    }
}

#[cfg(test)]
mod tests;
