//! The folder of a preview on this disk: the home folder of the other desktop, and what was in it at the start.
//!
//! It outlives the machine. Whatever happens, the files are there until somebody has decided about them.

use crate::error::{Error, Result, at};
use crate::folder::{Folder, copy_new};
use crate::home;
use crate::profile;
use crate::yours::{Yours, shown};
use doma_snapshot::Snapshot;
use jiff::Timestamp;
use rustix::fs::{FileType, FlockOperation, Mode, OFlags, Stat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

const HOME: &str = "home";
const NOTE: &str = "preview.json";
const LOCK: &str = "lock";
/// Every preview has a folder that starts like this.
const NAME: &str = "preview-";

/// Where previews are on this computer.
#[derive(Debug, Clone)]
pub struct Places {
    /// A folder for each preview, with what was made inside. On the same Btrfs as the home folder, so that the copy
    /// takes no space.
    pub previews: PathBuf,
    /// Sockets, only for the owner. A path in here has to be short.
    pub sockets: PathBuf,
}

impl Places {
    /// `state` is Doma's own state, `~/.local/state/doma`, and `runtime` is `$XDG_RUNTIME_DIR`.
    pub fn new(state: &Path, runtime: &Path) -> Places {
        Places {
            previews: state.join("previews"),
            sockets: runtime.join("doma"),
        }
    }
}

/// A preview on the disk, running or not.
#[derive(Debug, Clone)]
pub struct Kept {
    folder: PathBuf,
    note: Note,
}

/// Written once the home folder is complete, before the machine starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Note {
    version: u32,
    snapshot: String,
    title: String,
    started: Timestamp,
    /// The folder with the copy of the owner's files, relative to the home folder. Empty if there is none.
    yours: String,
    /// Every file at the start.
    before: Vec<Before>,
    /// The files of the profile at the start.
    settings: Vec<Before>,
}

/// How a file was at the start. The time is the one that no program can set to an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    inode: u64,
    size: i64,
    changed: (i64, i64),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Before(Vec<u8>, u64, i64, i64, i64);

impl Mark {
    fn of(stat: &Stat) -> Mark {
        Mark {
            inode: stat.st_ino,
            size: stat.st_size,
            changed: (stat.st_ctime, stat.st_ctime_nsec as i64),
        }
    }
}

impl Before {
    fn of((path, stat): (PathBuf, Stat)) -> Before {
        let mark = Mark::of(&stat);
        let (seconds, nanoseconds) = mark.changed;
        let path = path.into_os_string().into_vec();
        Before(path, mark.inode, mark.size, seconds, nanoseconds)
    }

    fn path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.0))
    }

    fn mark(&self) -> Mark {
        Mark {
            inode: self.1,
            size: self.2,
            changed: (self.3, self.4),
        }
    }
}

/// A file or link that was made or changed in a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// Where it is in the home folder of the other desktop, such as `~/notes.txt`. Say this to [`Kept::take`].
    pub path: String,
    /// Where it would go in yours, if nothing is there yet. The copy of your files leads back to where they came from.
    pub goes_to: String,
    pub size: u64,
    /// It wasn't there at the start.
    pub new: bool,
    /// It is in a hidden folder, where apps keep their settings and caches. Most of these nobody made on purpose.
    pub by_apps: bool,
}

/// A file that is in your home folder now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub path: String,
    /// The path it got, starting with `~/`. If something was there already, the name says `(from preview)`.
    pub is_now: String,
}

