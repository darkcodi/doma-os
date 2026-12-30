//! Where the program of an app is, and that of a window. For **Open in Explorer** and for the properties of an app.
//!
//! A path from here is one where this program was found, behind all links. Everything else is a reason in words, because a wrong
//! path is worse than none:
//!
//! - **An entry in the Start menu can say anything.** What it starts is looked for, also inside of what came from Flathub or as a file,
//!   where the app has another view of the disk.
//! - **A window can say that it belongs to any app.** So the kernel is asked what its process runs.

use crate::installed::{Places, Starts};
use crate::model::apps::Catalog;
use doma_toolkit::file_address;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::ErrorKind;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub const STORE: &str = "/nix/store";

/// As many links as the kernel follows, so that a circle ends.
const MOST_LINKS: usize = 40;

/// They have a window, and what shows in it comes from somebody else: from apps that speak X11, and from a room.
const BETWEEN: [&str; 3] = ["xwayland-satellite", "doma-app-proxy", "crosvm"];

/// Why nobody can say where a program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// Nothing in the Start menu belongs to the app.
    NoEntry,
    /// Its entry names no program.
    NoCommand,
    /// What its entry names isn't there.
    Missing,
    Ended,
    OfSomebodyElse,
    Deleted,
    /// Only the program itself sees its file.
    Elsewhere,
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unknown::NoEntry => {
                "Nothing in the Start menu belongs to this app, so Doma doesn't know where its program is."
            }
            Unknown::NoCommand => {
                "The entry in the Start menu doesn't say which program it starts."
            }
            Unknown::Missing => "The program isn't where the entry in the Start menu says.",
            Unknown::Ended => "The program of this window has ended.",
            Unknown::OfSomebodyElse => {
                "The program belongs to another user, so Doma can't see where it is."
            }
            Unknown::Deleted => "The file of this program was deleted or replaced after it was opened.",
            Unknown::Elsewhere => {
                "The program sees another disk than you do, so Doma doesn't know where its file is."
            }
        })
    }
}

/// How an app came to this computer. Where its entry is says that, and never the entry itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Came {
    #[default]
    Usual,
    /// As a file. This is its folder, with `download.json` in it.
    Download(PathBuf),
    /// From Flathub. This is the version that is there, with `files` and `metadata`.
    Flathub(PathBuf),
}

impl Came {
    /// By the ID and the place of the entry. `None` for one that only pretends to have come like that. The session manager doesn't
    /// open those either.
    pub(crate) fn of(id: &str, entry: &Path) -> Option<Came> {
        let folder = entry.parent()?.parent()?;
        let from = |name: &str| folder.ends_with(Path::new(".local/share/doma").join(name));
        if let Some(name) = id.strip_prefix("download.") {
            return from("downloads").then(|| Came::Download(folder.join(name)));
        }
        if let Some(name) = id.strip_prefix("flathub.") {
            let active = folder.join("app").join(name).join("current/active");
            return from("flathub").then_some(Came::Flathub(active));
        }
        Some(Came::Usual)
    }

