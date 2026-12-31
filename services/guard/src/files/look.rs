//! What a program is called, whether it can be on a list, and which programs use a folder right now.

use super::Files;
use super::keep::Known;
use super::places::path_of;
use super::store::Found;
use doma_guard::clean;
use doma_guard::files::{InStore, Program, Seen};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const NOT_SAFE: &str = "Other programs can change this one, so it can only be allowed for a while.";
const BUILT_HERE: &str = "It was built on this computer, so Doma can't tell whether it is the real one. It can only be allowed for a while.";
const UNKNOWN: &str = "Doma doesn't find a program there.";
/// So many programs of the owner are looked at.
const MOST: usize = 5000;

/// The name and the icon of each line. Those that have none are in here, too.
pub fn names(found: &Found, wanted: &BTreeSet<Program>) -> BTreeMap<Program, Known> {
    let of = |program: &Program| {
        let files = found.programs.get(program);
        let file = files.and_then(|files| files.iter().next_back());
        let known = file.and_then(|file| app_of(file, program));
        let known = known.unwrap_or_else(|| Known {
            name: clean(program.short(), 60),
            ..Known::default()
        });
        (program.clone(), known)
    };
    wanted.iter().map(of).collect()
}

/// What the package of a program says about it, if that is an app.
fn app_of(file: &Path, program: &Program) -> Option<Known> {
    let folder: PathBuf = file.components().take(4).collect();
    let folder = folder.join("share/applications");
    let entries = fs::read_dir(folder).ok()?.flatten().take(200);
    let texts: Vec<String> = entries
        .filter(|entry| entry.path().extension().is_some_and(|end| end == "desktop"))
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .collect();
    let short = program.short().trim_end_matches('*').to_owned();
    let line = |text: &str, name: &str| {
        // The first part is about the app itself, and the others are about what else it can do.
        let mut lines = text
            .lines()
            .skip_while(|line| *line != "[Desktop Entry]")
            .skip(1);
        let lines = lines.by_ref().take_while(|line| !line.starts_with('['));
        let mut lines = lines.filter_map(|line| line.split_once('='));
        lines
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().to_owned())
    };
    let starts_it = |text: &&String| {
        let exec = line(text, "Exec").unwrap_or_default();
        let word = exec
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_matches('"');
        word.rsplit('/').next() == Some(&short)
    };
    let text = texts
        .iter()
        .find(starts_it)
        .or_else(|| texts.first().filter(|_| texts.len() == 1))?;
    Some(Known {
        name: clean(&line(text, "Name")?, 60),
        icon: line(text, "Icon")
            .map(|icon| clean(&icon, 200))
            .unwrap_or_default(),
        program: Some(program.clone()),
    })
}

fn seen(known: Option<Known>, program: Program) -> Seen {
    let known = known.unwrap_or_else(|| Known {
        name: clean(program.short(), 60),
        ..Known::default()
    });
    Seen {
        name: known.name,
        icon: known.icon,
        why_not: program.why_not().into(),
        careful: program.careful().into(),
        program: (!program.does_what_others_say()).then_some(program),
    }
}

/// So many wrappers can be around one program.
const WRAPPERS: usize = 6;

/// How a file begins, and what of it is of interest here.
fn beginning(file: &Path) -> Option<Vec<u8>> {
    let mut start = Vec::new();
    let read = fs::File::open(file).map(|file| file.take(1 << 20).read_to_end(&mut start));
    matches!(read, Ok(Ok(_))).then_some(start)
}

fn is_a_program(start: &[u8]) -> bool {
    start.starts_with(b"\x7fELF")
}

/// The first file of the store in a text.
fn store_path(text: &str) -> Option<PathBuf> {
    let from = text.find("/nix/store/")?;
    let is_over = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\0' | ';' | ')');
    let path = text[from..].split(is_over).next()?;
    InStore::of(path.as_ref()).map(|_| path.into())
}

/// What a wrapper of Nix starts: in a script, the last line says so, and a small program has it in a note for people. `None` if it isn't one.
fn wrapped(start: &[u8]) -> Option<PathBuf> {
    if is_a_program(start) {
        const NOTE: &[u8] = b"makeCWrapper '";
        let at = start.windows(NOTE.len()).position(|some| some == NOTE)? + NOTE.len();
        let rest = &start[at..start.len().min(at + 1000)];
        return store_path(&String::from_utf8_lossy(rest));
    }
    let text = String::from_utf8_lossy(start);
    let last = text.lines().rev().find(|line| !line.trim().is_empty())?;
    last.trim_start()
        .starts_with("exec ")
        .then(|| store_path(last))?
}

/// The language that a script is written in: `python` of `#!/nix/store/…-python3-3.13.9/bin/python3.13`.
fn language(start: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(start);
    let line = text.lines().next()?.strip_prefix("#!")?;
    let mut words = line.split_whitespace().map(|word| word.rsplit('/').next());
    let first = words.next()??;
    let name = match first {
        "env" => words.flatten().find(|word| !word.starts_with('-'))?,
        first => first,
    };
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    (!name.is_empty()).then(|| clean(name, 20))
}