impl Kept {
    /// Makes the folder with everything the other desktop finds in its home folder. If that fails, nothing is left.
    pub(crate) fn make(
        places: &Places,
        snapshot: &str,
        title: &str,
        author: Option<&Snapshot>,
        yours: &Yours,
        home: &Path,
    ) -> Result<(Kept, Lock)> {
        let previews = &places.previews;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(previews)
            .map_err(at(previews))?;
        let folder = tempfile::Builder::new()
            .prefix(NAME)
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(previews)
            .map_err(at(previews))?;
        // Held from the first moment, so that nobody takes a preview that is being made for one that was left behind.
        let lock = lock(folder.path())?;
        let inside = folder.path().join(HOME);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&inside)
            .map_err(at(&inside))?;
        let copy = home::fill(&inside, author, yours, home)?;
        let all = Folder::open(&inside).map_err(at(&inside))?;
        let marks = |start: &str| walk(&all, start).into_iter().map(Before::of).collect();
        let note = Note {
            version: 1,
            snapshot: snapshot.into(),
            title: title.into(),
            started: Timestamp::now(),
            yours: copy.to_string_lossy().into(),
            before: marks(""),
            settings: marks(profile::PLACE),
        };
        // Whoever finds the note finds all of it, also after a power cut.
        let place = folder.path().join(NOTE);
        let text = serde_json::to_vec(&note).map_err(|e| at(&place)(io::Error::from(e)))?;
        let half = folder.path().join("preview.new");
        File::create(&half)
            .and_then(|mut file| file.write_all(&text).and_then(|()| file.sync_all()))
            .and_then(|()| std::fs::rename(&half, &place))
            .map_err(at(&place))?;
        let kept = Kept {
            folder: folder.keep(),
            note,
        };
        Ok((kept, lock))
    }

    /// Opens the folder of a preview by its ID.
    pub fn open(places: &Places, id: &str) -> Result<Kept> {
        let gone = || Error::NoSuchPreview(id.into());
        let rest = id.strip_prefix(NAME).ok_or_else(gone)?;
        if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(gone());
        }
        let folder = places.previews.join(id);
        let text = match std::fs::read(folder.join(NOTE)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(gone()),
            Err(error) => return Err(at(folder.join(NOTE))(error)),
        };
        let note = serde_json::from_slice(&text)
            .map_err(|error| at(folder.join(NOTE))(io::Error::from(error)))?;
        Ok(Kept { folder, note })
    }

    /// The name of this preview, also after a restart.
    pub fn id(&self) -> &str {
        self.folder
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
    }

    /// The snapshot that was tried.
    pub fn snapshot(&self) -> &str {
        &self.note.snapshot
    }

    pub fn title(&self) -> &str {
        &self.note.title
    }

    pub fn started(&self) -> Timestamp {
        self.note.started
    }

    /// The home folder of the other desktop. Whoever reads in here has to expect anything, links that lead out
    /// included.
    pub fn home(&self) -> PathBuf {
        self.folder.join(HOME)
    }

    /// The profile of the other desktop with everything that was changed in it, for **Save Profile As…**. `None` if
    /// there is none, or if what is there leads somewhere else.
    pub fn profile(&self) -> Option<PathBuf> {
        let home = Folder::open(&self.home()).ok()?;
        home.folder(Path::new(profile::PLACE)).ok()?;
        Some(self.home().join(profile::PLACE))
    }

    /// Files and links that were made or changed inside so far, sorted by path. The preview may still be running.
    ///
    /// Doma's own folders aren't among them. What was changed in the settings is in [`profile`](Kept::profile).
    pub fn made_or_changed(&self) -> Result<Vec<Made>> {
        Ok(self.changes()?.into_iter().map(|(made, _)| made).collect())
    }

    /// Whether a setting that came with the profile was changed inside.
    pub fn settings_changed(&self) -> bool {
        let Ok(folder) = Folder::open(&self.home()) else {
            return false;
        };
        self.note.settings.iter().any(|before| {
            folder
                .look(before.path())
                .map_or(true, |stat| Mark::of(&stat) != before.mark())
        })
    }

    /// Where a file would go in the owner's home folder.
    fn goes_to<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.note.yours)
            .ok()
            .filter(|rest| !rest.as_os_str().is_empty())
            .unwrap_or(path)
    }

    fn changes(&self) -> Result<Vec<(Made, PathBuf)>> {
        let home = self.home();
        let folder = Folder::open(&home).map_err(at(&home))?;
        let before: BTreeMap<&Path, Mark> = self
            .note
            .before
            .iter()
            .map(|before| (before.path(), before.mark()))
            .collect();
        let mut found = Vec::new();
        for (path, stat) in walk(&folder, "") {
            let known = before.get(path.as_path());
            if known == Some(&Mark::of(&stat)) {
                continue;
            }
            let goes_to = self.goes_to(&path);
            let made = Made {
                path: shown(&path),
                goes_to: shown(goes_to),
                size: stat.st_size as u64,
                new: known.is_none(),
                by_apps: is_hidden(goes_to),
            };
            found.push((made, path));
        }
        Ok(found)
    }

    /// Copies files into the owner's home folder. Returns where they are now, in the same order.
    ///
    /// Nothing of the owner's is ever replaced. If a name is taken, the incoming file gets one of its own. If one
    /// can't be copied, the ones before it stay, and the error says which one it was.
    pub fn take(&self, home: &Path, paths: &[impl AsRef<str>]) -> Result<Vec<Taken>> {
        let changes: BTreeMap<String, PathBuf> = self
            .changes()?
            .into_iter()
            .map(|(made, path)| (made.path, path))
            .collect();
        // All of them have to be there before the first one is copied.
        let wanted = paths
            .iter()
            .map(|path| {
                let path = path.as_ref();
                let found = changes.get_key_value(path);
                found.ok_or_else(|| Error::NotThere(path.into()))
            })
            .collect::<Result<Vec<_>>>()?;
        let inside = Folder::open(&self.home()).map_err(at(self.home()))?;
        let mut taken = Vec::new();
        for (path, from) in wanted {
            let goes_to = self.goes_to(from);
            let failed = || at::<io::Error>(self.home().join(from));
            let incoming = Incoming::open(&inside, from).map_err(failed())?;
            let place = Arrival {
                home,
                started: self.note.started,
            };
            let is_now = place
                .put(goes_to, &incoming)
                .map_err(at(home.join(goes_to)))?;
            taken.push(Taken {
                path: path.clone(),
                is_now: shown(&is_now),
            });
        }
        Ok(taken)
    }

    /// Throws away the copy and everything that wasn't taken.
    pub fn discard(self) -> Result<()> {
        let _lock = match lock(&self.folder) {
            Err(Error::Io { error, .. }) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(());
            }
            other => other?,
        };
        // Without the note, the rest is recognized as rubbish if this gets interrupted.
        let note = self.folder.join(NOTE);
        match std::fs::remove_file(&note) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(at(note)(error)),
            _ => {}
        }
        remove(&self.folder).map_err(at(&self.folder))
    }
}