    /// Finds the program that these words start. `usual` knows where programs of the system are.
    pub(crate) fn program(
        &self,
        words: &[String],
        usual: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<PathBuf, Unknown> {
        match self {
            Came::Usual => {
                let name = started(words).ok_or(Unknown::NoCommand)?;
                usual(name).ok_or(Unknown::Missing)
            }
            Came::Download(folder) => {
                let name = started(words).ok_or(Unknown::NoCommand)?;
                let folder = folder.canonicalize().map_err(|_| Unknown::Missing)?;
                let files = folder.join("files");
                let system = folder.with_file_name(".system").canonicalize();
                // An AppImage is where it is. The files of a package lie over the usual Linux, as if they were `/`.
                let mut trees = vec![(files.clone(), files.clone()), ("/".into(), files.clone())];
                trees.extend(system.ok().map(|system| ("/".into(), system)));
                View(trees).program(name)
            }
            Came::Flathub(active) => {
                let active = active.canonicalize().map_err(|_| Unknown::Missing)?;
                let metadata = std::fs::read_to_string(active.join("metadata"));
                let metadata = metadata.unwrap_or_default();
                let value = |key: &str| {
                    let lines = metadata.lines().map(str::trim);
                    let mut lines = lines.skip_while(|line| *line != "[Application]").skip(1);
                    let mut own = lines.by_ref().take_while(|line| !line.starts_with('['));
                    own.find_map(|line| Some(line.strip_prefix(key)?.strip_prefix('=')?.trim()))
                };
                let named = words
                    .iter()
                    .find_map(|word| word.strip_prefix("--command="));
                let name = named.or_else(|| value("command")).unwrap_or_default();
                // `…/flathub/app/org.gimp.GIMP/x86_64/stable/<commit>`
                let all = active.ancestors().nth(5);
                let runtime = all.zip(value("runtime")).map(|(all, runtime)| {
                    let runtime = all.join("runtime").join(runtime);
                    ("/usr".into(), runtime.join("active/files"))
                });
                let mut trees = vec![("/app".into(), active.join("files"))];
                trees.extend(runtime);
                View(trees).program(name)
            }
        }
    }
}

/// What a command line starts: `program` in `env A=b program --new`.
fn started(words: &[String]) -> Option<&str> {
    let mut words = words.iter().map(String::as_str).peekable();
    let is_env = |word: &&str| matches!(*word, "env" | "/usr/bin/env");
    if words.next_if(is_env).is_some() {
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let sets = |word: &&str| {
            let name = word.split_once('=').map(|(name, _)| name);
            name.is_some_and(|name| !name.is_empty() && name.chars().all(is_name))
        };
        while words.next_if(sets).is_some() {}
        // `env -S "a b"` and its like. Nobody guesses here.
        words.next_if(|word| !word.starts_with('-'))
    } else {
        words.next()
    }
    .filter(|word| !word.is_empty())
}

/// The disk as an app in a room sees it: which folder in there is which one out here. The first that has a file counts.
struct View(Vec<(PathBuf, PathBuf)>);

impl View {
    fn program(&self, name: &str) -> Result<PathBuf, Unknown> {
        if name.is_empty() {
            return Err(Unknown::NoCommand);
        }
        let folders = [
            "/app/bin",
            "/usr/bin",
            "/bin",
            "/usr/games",
            "/usr/local/bin",
        ];
        let mut places: Vec<PathBuf> = match name.starts_with('/') {
            true => vec![name.into()],
            false if name.contains('/') => Vec::new(),
            false => folders.map(|folder| Path::new(folder).join(name)).into(),
        };
        let found = places.drain(..).find_map(|place| self.file(&place));
        found.ok_or(Unknown::Missing)
    }

    fn outside(&self, inside: &Path) -> Option<PathBuf> {
        // The store has the same path everywhere.
        let own = inside.starts_with(STORE).then(|| inside.to_owned());
        let trees = self.0.iter().filter_map(|(there, here)| {
            let rest = inside.strip_prefix(there).ok()?;
            Some(here.join(rest))
        });
        own.into_iter()
            .chain(trees)
            .find(|path| path.symlink_metadata().is_ok())
    }

    /// Where a file really is. Links are followed as the app would, so none leads out of what the app has.
    fn file(&self, inside: &Path) -> Option<PathBuf> {
        let parts = |path: &Path| -> Vec<OsString> {
            let parts = path.components().rev();
            parts.map(|part| part.as_os_str().to_owned()).collect()
        };
        let mut left = parts(inside);
        let (mut at, mut links) = (PathBuf::from("/"), 0);
        while let Some(part) = left.pop() {
            match Path::new(&part).components().next()? {
                Component::RootDir => at = "/".into(),
                Component::ParentDir => {
                    at.pop();
                }
                Component::Normal(name) => {
                    let next = at.join(name);
                    let there = self.0.iter().any(|(there, _)| there.starts_with(&next));
                    // A folder on the way to one of the trees needs no place of its own.
                    let link = match self.outside(&next) {
                        Some(outside) => outside.read_link().ok(),
                        None if there => None,
                        None => return None,
                    };
                    match link {
                        Some(to) => {
                            links += 1;
                            if links > MOST_LINKS {
                                return None;
                            }
                            left.extend(parts(&to));
                        }
                        None => at = next,
                    }
                }
                _ => {}
            }
        }
        let file = self.outside(&at)?.canonicalize().ok()?;
        file.is_file().then_some(file)
    }
}

/// Which program a process runs, and where that is out here. An app can't change what the kernel says about it.
pub fn of_process(proc: &Path, process: u32) -> Result<PathBuf, Unknown> {
    let link = proc.join(format!("{process}/exe"));
    let why = |e: std::io::Error| match e.kind() {
        ErrorKind::PermissionDenied => Unknown::OfSomebodyElse,
        _ => Unknown::Ended,
    };
    let path = link.read_link().map_err(why)?;
    // This one leads to the very file, wherever it is, and also if it has no name any more.
    let runs = link.metadata().map_err(why)?;
    let is_it = |found: std::fs::Metadata| {
        found.is_file() && (found.dev(), found.ino()) == (runs.dev(), runs.ino())
    };
    // In a room, the same path can lead to another file.
    if path.metadata().is_ok_and(is_it) {
        return path.canonicalize().map_err(|_| Unknown::Elsewhere);
    }
    // The store has one file for all that are the same, so another name of it can be left.
    let is_deleted = runs.nlink() == 0 || path.as_os_str().as_bytes().ends_with(b" (deleted)");
    Err(match is_deleted {
        true => Unknown::Deleted,
        false => Unknown::Elsewhere,
    })
}

/// What [`Finder::look`] has found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub path: Result<PathBuf, Unknown>,
    /// What the entry of the app says. `None` for a window whose program is another one than that of the app it names.
    pub entry: Option<Starts>,
}