impl Files {
    /// What somebody could put on a list. This waits for the disk and for Nix.
    pub(crate) fn seen(&self, asked: &str) -> Seen {
        if let Some(id) = asked.strip_prefix("app:") {
            let program = Program::from(asked);
            return match program {
                Program::App(_) => seen(None, program),
                _ => Seen {
                    name: clean(id, 60),
                    why_not: UNKNOWN.into(),
                    ..Seen::default()
                },
            };
        }
        let called = asked.rsplit('/').next().unwrap_or(asked);
        let not = |why: &str| Seen {
            name: clean(called, 60),
            why_not: why.into(),
            ..Seen::default()
        };
        let Ok(file) = fs::canonicalize(self.store.at(asked.as_ref())) else {
            return not(UNKNOWN);
        };
        if !fs::metadata(&file).is_ok_and(|about| about.is_file()) {
            return not(UNKNOWN);
        }
        let file = self.store.named(&file);
        let is_real = |file: &Path| {
            let folder = super::nix::name(file).map(|folder| BTreeSet::from([folder]));
            folder.is_some_and(|folder| !self.store.prove(&folder).real.is_empty())
        };
        let Some(found) = InStore::of(&file) else {
            return not(NOT_SAFE);
        };
        if !is_real(&file) {
            return not(BUILT_HERE);
        }
        let Some(start) = beginning(&self.store.at(&file)) else {
            return not(UNKNOWN);
        };
        let program = found.program();
        let whole = |package: &str| Program::Package {
            package: package.into(),
            file: "*".into(),
        };
        let known = app_of(&file, &program);
        let is_app = known.is_some();
        // In a room, Doma knows which app it is, whatever that runs in.
        let in_its_room = |why: &str| match is_app {
            true => seen(known.clone(), whole(&found.package)),
            false => Seen {
                name: clean(program.short(), 60),
                why_not: why.into(),
                ..Seen::default()
            },
        };
        let text = String::from_utf8_lossy(&start);
        let shared = ["electron", "gjs", "wine"].into_iter().find(|name| {
            let mut paths = text.split("/nix/store/").skip(1);
            paths.any(|path| {
                let word = path
                    .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                    .next();
                word.is_some_and(|word| word.rsplit('/').next() == Some(name))
            })
        });
        if let Some(name) = shared.filter(|_| !is_a_program(&start)) {
            let shared = Program::from(format!("{name}:bin/{name}").as_str());
            return in_its_room(shared.why_not());
        }
        // The kernel sees the program that runs in the end, which can be in another package.
        let (mut last, mut its) = (file.clone(), start);
        for _ in 0..WRAPPERS {
            let Some(next) = wrapped(&its) else {
                break;
            };
            let next = fs::canonicalize(self.store.at(&next)).ok();
            let Some(start) = next.as_deref().and_then(beginning) else {
                break;
            };
            last = next.map_or(last, |next| self.store.named(&next));
            its = start;
        }
        let Some(end) = InStore::of(&last) else {
            return not(NOT_SAFE);
        };
        if !is_real(&last) {
            return not(BUILT_HERE);
        }
        let line = if last == file && is_a_program(&its) {
            return seen(known, program);
        } else if is_a_program(&its) && end.program().does_what_others_say() {
            return in_its_room(end.program().why_not());
        } else if is_a_program(&its) && end.package == found.package && end.file == found.file {
            program.clone()
        } else if is_a_program(&its) {
            // Its helpers have the same rights.
            whole(&end.package)
        } else {
            whole(&found.package)
        };
        // A script of another kind, which can still start something of its own package.
        if self.store.means(&line).is_empty() {
            let language = language(&its).unwrap_or_else(|| "another program".into());
            return in_its_room(&format!(
                "It is a script that runs in {language}, and so do others that Doma can't tell apart. It can only be allowed for a while."
            ));
        }
        let name = Known {
            name: clean(program.short(), 60),
            ..Known::default()
        };
        seen(Some(known.unwrap_or(name)), line)
    }

    /// Who has something open in a folder. Only for the owner's own programs, because the others may open everything anyway.
    pub(crate) fn using(&self, folder: &Path) -> Vec<Seen> {
        use std::os::fd::AsFd;
        use std::os::unix::fs::MetadataExt;
        // Where it really is, which the names in `/proc` say as well.
        let flags = rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC;
        let held = rustix::fs::open(folder, flags, rustix::fs::Mode::empty()).ok();
        let Some(folder) = held.and_then(|held| path_of(held.as_fd())) else {
            return Vec::new();
        };
        let mut programs: BTreeSet<PathBuf> = BTreeSet::new();
        let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
        let processes = entries.filter(|entry| {
            let is_one = entry
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|byte| byte.is_ascii_digit());
            is_one
                && entry
                    .metadata()
                    .is_ok_and(|about| about.uid() == self.home.user)
        });
        for process in processes.take(MOST) {
            let files = fs::read_dir(process.path().join("fd"))
                .into_iter()
                .flatten()
                .flatten();
            let mut files = files.filter_map(|file| fs::read_link(file.path()).ok());
            let works_there = || {
                fs::read_link(process.path().join("cwd"))
                    .is_ok_and(|place| place.starts_with(&folder))
            };
            if (files.any(|file| file.starts_with(&folder)) || works_there())
                && let Ok(program) = fs::read_link(process.path().join("exe"))
            {
                programs.insert(program);
            }
        }
        let mut all: Vec<Seen> = Vec::new();
        for program in programs {
            let Some(text) = program.to_str() else {
                continue;
            };
            // Explorer may always, and has it open all the time.
            if text.ends_with("/doma-explorer") {
                continue;
            }
            let seen = self.seen(text);
            if seen.program.is_some() && !all.iter().any(|one| one.program == seen.program) {
                all.push(seen);
            }
        }
        all
    }
}