/// Previews that ended without anybody deciding about their files, because this program or the computer stopped, the
/// oldest first. The ones in which nothing at all was made or changed are removed at once.
///
/// Call it at the start of the program, before any preview runs. If its predecessor has just crashed, a machine may
/// still be on its way out. This waits a few seconds for it.
pub fn leftovers(places: &Places) -> Result<Vec<Kept>> {
    leftovers_within(places, Duration::from_secs(5))
}

fn leftovers_within(places: &Places, patience: Duration) -> Result<Vec<Kept>> {
    let deadline = Instant::now() + patience;
    let entries = match std::fs::read_dir(&places.previews) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(at(&places.previews)(error)),
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|name| name.starts_with(NAME)) else {
            continue;
        };
        // Whoever holds the lock is still at it.
        let Some(free) = lock_until(&entry.path(), deadline) else {
            continue;
        };
        _ = std::fs::remove_dir_all(places.sockets.join(id));
        let keep = match Kept::open(places, id) {
            Ok(kept) => match kept.made_or_changed() {
                Ok(made) if made.is_empty() && !kept.settings_changed() => None,
                // If the list can't be made, somebody should look.
                _ => Some(kept),
            },
            Err(Error::NoSuchPreview(_)) => None,
            Err(error) => {
                tracing::warn!(id, %error, "a preview from before can't be read");
                continue;
            }
        };
        match keep {
            Some(kept) => found.push(kept),
            None => {
                if let Err(error) = remove(&entry.path()) {
                    tracing::warn!(id, %error, "an empty preview can't be removed");
                }
            }
        }
        drop(free);
    }
    found.sort_by_key(|kept| kept.note.started);
    Ok(found)
}

/// Held while the machine or one of its helpers runs. They inherit it, so it also tells about those that outlive the
/// program that started them.
#[derive(Debug)]
pub(crate) struct Lock(OwnedFd);

impl AsFd for Lock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl Drop for Lock {
    /// Opens it for good, once everybody who works for the preview has ended. Closing it wouldn't do: any other program
    /// that is being started at this moment still has a copy.
    fn drop(&mut self) {
        _ = rustix::fs::flock(&self.0, FlockOperation::Unlock);
    }
}

fn lock(folder: &Path) -> Result<Lock> {
    let path = folder.join(LOCK);
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let file = rustix::fs::open(&path, flags, Mode::from_raw_mode(0o600)).map_err(at(&path))?;
    match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Lock(file)),
        Err(Errno::WOULDBLOCK) => Err(Error::Running),
        Err(error) => Err(at(&path)(error)),
    }
}

