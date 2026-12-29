//! What is known about the program of an app: where it is, which version, and what else its properties say. [`doma_taskbar::program`]
//! finds it, for the taskbar, too.

use crate::service::{Answer, Fault};
use doma_permission_windows::words;
use doma_taskbar::installed::Places;
use doma_taskbar::program::{self, Came, Finder, STORE, Unknown, package};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Where the program really is, behind all links. Otherwise why nobody knows.
    pub path: Result<PathBuf, Unknown>,
    /// Whether it is the program of the app. The one of a window can be another, whatever the window says.
    pub is_apps: bool,
    pub came: Came,
    /// What the app says about itself in a few words.
    pub about: String,
    pub version: String,
}

/// What takes longer to find out, so it shows later. What nobody knows is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Numbers {
    /// In bytes.
    pub size: Option<u64>,
    /// The size counts everything that the app needs, too.
    pub with_all: bool,
    /// When this version came to this computer. Seconds since 1970.
    pub since: Option<i64>,
}

/// Where the facts come from, and who shows a file.
pub trait Programs: Send + Sync {
    /// Whether a process belongs to this app, as far as that is known at once. See [`Finder::is_surely`].
    fn is_surely(&self, app: &str, process: u32) -> bool;
    /// Finds the program of an app, or of a process that says it belongs to the app. Reads the disk, so it needs a thread of its own.
    fn look(&self, app: &str, process: Option<u32>) -> Program;
    /// The same, and it can take seconds.
    fn count(&self, program: &Program) -> Numbers;
    /// Opens the folder of a file in Explorer, with the file selected.
    fn show(&self, file: PathBuf) -> Answer<()>;
}

/// The apps of this computer.
pub struct Here(Finder);

impl Here {
    pub fn new(places: Places) -> Here {
        Here(Finder::new(places))
    }
}

impl Programs for Here {
    fn is_surely(&self, app: &str, process: u32) -> bool {
        self.0.is_surely(app, process)
    }

    fn look(&self, app: &str, process: Option<u32>) -> Program {
        let look = self.0.look(app, process);
        let (is_apps, came, about) = match look.entry {
            Some(entry) => (true, entry.came, entry.about),
            None => (process.is_none(), Came::Usual, String::new()),
        };
        let version = match &came {
            Came::Usual => {
                let package = look.path.as_deref().ok().and_then(package);
                package.as_deref().and_then(version)
            }
            Came::Download(folder) => about_download(folder).0,
            Came::Flathub(folder) => {
                // `flathub.org.gimp.GIMP`
                let id = app.split_once('.').map_or("", |(_, id)| id);
                flathub_version(folder, id)
            }
        };
        Program {
            path: look.path,
            is_apps,
            came,
            about,
            version: words::plain(&version.unwrap_or_default()),
        }
    }

    fn count(&self, program: &Program) -> Numbers {
        let folder = |folder: &Path| Some(size_of(folder)).filter(|size| *size > 0);
        match (&program.came, &program.path) {
            (Came::Download(at), _) => Numbers {
                size: folder(&at.join("files")),
                with_all: false,
                since: about_download(at).1,
            },
            // The time of everything in `files` is that of nothing. Flatpak writes this file when a version arrives.
            (Came::Flathub(at), _) => Numbers {
                size: at
                    .canonicalize()
                    .ok()
                    .and_then(|at| folder(&at.join("files"))),
                with_all: false,
                since: at.join("deploy").metadata().ok().and_then(|file| {
                    let time = file.modified().ok()?;
                    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
                    i64::try_from(since.as_secs()).ok()
                }),
            },
            (Came::Usual, Ok(path)) => match package(path) {
                Some(package) => ask_nix(&package),
                None => Numbers {
                    size: path.metadata().ok().map(|file| file.len()),
                    ..Numbers::default()
                },
            },
            (Came::Usual, Err(_)) => Numbers::default(),
        }
    }

    fn show(&self, file: PathBuf) -> Answer<()> {
        Box::pin(async move {
            let ask = async {
                let bus = zbus::Connection::session().await?;
                program::show(&bus, &file).await
            };
            ask.await.map_err(|e: zbus::Error| {
                tracing::warn!("The folder can't be shown: {e}");
                Fault::new("Explorer doesn't answer.")
            })
        })
    }
}

/// `162.0.2`: what follows the first dash before a digit, as Nix itself sees it.
pub fn version(package: &Path) -> Option<String> {
    let name = package.file_name()?.to_str()?;
    let (_, name) = name.split_once('-')?;
    let at = name.match_indices('-').find_map(|(at, _)| {
        let next = name.as_bytes().get(at + 1)?;
        next.is_ascii_digit().then_some(at + 1)
    })?;
    Some(name[at..].to_owned())
}

/// The version and the day of an app that came as a file, from the note of `doma-downloads` about it.
fn about_download(folder: &Path) -> (Option<String>, Option<i64>) {
    let note = fs::read(folder.join("download.json")).unwrap_or_default();
    let note: serde_json::Value = serde_json::from_slice(&note).unwrap_or_default();
    let version = note["version"].as_str().map(str::to_owned);
    let added = note["added"].as_i64().filter(|added| *added > 0);
    (version, added)
}

/// The version that the app says itself, as Flathub shows it. The newest one stands first there.
fn flathub_version(active: &Path, id: &str) -> Option<String> {
    let about = active.join("files/share/metainfo");
    let file = ["metainfo", "appdata"]
        .map(|kind| about.join(format!("{id}.{kind}.xml")))
        .into_iter()
        .find(|file| file.is_file())?;
    if file.metadata().ok()?.len() > 4 << 20 {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    let (_, release) = text.split_once("<release ")?;
    let (release, _) = release.split_once('>')?;
    let (_, version) = release.split_once("version=")?;
    let quote = version.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (version, _) = version[1..].split_once(quote)?;
    Some(version.to_owned()).filter(|version| !version.contains('&'))
}

/// All files in a folder. Links aren't followed.
fn size_of(folder: &Path) -> u64 {
    let (mut size, mut left) = (0, vec![folder.to_owned()]);
    while let Some(folder) = left.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(about) if about.is_dir() => left.push(entry.path()),
                Ok(about) if about.is_file() => size += about.len(),
                _ => {}
            }
        }
    }
    size
}

/// How large the package is with everything that it needs, and when it came. Nix has both in its list.
fn ask_nix(package: &Path) -> Numbers {
    let mut ask = Command::new("nix");
    ask.args(["--extra-experimental-features", "nix-command"])
        .args(["path-info", "--json", "--json-format", "1", "-S"])
        .arg(package)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let answer = ask.output().map(|answer| answer.stdout).unwrap_or_default();
    let known: serde_json::Value = serde_json::from_slice(&answer).unwrap_or_default();
    let known = known.as_object().and_then(|all| all.values().next());
    let known = known.cloned().unwrap_or_default();
    Numbers {
        size: known["closureSize"].as_u64(),
        with_all: true,
        since: known["registrationTime"].as_i64(),
    }
}

/// A path to read, all of it. What can't be seen in a name shows as a sign, or another file could look like this one.
pub fn shown(path: &Path) -> String {
    let path = path.to_string_lossy();
    let letters = path.chars().map(|c| match c {
        ' '..='~' => c,
        c if words::plain(&c.to_string()) == c.to_string() => c,
        _ => '\u{fffd}',
    });
    letters.collect()
}

/// Whether a program came from the Nix store.
pub fn is_from_store(path: &Path) -> bool {
    path.starts_with(STORE)
}

#[cfg(test)]
mod tests;