/// Looks for programs.
#[derive(Debug, Clone)]
pub struct Finder {
    pub places: Places,
    /// `/proc`
    pub proc: PathBuf,
}

impl Finder {
    pub fn new(places: Places) -> Finder {
        Finder {
            places,
            proc: "/proc".into(),
        }
    }

    /// Whether a process belongs to this app, as far as the kernel says so at once. Also if nobody will ever know: windows of X11 apps
    /// all come from the same program.
    ///
    /// The session manager puts every app that it opens into a group with its name.
    pub fn is_surely(&self, app: &str, process: u32) -> bool {
        let place = self.proc.join(process.to_string());
        let group = std::fs::read_to_string(place.join("cgroup")).unwrap_or_default();
        let group = doma_bus::scope::app_of_group(&group);
        if group.is_some_and(|group| group.eq_ignore_ascii_case(app)) {
            return true;
        }
        let Ok(program) = place.join("exe").read_link() else {
            return false;
        };
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        // Nix makes `.a-wrapped` of a program that it wraps, and the kernel adds the rest once a file is gone.
        let name = name.trim_end_matches(" (deleted)").trim_start_matches('.');
        let name = name.trim_end_matches("-wrapped");
        if BETWEEN.contains(&name) {
            return true;
        }
        let is_domas = Catalog::own(app).is_some() && name.strip_prefix("doma-") == Some(app);
        // It may be from another build than the one that is here now. All of those are in the store.
        let own = || self.places.own_program(app)?.canonicalize().ok();
        is_domas
            && (program.starts_with(STORE)
                || own().is_some_and(|own| own.parent() == program.parent()))
    }

    /// Finds the program of an app, or of the window of a process that says it belongs to this app. Reads the disk and may ask Nix.
    pub fn look(&self, app: &str, process: Option<u32>) -> Look {
        let entry = self.places.starts(app);
        let named = match &entry {
            Some(entry) => entry.program.clone(),
            None => Err(Unknown::NoEntry),
        };
        // The last link, or a file that isn't there after all.
        let named = named.and_then(|path| path.canonicalize().map_err(|_| Unknown::Missing));
        if let Some(process) = process.filter(|process| !self.is_surely(app, *process)) {
            let runs = of_process(&self.proc, process);
            let is_its = match (&named, &runs) {
                (Ok(named), Ok(runs)) => named == runs || needs(named, runs),
                _ => false,
            };
            if !is_its {
                return Look {
                    path: runs,
                    entry: None,
                };
            }
        }
        Look { path: named, entry }
    }
}

/// `/nix/store/…-firefox-162.0.2`
pub fn package(file: &Path) -> Option<PathBuf> {
    let item = file.strip_prefix(STORE).ok()?.components().next()?;
    Some(Path::new(STORE).join(item))
}

/// Whether a program comes along with another one: `bin/firefox` is a script that starts the real one from another package.
fn needs(program: &Path, other: &Path) -> bool {
    let (Some(program), Some(other)) = (package(program), package(other)) else {
        return false;
    };
    if program == other {
        return true;
    }
    let mut ask = Command::new("nix");
    ask.args(["--extra-experimental-features", "nix-command"])
        .args(["path-info", "--recursive"])
        .arg(program)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let answer = ask.output().map(|answer| answer.stdout).unwrap_or_default();
    let mut all = answer.split(|byte| *byte == b'\n');
    all.any(|line| Path::new(OsStr::from_bytes(line)) == other)
}

/// Opens the folder of a file in Explorer, with the file selected.
pub async fn show(bus: &zbus::Connection, file: &Path) -> zbus::Result<()> {
    let files = vec![file_address(file)];
    let name = "org.freedesktop.FileManager1";
    let place = "/org/freedesktop/FileManager1";
    bus.call_method(Some(name), place, Some(name), "ShowItems", &(files, ""))
        .await
        .map(drop)
}

#[cfg(test)]
mod tests;