/// Waits for the lock. If that takes too long, a thread goes on waiting for it, and lets go at once.
fn lock_until(folder: &Path, deadline: Instant) -> Option<Lock> {
    if let Ok(lock) = lock(folder) {
        return Some(lock);
    }
    let left = deadline.checked_duration_since(Instant::now())?;
    let file = File::open(folder.join(LOCK)).ok()?;
    let (done, wait) = sync_channel(0);
    std::thread::spawn(move || {
        if rustix::fs::flock(&file, FlockOperation::LockExclusive).is_ok() {
            _ = done.send(Lock(file.into()));
        }
    });
    wait.recv_timeout(left).ok()
}

/// All files and links in a home folder, from this folder on, sorted. A stranger may be changing it, so whatever can't
/// be read is left out. Doma's own folders are left out as well, unless one of them is the start.
fn walk(folder: &Folder, start: &str) -> Vec<(PathBuf, Stat)> {
    let mut found = Vec::new();
    let mut todo = vec![PathBuf::from(start)];
    while let Some(path) = todo.pop() {
        let Ok(names) = folder.names(&path) else {
            continue;
        };
        for name in names {
            let path = path.join(name);
            // The profile in there is what Save Profile As is for.
            if path == Path::new(profile::PLACE) || path == Path::new(".local/state/doma") {
                continue;
            }
            let Ok(stat) = folder.look(&path) else {
                continue;
            };
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => todo.push(path),
                FileType::RegularFile | FileType::Symlink => found.push((path, stat)),
                _ => {}
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn is_hidden(path: &Path) -> bool {
    path.iter()
        .next()
        .is_some_and(|name| name.as_bytes().starts_with(b"."))
}

enum Incoming {
    File(File),
    Link(PathBuf),
}

impl Incoming {
    fn open(folder: &Folder, path: &Path) -> io::Result<Incoming> {
        match folder.link(path) {
            Ok(target) => Ok(Incoming::Link(target)),
            // What reading a link says about anything else.
            Err(_) => Ok(Incoming::File(folder.file(path)?)),
        }
    }
}

struct Arrival<'a> {
    home: &'a Path,
    started: Timestamp,
}

impl Arrival<'_> {
    /// Puts a file at this path, or under the first free name after it. Returns the path it got.
    fn put(&self, path: &Path, incoming: &Incoming) -> io::Result<PathBuf> {
        let name = path.file_name().ok_or(Errno::INVAL)?;
        let mut folder: OwnedFd = rustix::fs::open(
            self.home,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut is_now = PathBuf::new();
        for part in path.parent().unwrap_or(Path::new("")) {
            let (inner, name) = self.enter(&folder, part)?;
            folder = inner;
            is_now.push(name);
        }
        for name in names(name) {
            let done = match incoming {
                Incoming::File(from) => copy_new(&folder, &name, from),
                Incoming::Link(to) => {
                    rustix::fs::symlinkat(to, &folder, &name).map_err(io::Error::from)
                }
            };
            match done {
                Ok(()) => {
                    is_now.push(name);
                    return Ok(is_now);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(Errno::EXIST.into())
    }

    /// Opens a folder of the owner's, and makes it if it isn't there. If a file has its name, the folder gets one of
    /// its own.
    fn enter(&self, folder: &OwnedFd, part: &OsStr) -> io::Result<(OwnedFd, OsString)> {
        for name in names(part) {
            match rustix::fs::mkdirat(folder, &name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
            let flags = OFlags::PATH | OFlags::CLOEXEC;
            let there = rustix::fs::openat(folder, &name, flags | OFlags::NOFOLLOW, Mode::empty())?;
            let stat = rustix::fs::fstat(&there)?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => return Ok((there, name)),
                // The owner's own links may lead anywhere, such as to a second disk. One that came out of the preview
                // must not decide where the next file goes.
                FileType::Symlink if stat.st_ctime < self.started.as_second() => {
                    let flags = flags | OFlags::DIRECTORY;
                    if let Ok(there) = rustix::fs::openat(folder, &name, flags, Mode::empty()) {
                        return Ok((there, name));
                    }
                }
                _ => {}
            }
        }
        Err(Errno::EXIST.into())
    }
}

/// `notes.txt`, `notes (from preview).txt`, `notes (from preview) 2.txt` and so on.
fn names(name: &OsStr) -> impl Iterator<Item = OsString> {
    let bytes = name.as_bytes();
    // `.bashrc` is all name and no ending.
    let dot = bytes.iter().rposition(|byte| *byte == b'.');
    let (stem, ending) = bytes.split_at(dot.filter(|at| *at > 0).unwrap_or(bytes.len()));
    std::iter::once(name.to_owned()).chain((1..100_000).map(move |number| {
        let more = match number {
            1 => " (from preview)".to_owned(),
            _ => format!(" (from preview) {number}"),
        };
        // No name on a disk has more than 255 bytes.
        let room = 255usize.saturating_sub(more.len() + ending.len());
        let mut end = stem.len().min(room);
        while end > 0 && end < stem.len() && stem[end] & 0xc0 == 0x80 {
            end -= 1;
        }
        OsString::from_vec([&stem[..end], more.as_bytes(), ending].concat())
    }))
}

/// Removes a folder with everything in it, also folders that somebody has closed. Follows no link.
fn remove(folder: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            open_up(folder)?;
            std::fs::remove_dir_all(folder)
        }
        other => other,
    }
}

fn open_up(folder: &Path) -> io::Result<()> {
    let mut todo = vec![folder.to_owned()];
    while let Some(folder) = todo.pop() {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                todo.push(entry.path());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::FileRule;
    use std::os::unix::fs::symlink;

    /// A computer with an owner, and a preview that somebody works in.
    struct Computer {
        folder: tempfile::TempDir,
        places: Places,
        kept: Kept,
        lock: Option<Lock>,
    }

    impl Computer {
        fn new() -> Computer {
            let folder = tempfile::tempdir().unwrap();
            let home = folder.path().join("home");
            put(&home, "Projects/film/script.txt", "first draft");
            put(&home, "Projects/film/cast.txt", "Ada");
            put(&home, "notes.txt", "mine");
            let include = FileRule {
                include: true,
                encrypted: false,
            };
            let rules = [("~/Projects/film".to_owned(), include)].into();
            let yours = Yours::look(&home, &rules, &[]).unwrap();
            let places = Places::new(&folder.path().join("state"), folder.path());
            let (kept, lock) =
                Kept::make(&places, "sha256-1", "Mira's desktop", None, &yours, &home).unwrap();
            Computer {
                folder,
                places,
                kept,
                lock: Some(lock),
            }
        }

        fn home(&self) -> PathBuf {
            self.folder.path().join("home")
        }

        /// Somebody saves a file in the preview.
        fn inside(&self, path: &str, text: &str) {
            put(&self.kept.home(), path, text);
        }

        fn take(&self, path: &str) -> Result<String> {
            let mut taken = self.kept.take(&self.home(), &[path])?;
            Ok(taken.remove(0).is_now)
        }

        fn read(&self, path: &str) -> String {
            let path = self.home().join(path.strip_prefix("~/").unwrap());
            std::fs::read_to_string(path).unwrap()
        }
    }

    fn put(home: &Path, path: &str, text: &str) {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn paths(made: &[Made]) -> Vec<(&str, &str, bool, bool)> {
        made.iter()
            .map(|m| (m.path.as_str(), m.goes_to.as_str(), m.new, m.by_apps))
            .collect()
    }

    #[test]
    fn the_list_has_what_was_made_or_changed_and_nothing_else() {
        let computer = Computer::new();
        assert_eq!(computer.kept.made_or_changed().unwrap(), []);
        assert_eq!(computer.kept.title(), "Mira's desktop");
        assert_eq!(computer.kept.snapshot(), "sha256-1");

        // Reading changes nothing.
        let copy = computer.kept.home().join("Your files/Projects/film");
        std::fs::read(copy.join("cast.txt")).unwrap();
        computer.inside("notes.txt", "from the preview");
        computer.inside("Your files/Projects/film/script.txt", "second draft");
        computer.inside(".config/app/window.json", "{}");
        computer.inside(".config/doma/doma.toml", "schema = 1");
        std::fs::create_dir(computer.kept.home().join("empty")).unwrap();
        // The same content is a change all the same, and an old date doesn't hide one.
        std::fs::write(copy.join("cast.txt"), "Eva").unwrap();
        let cast = File::options()
            .write(true)
            .open(copy.join("cast.txt"))
            .unwrap();
        cast.set_modified(std::time::UNIX_EPOCH).unwrap();

        let made = computer.kept.made_or_changed().unwrap();
        let film = "Projects/film";
        let cast = format!("~/Your files/{film}/cast.txt");
        let script = format!("~/Your files/{film}/script.txt");
        assert_eq!(
            paths(&made),
            [
                (
                    "~/.config/app/window.json",
                    "~/.config/app/window.json",
                    true,
                    true
                ),
                (&cast, "~/Projects/film/cast.txt", false, false),
                (&script, "~/Projects/film/script.txt", false, false),
                ("~/notes.txt", "~/notes.txt", true, false),
            ]
        );
        assert_eq!(made[3].size, 16);
    }

    #[test]
    fn a_file_of_yours_is_never_replaced() {
        let computer = Computer::new();
        computer.inside("notes.txt", "from the preview");
        computer.inside("Your files/Projects/film/script.txt", "second draft");
        computer.inside("Pictures/new/sketch.png", "a sketch");

        assert_eq!(
            computer.take("~/notes.txt").unwrap(),
            "~/notes (from preview).txt"
        );
        assert_eq!(
            computer.take("~/notes.txt").unwrap(),
            "~/notes (from preview) 2.txt"
        );
        assert_eq!(computer.read("~/notes.txt"), "mine");
        assert_eq!(
            computer.read("~/notes (from preview).txt"),
            "from the preview"
        );

        let script = computer
            .take("~/Your files/Projects/film/script.txt")
            .unwrap();
        assert_eq!(script, "~/Projects/film/script (from preview).txt");
        assert_eq!(computer.read("~/Projects/film/script.txt"), "first draft");
        assert_eq!(computer.read(&script), "second draft");

        let sketch = computer.take("~/Pictures/new/sketch.png").unwrap();
        assert_eq!(sketch, "~/Pictures/new/sketch.png");
        assert_eq!(computer.read(&sketch), "a sketch");
    }

    #[test]
    fn a_folder_that_meets_a_file_gets_a_name_of_its_own() {
        let computer = Computer::new();
        put(&computer.home(), "music", "a file");
        computer.inside("music/a.ogg", "a");
        computer.inside("music/b.ogg", "b");
        assert_eq!(
            computer.take("~/music/a.ogg").unwrap(),
            "~/music (from preview)/a.ogg"
        );
        assert_eq!(
            computer.take("~/music/b.ogg").unwrap(),
            "~/music (from preview)/b.ogg"
        );
        assert_eq!(computer.read("~/music"), "a file");
    }

    #[test]
    fn only_what_is_on_the_list_can_be_taken() {
        let computer = Computer::new();
        computer.inside("new.txt", "new");
        let inside = computer.kept.home();
        symlink(computer.home(), inside.join("out")).unwrap();
        let odd = [
            "~/none.txt",
            "~/../../home/notes.txt",
            "~/out/notes.txt",
            "~/Your files/Projects/film/cast.txt",
            "/etc/passwd",
            "",
            "~/",
        ];
        for path in odd {
            let both = ["~/new.txt", path];
            let error = computer.kept.take(&computer.home(), &both).unwrap_err();
            assert!(matches!(error, Error::NotThere(_)), "{path}: {error}");
        }
        assert!(!computer.home().join("new.txt").exists());
    }

    #[test]
    fn a_link_stays_a_link_and_leads_nobody_astray() {
        let computer = Computer::new();
        put(&computer.home(), ".ssh/authorized_keys", "mine");
        let inside = computer.kept.home();
        symlink(".ssh", inside.join("x")).unwrap();
        assert_eq!(computer.take("~/x").unwrap(), "~/x");
        assert!(computer.home().join("x").is_symlink());

        // Now a folder with that name. The link that came out of the preview doesn't decide where its files go.
        std::fs::remove_file(inside.join("x")).unwrap();
        computer.inside("x/config", "theirs");
        assert_eq!(
            computer.take("~/x/config").unwrap(),
            "~/x (from preview)/config"
        );
        assert!(!computer.home().join(".ssh/config").exists());
    }

    #[test]
    fn your_own_links_lead_where_you_want_them_to() {
        let mut computer = Computer::new();
        let disk = computer.folder.path().join("disk");
        std::fs::create_dir(&disk).unwrap();
        symlink(&disk, computer.home().join("Pictures")).unwrap();
        // The link was there before the preview.
        computer.kept.note.started = Timestamp::now() + std::time::Duration::from_secs(60);
        computer.inside("Pictures/a.png", "a");
        assert_eq!(
            computer.take("~/Pictures/a.png").unwrap(),
            "~/Pictures/a.png"
        );
        assert_eq!(std::fs::read(disk.join("a.png")).unwrap(), b"a");
    }

    #[test]
    fn names_that_nobody_expects() {
        let ours = |name: &str| -> Vec<String> {
            names(OsStr::new(name))
                .take(3)
                .map(|name| name.into_string().unwrap())
                .collect()
        };
        assert_eq!(ours("a.tar.gz")[1], "a.tar (from preview).gz");
        assert_eq!(
            ours(".bashrc")[1..],
            [".bashrc (from preview)", ".bashrc (from preview) 2"]
        );
        let long = "é".repeat(127);
        for name in ours(&long) {
            assert!(name.len() <= 255 && name.starts_with('é'), "{name}");
        }

        let computer = Computer::new();
        let odd = OsStr::from_bytes(b"caf\xe9\n.txt");
        std::fs::write(computer.kept.home().join(odd), "x").unwrap();
        let made = computer.kept.made_or_changed().unwrap();
        let path = made[0].path.clone();
        computer.take(&path).unwrap();
        assert!(computer.home().join(odd).exists());
    }

    #[test]
    fn a_preview_that_nobody_ended_is_found_again() {
        let mut computer = Computer::new();
        let places = computer.places.clone();
        let id = computer.kept.id().to_owned();
        computer.inside("notes.txt", "from the preview");

        // As long as the machine runs, nobody touches it.
        let soon = Duration::from_millis(1);
        assert!(leftovers_within(&places, soon).unwrap().is_empty());
        let error = computer.kept.clone().discard().unwrap_err();
        assert_eq!(error.code(), "busy");
        assert!(computer.kept.home().join("notes.txt").exists());

        computer.lock = None;
        let found = leftovers(&places).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id(), id);
        assert_eq!(found[0].made_or_changed().unwrap()[0].path, "~/notes.txt");
        Kept::open(&places, &id).unwrap().discard().unwrap();
        assert!(!places.previews.join(&id).exists());
        assert!(leftovers(&places).unwrap().is_empty());
        for id in [id.as_str(), "", "preview-", "preview-../..", "../preview-1"] {
            let error = Kept::open(&places, id).unwrap_err();
            assert_eq!(error.code(), "not-found", "{id}");
        }
    }

    #[test]
    fn a_preview_in_which_nothing_happened_goes_away() {
        let mut computer = Computer::new();
        // And half of one, from a computer that lost its power.
        std::fs::create_dir_all(computer.places.previews.join("preview-half/home")).unwrap();
        computer.lock = None;
        assert!(leftovers(&computer.places).unwrap().is_empty());
        let left = std::fs::read_dir(&computer.places.previews).unwrap();
        assert_eq!(left.count(), 0);
        assert!(computer.home().join("notes.txt").exists());
    }

    #[test]
    fn a_folder_that_somebody_closed_can_be_discarded() {
        let mut computer = Computer::new();
        computer.inside("closed/inner/file", "x");
        let closed = computer.kept.home().join("closed");
        for folder in [closed.join("inner"), closed.clone()] {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
        // It hides its files. That must not be an error.
        computer.kept.made_or_changed().unwrap();
        symlink(computer.home(), computer.kept.home().join("out")).unwrap();
        computer.lock = None;
        let folder = computer.kept.folder.clone();
        computer.kept.clone().discard().unwrap();
        assert!(!folder.exists());
        assert_eq!(computer.read("~/notes.txt"), "mine");
    }

    #[test]
    fn a_profile_that_leads_somewhere_else_is_none() {
        let computer = Computer::new();
        assert_eq!(computer.kept.profile(), None);
        put(&computer.home(), ".config/doma/doma.toml", "private");
        symlink(
            computer.home().join(".config"),
            computer.kept.home().join(".config"),
        )
        .unwrap();
        assert_eq!(computer.kept.profile(), None);
        std::fs::remove_file(computer.kept.home().join(".config")).unwrap();
        computer.inside(".config/doma/doma.toml", "theirs");
        let profile = computer.kept.profile().unwrap();
        assert_eq!(std::fs::read(profile.join("doma.toml")).unwrap(), b"theirs");
    }
}
