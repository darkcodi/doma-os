//! Finds the programs of a list in the store of Nix, and proves that they are what their names say.
//!
//! A name proves nothing: everybody can have Nix put a file into the store as `openssh-10.6p2/bin/ssh`. A folder is real if it came from a
//! cache that root trusts, if it is in a system that root has installed, or if the running system works out that the app is there. Everything
//! that a real folder needs is real as well. A folder in the store never changes, so this is written down.

mod installed;

use super::nix::{Info, Nix};
use super::places::FileId;
use doma_guard::files::{InStore, Program};
use rustix::fs::{Mode, OFlags, open};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// More folders with code than any computer has for these programs.
const MOST: usize = 40_000;
/// No package has more files, and none is deeper.
const MOST_FILES: usize = 200_000;
const DEEPEST: usize = 24;

/// What has been proven. A folder that was deleted and made anew is another one.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Memory {
    /// Folders by their names, each with its number on the drive and when it was made.
    real: BTreeMap<String, (u64, i64)>,
    /// What each folder with a program on a list needs.
    needs: BTreeMap<String, Vec<String>>,
    /// What else a program can load on this computer: a driver for the graphics card, or a part that shows letters of another language. By the
    /// system or the set of apps that it is in.
    around: BTreeMap<String, Vec<String>>,
    /// Those that couldn't be proven with these systems.
    not: BTreeSet<String>,
    sources: Vec<PathBuf>,
    #[serde(skip)]
    is_new: bool,
}

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    pub programs: BTreeSet<Program>,
    /// Programs of Doma, by their package and their file.
    pub own: BTreeSet<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Where the programs of each line are. All of them are real.
    pub programs: BTreeMap<Program, BTreeSet<PathBuf>>,
    pub own: BTreeSet<PathBuf>,
    /// Folders with code that belongs to them.
    pub code: BTreeSet<PathBuf>,
    /// Whether all that are there were looked at.
    pub is_whole: bool,
    /// Nix hasn't answered, so something can be missing.
    pub is_unsure: bool,
}

/// What is known about some folders.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Proven {
    /// Those that are real.
    pub real: BTreeSet<String>,
    /// Nix hasn't answered, so one of the others can be real as well.
    pub is_unsure: bool,
}

pub struct Store {
    /// `/nix/store`, but for tests.
    folder: PathBuf,
    file: PathBuf,
    nix: Box<dyn Nix>,
    memory: Mutex<Memory>,
    /// Nix hasn't answered since the last look.
    is_silent: AtomicBool,
}

/// A folder in the store by its name, taken apart.
fn apart(name: &str, file: &str) -> Option<InStore> {
    InStore::of(&Path::new("/nix/store").join(name).join(file))
}

impl Store {
    /// `file` is where it writes down what is proven.
    pub fn new(folder: PathBuf, file: PathBuf, nix: Box<dyn Nix>) -> Store {
        let memory = fs::read(&file).ok();
        let memory = memory.and_then(|text| serde_json::from_slice(&text).ok());
        Store {
            folder,
            file,
            nix,
            memory: Mutex::new(memory.unwrap_or_default()),
            is_silent: AtomicBool::new(false),
        }
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` if Nix hasn't answered. That proves nothing about anybody.
    fn heard<T>(&self, answer: std::io::Result<T>) -> Option<T> {
        answer
            .inspect_err(|error| {
                tracing::warn!("Nix doesn't say where programs are from: {error}");
                self.is_silent.store(true, Ordering::Relaxed);
            })
            .ok()
    }

    fn info(&self, folders: &[String], all: bool) -> BTreeMap<String, Info> {
        self.heard(self.nix.info(folders, all)).unwrap_or_default()
    }

    fn id(&self, name: &str) -> Option<(u64, i64)> {
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let held = open(self.folder.join(name), flags, Mode::empty()).ok()?;
        let FileId(_, number, since) = FileId::of(held.as_fd())?;
        Some((number, since))
    }

    /// A new system or a new set of apps is there, so what couldn't be proven before may be now.
    pub fn look_again(&self) {
        self.memory().not.clear();
    }

    /// Whether this was proven before. Asks nobody.
    pub fn is_proven(&self, name: &str) -> bool {
        !self.known(&BTreeSet::from([name.to_owned()])).is_empty()
    }

    /// Whether all of these are real, and writes down what is new. Asks Nix only about those that weren't proven before.
    pub fn are_real(&self, folders: &BTreeSet<String>) -> bool {
        if self.known(folders).len() == folders.len() {
            return true;
        }
        self.look_at_sources();
        let real = self.prove(folders).real;
        self.tidy_up(false);
        folders.is_subset(&real)
    }

    /// What couldn't be proven with other systems may be now.
    fn look_at_sources(&self) {
        let sources = self.nix.sources();
        let mut memory = self.memory();
        if memory.sources != sources {
            memory.not.clear();
            memory.sources = sources;
            memory.is_new = true;
        }
    }

    /// Those of these folders that are real. Asks Nix about new ones, which takes a moment.
    pub fn prove(&self, folders: &BTreeSet<String>) -> Proven {
        let mut real = BTreeSet::new();
        let mut open: Vec<String> = Vec::new();
        for name in folders {
            let Some(id) = self.id(name) else {
                continue;
            };
            let memory = self.memory();
            match memory.real.get(name) {
                Some(known) if *known == id => _ = real.insert(name.clone()),
                _ if memory.not.contains(name) => {}
                _ => open.push(name.clone()),
            }
        }
        if open.is_empty() {
            return Proven {
                real,
                is_unsure: false,
            };
        }
        let Some(known) = self.heard(self.nix.info(&open, false)) else {
            return Proven {
                real,
                is_unsure: true,
            };
        };
        // What Nix doesn't know isn't finished yet.
        open.retain(|name| known.contains_key(name));
        let mut proven: BTreeSet<String> = BTreeSet::new();
        let mut rest: BTreeSet<String> = BTreeSet::new();
        for name in open {
            let is_real = known.get(&name).is_some_and(|info| info.is_from_a_cache());
            if is_real { &mut proven } else { &mut rest }.insert(name);
        }
        let mut is_sure = true;
        if !rest.is_empty() {
            // They have most of it in common, so all of them together take hardly longer than one.
            let all = self.heard(self.nix.everything_in(&self.nix.systems()));
            is_sure = all.is_some();
            let all = all.unwrap_or_default();
            let (inside, others) = rest.into_iter().partition(|name| all.contains(name));
            rest = others;
            proven.extend::<BTreeSet<String>>(inside);
        }
        if !rest.is_empty() {
            is_sure &= self.work_out(&mut proven, &mut rest);
        }
        let mut memory = self.memory();
        for name in proven {
            if let Some(id) = self.id(&name) {
                memory.real.insert(name.clone(), id);
                memory.is_new = true;
                real.insert(name);
            }
        }
        let is_unsure = !rest.is_empty() && !is_sure;
        // It would count until there is a new system, so an answer that never came mustn't be taken for a no.
        if is_sure {
            memory.is_new |= !rest.is_empty();
            memory.not.extend(rest);
        }
        Proven { real, is_unsure }
    }

    /// The few apps that are built here, such as those that aren't free. The owner's list says which app it could be, and the system says where
    /// that app is. `false` if it hasn't said so for one of them.
    fn work_out(&self, proven: &mut BTreeSet<String>, rest: &mut BTreeSet<String>) -> bool {
        let mut is_sure = true;
        for (app, outputs) in self.nix.apps() {
            if rest.is_empty() {
                break;
            }
            let packages: BTreeSet<String> = rest
                .iter()
                .filter_map(|name| Some(apart(name, "x")?.package))
                .collect();
            let is_it = |name: &String| {
                rest.contains(name)
                    || apart(name, "x").is_some_and(|found| packages.contains(&found.package))
            };
            if !outputs.iter().any(is_it) {
                continue;
            }
            let Some(real) = self.heard(self.nix.works_out(&app)) else {
                is_sure = false;
                continue;
            };
            let real: Vec<String> = real
                .into_iter()
                .filter(|name| self.id(name).is_some())
                .collect();
            if real.is_empty() {
                continue;
            }
            // A wrapper needs the program itself, which was built here, too.
            let all = self.info(&real, true);
            let (inside, others) = std::mem::take(rest)
                .into_iter()
                .partition(|name| all.contains_key(name));
            *rest = others;
            proven.extend::<BTreeSet<String>>(inside);
        }
        is_sure
    }

    /// Finds everything that is wanted. With `new`, only among these and what is known already, and with none of them, nobody asks Nix: that is
    /// for the start, when somebody waits. Without `new`, among all there are.
    pub fn search(&self, wanted: &Wanted, new: Option<&[String]>) -> Found {
        self.look(wanted, new, true)
    }

    /// Only the programs and what they need themselves, for the first time on a computer. The rest can come later.
    pub fn search_first(&self, wanted: &Wanted) -> Found {
        self.look(wanted, None, false)
    }

    fn look(&self, wanted: &Wanted, new: Option<&[String]>, libraries: bool) -> Found {
        self.is_silent.store(false, Ordering::Relaxed);
        if !new.is_some_and(<[String]>::is_empty) {
            self.look_at_sources();
        }
        let names: BTreeSet<String> = match new {
            Some(new) => {
                let memory = self.memory();
                memory.real.keys().chain(new).cloned().collect()
            }
            None => fs::read_dir(&self.folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| {
                    ![".drv", ".lock", ".chroot", ".check"]
                        .iter()
                        .any(|end| name.ends_with(end))
                })
                .collect(),
        };
        let mut by_package: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in names {
            if let Some(found) = apart(&name, "x") {
                by_package.entry(found.package).or_default().push(name);
            }
        }
        let only_known = new.is_some_and(<[String]>::is_empty);
        let prove = |folders: &BTreeSet<String>| match only_known {
            true => self.known(folders),
            false => self.prove(folders).real,
        };

        let mut folders: BTreeSet<String> = BTreeSet::new();
        for (package, names) in &by_package {
            let is_own = wanted.own.iter().any(|(own, _)| own == package);
            if is_own || wanted.programs.iter().any(|one| one.fits_package(package)) {
                folders.extend(names.iter().cloned());
            }
        }
        let folders = prove(&folders);
        let mut found = Found {
            is_whole: new.is_none() && libraries,
            ..Found::default()
        };
        let mut with_programs: BTreeSet<String> = BTreeSet::new();
        for name in &folders {
            for program in &wanted.programs {
                let files = self.files(name, program);
                if !files.is_empty() {
                    with_programs.insert(name.clone());
                    found
                        .programs
                        .entry(program.clone())
                        .or_default()
                        .extend(files);
                }
            }
            for (package, file) in &wanted.own {
                let path = self.folder.join(name).join(file);
                let is_it = apart(name, "x").is_some_and(|found| found.package == *package);
                if is_it && is_a_program(&path) {
                    with_programs.insert(name.clone());
                    found.own.insert(path);
                }
            }
        }
        let needs = self.needs_of(&with_programs, only_known);
        // A project can bring a library of its own that is just as real, such as another version of openssl. It has to be known before
        // somebody loads it, because a key is opened a moment later.
        let packages: BTreeSet<String> = needs
            .iter()
            .filter_map(|name| Some(apart(name, "x")?.package))
            .collect();
        let others = packages
            .iter()
            .filter(|_| libraries)
            .filter_map(|package| by_package.get(package));
        let others: BTreeSet<String> = others
            .flatten()
            .filter(|name| !needs.contains(*name))
            .cloned()
            .collect();
        let others = prove(&others);
        let mut all: BTreeSet<String> = needs.into_iter().chain(others).collect();
        if libraries {
            all.extend(self.around(only_known));
        }
        let all = all.into_iter();
        found.code = all.take(MOST).map(|name| self.folder.join(name)).collect();
        found.is_unsure = self.is_silent.load(Ordering::Relaxed);
        if !only_known {
            self.tidy_up(new.is_none() && libraries);
        }
        found
    }

    /// Everything in the running systems, and what is proven of the owner's apps. A program on the list that loads something of these while it
    /// runs would open nothing for a moment otherwise.
    fn around(&self, only_known: bool) -> BTreeSet<String> {
        let name = |path: PathBuf| path.file_name()?.to_str().map(String::from);
        let sources = self.nix.sources();
        let own = self.nix.own_apps();
        let is_system = |one: &PathBuf| Some(one) != own.as_ref();
        let systems: Vec<PathBuf> = sources.into_iter().filter(is_system).take(2).collect();
        let roots: Vec<(String, bool)> = systems
            .into_iter()
            .map(|system| (system, true))
            .chain(own.map(|own| (own, false)))
            .filter_map(|(path, is_system)| Some((name(path)?, is_system)))
            .collect();
        let new: Vec<&(String, bool)> = {
            let memory = self.memory();
            let new = roots
                .iter()
                .filter(|(root, _)| !memory.around.contains_key(root));
            new.collect()
        };
        for (root, is_system) in new.into_iter().filter(|_| !only_known) {
            let all = self.info(std::slice::from_ref(root), true);
            if all.is_empty() {
                continue;
            }
            // Root has installed a system as a whole. Each app is proven by itself.
            let real = all
                .into_iter()
                .filter(|(_, info)| *is_system || info.is_from_a_cache());
            let real: Vec<String> = real.map(|(name, _)| name).collect();
            let ids: Vec<(String, (u64, i64))> = real
                .iter()
                .filter_map(|name| Some((name.clone(), self.id(name)?)))
                .collect();
            let mut memory = self.memory();
            memory.real.extend(ids);
            memory.around.insert(root.clone(), real);
            memory.is_new = true;
        }
        let mut memory = self.memory();
        if !only_known {
            let before = memory.around.len();
            memory
                .around
                .retain(|root, _| roots.iter().any(|(one, _)| one == root));
            memory.is_new |= memory.around.len() != before;
        }
        memory.around.values().flatten().cloned().collect()
    }

    fn known(&self, folders: &BTreeSet<String>) -> BTreeSet<String> {
        let memory = self.memory();
        let is_known = |name: &&String| {
            let known = memory.real.get(*name);
            known.is_some() && self.id(name).as_ref() == known
        };
        folders.iter().filter(is_known).cloned().collect()
    }

    /// Everything that these need, with themselves.
    fn needs_of(&self, folders: &BTreeSet<String>, only_known: bool) -> BTreeSet<String> {
        let new: Vec<String> = {
            let memory = self.memory();
            let new = folders
                .iter()
                .filter(|name| !memory.needs.contains_key(*name));
            new.cloned().collect()
        };
        if !new.is_empty() && !only_known {
            let all = self.info(&new, true);
            for name in new {
                let mut needs: BTreeSet<String> = BTreeSet::new();
                let mut open = vec![name.clone()];
                while let Some(one) = open.pop() {
                    if let Some(info) = all.get(&one)
                        && needs.insert(one)
                    {
                        open.extend(info.needs());
                    }
                }
                let ids: Vec<(String, (u64, i64))> = needs
                    .iter()
                    .filter_map(|name| Some((name.clone(), self.id(name)?)))
                    .collect();
                let mut memory = self.memory();
                memory.real.extend(ids);
                memory.needs.insert(name, needs.into_iter().collect());
                memory.is_new = true;
            }
        }
        let memory = self.memory();
        let needs = folders.iter().filter_map(|name| memory.needs.get(name));
        needs.flatten().chain(folders).cloned().collect()
    }

    /// Where something of `/nix/store` is, which is somewhere else in tests.
    pub fn at(&self, path: &Path) -> PathBuf {
        match path.strip_prefix("/nix/store") {
            Ok(rest) => self.folder.join(rest),
            Err(_) => path.into(),
        }
    }

    /// The other way round.
    pub fn named(&self, path: &Path) -> PathBuf {
        let folder = self.folder.canonicalize();
        let folder = folder.as_deref().unwrap_or(&self.folder);
        match path.strip_prefix(folder) {
            Ok(rest) => Path::new("/nix/store").join(rest),
            Err(_) => path.into(),
        }
    }

    /// The programs that a line means right now, in the whole store.
    pub fn means(&self, program: &Program) -> Vec<PathBuf> {
        let names = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let names = names.filter_map(|entry| entry.file_name().into_string().ok());
        let is_one = |name: &String| {
            apart(name, "x").is_some_and(|found| program.fits_package(&found.package))
        };
        let real = self.prove(&names.filter(is_one).collect()).real;
        let files = real.iter().flat_map(|name| self.files(name, program));
        files.collect()
    }

    /// The programs in a folder that a line of a list means.
    fn files(&self, name: &str, program: &Program) -> Vec<PathBuf> {
        let Program::Package { file, .. } = program else {
            return Vec::new();
        };
        let is_package = apart(name, "x").is_some_and(|found| program.fits_package(&found.package));
        if !is_package {
            return Vec::new();
        }
        let root = self.folder.join(name);
        let mut found = Vec::new();
        let mut left = MOST_FILES;
        let parts: Vec<&str> = file.split('/').collect();
        let every = file == "*";
        let mut open = vec![(PathBuf::new(), 0)];
        while let Some((folder, deep)) = open.pop() {
            for entry in fs::read_dir(root.join(&folder))
                .into_iter()
                .flatten()
                .flatten()
            {
                left = left.saturating_sub(1);
                if left == 0 {
                    return found;
                }
                let way = folder.join(entry.file_name());
                let Ok(sort) = entry.file_type() else {
                    continue;
                };
                let is_last = every || deep + 1 == parts.len();
                if sort.is_dir() {
                    let part = way.file_name().and_then(|part| part.to_str());
                    let fits = part.is_some_and(|part| {
                        every || (!is_last && Program::part_fits(parts[deep], part))
                    });
                    if fits && deep < DEEPEST {
                        open.push((way, deep + 1));
                    }
                    continue;
                }
                let fits = is_last
                    && sort.is_file()
                    && way
                        .to_str()
                        .and_then(|way| apart(name, way))
                        .is_some_and(|file| program.fits(&file));
                let path = root.join(&way);
                if fits
                    && if every {
                        is_started(&path)
                    } else {
                        is_a_program(&path)
                    }
                {
                    found.push(path);
                }
            }
        }
        found
    }

    /// Writes down what is new, and forgets what is gone.
    fn tidy_up(&self, all: bool) {
        let mut memory = self.memory();
        if all {
            let gone: Vec<String> = memory
                .real
                .keys()
                .filter(|name| self.id(name).is_none())
                .cloned()
                .collect();
            for name in gone {
                memory.real.remove(&name);
                memory.needs.remove(&name);
                memory.is_new = true;
            }
        }
        if !std::mem::take(&mut memory.is_new) {
            return;
        }
        let written = serde_json::to_vec(&*memory).map_err(std::io::Error::other);
        if let Err(error) = written.and_then(|text| super::keep::write(&self.file, &text)) {
            tracing::warn!("What is proven can't be written down: {error}");
        }
    }

    /// The names of the packages that something new in the store matters for.
    pub fn packages(&self) -> BTreeSet<String> {
        let memory = self.memory();
        let needs = memory.needs.values().flatten().chain(memory.needs.keys());
        needs
            .filter_map(|name| Some(apart(name, "x")?.package))
            .collect()
    }
}

/// How a file begins, if it is one that can run.
fn beginning(file: &Path) -> Option<Vec<u8>> {
    let about = fs::metadata(file).ok()?;
    if !about.is_file() || about.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let mut start = Vec::new();
    fs::File::open(file)
        .ok()?
        .take(4096)
        .read_to_end(&mut start)
        .ok()?;
    start.starts_with(b"\x7fELF").then_some(start)
}

/// A real program, and no script around one: what counts is what opens the file in the end.
fn is_a_program(file: &Path) -> bool {
    beginning(file).is_some()
}

/// Whether somebody can start it. A library looks nearly the same, but nothing says there who loads it.
fn is_started(file: &Path) -> bool {
    let Some(start) = beginning(file) else {
        return false;
    };
    executable(&start)
}

fn executable(start: &[u8]) -> bool {
    let number = |at: usize, long: usize| {
        let bytes = start.get(at..at.checked_add(long)?)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0_usize, |all, byte| all << 8 | usize::from(*byte)),
        )
    };
    // The table of the parts of the file: where it is, how long a line is, and how many there are.
    let (Some(sort), Some(table), Some(long), Some(many)) =
        (number(16, 2), number(32, 8), number(54, 2), number(56, 2))
    else {
        return false;
    };
    const FIXED: usize = 2;
    const NAMES_ITS_LOADER: usize = 3;
    sort == FIXED
        || (0..many.min(64)).any(|line| {
            table.checked_add(line * long).and_then(|at| number(at, 4)) == Some(NAMES_ITS_LOADER)
        })
}

#[cfg(test)]
#[path = "store_tests.rs"]
pub mod tests;
