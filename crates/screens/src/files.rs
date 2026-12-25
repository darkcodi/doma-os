//! Work on files that other programs may be changing at the same time, or that a sandboxed program has put in place to
//! lead us somewhere else. Symbolic links are never followed.

use crate::error::{Error, Result};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{self as sys, AtFlags, CWD, Dir, FileType, Mode, OFlags, ResolveFlags, inotify};
use rustix::io::Errno;
use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr};
use std::fs::{self, File};
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FOLDER: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::RDONLY);
/// Opening a pipe must not wait for its other end.
const FILE: OFlags = OFlags::NOFOLLOW
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK)
    .union(OFlags::RDONLY);

/// Eight letters and digits that nobody can guess.
pub(crate) fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; 4];
    let mut filled = 0;
    while filled < bytes.len() {
        filled +=
            rustix::rand::getrandom(&mut bytes[filled..], rustix::rand::GetRandomFlags::empty())?;
    }
    Ok(hex::encode(bytes))
}

/// Opens a file below `root` without following any link on the way.
pub(crate) fn open_below(root: &Path, relative: &Path) -> io::Result<File> {
    let root = sys::openat(CWD, root, FOLDER, Mode::empty())?;
    let file = File::from(sys::openat2(
        root,
        relative,
        FILE,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    Ok(file)
}

fn open_folder_below(root: &Path, relative: &Path) -> io::Result<OwnedFd> {
    let root = sys::openat(CWD, root, FOLDER, Mode::empty())?;
    if relative.as_os_str().is_empty() {
        return Ok(root);
    }
    Ok(sys::openat2(
        root,
        relative,
        FOLDER,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?)
}

/// Names and kinds of what is in a folder, sorted.
fn entries(folder: &OwnedFd) -> io::Result<Vec<(Box<CStr>, FileType)>> {
    let mut found = Vec::new();
    for entry in Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        let kind = match entry.file_type() {
            FileType::Unknown => {
                let stat = sys::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
                FileType::from_raw_mode(stat.st_mode)
            }
            kind => kind,
        };
        found.push((Box::<CStr>::from(name), kind));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// What a folder holds, read into memory. Links are kept as the text `-> target`.
pub(crate) type Contents = BTreeMap<String, Vec<u8>>;

/// More than this isn't a profile.
const MOST_BYTES: u64 = 256 * 1024 * 1024;
const MOST_FILES: usize = 20_000;

/// Reads every file in `relative` below `root`, without `.git`. An absent folder is empty.
pub(crate) fn read_below(root: &Path, relative: &Path) -> Result<Contents> {
    let what = || format!("Can't read {}", root.join(relative).display());
    let folder = match open_folder_below(root, relative) {
        Ok(folder) => folder,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Contents::new()),
        Err(e) => return Err(Error::io(what(), e)),
    };
    let mut contents = Contents::new();
    let mut room = MOST_BYTES;
    let mut open = vec![(String::new(), folder)];
    while let Some((prefix, folder)) = open.pop() {
        for (name, kind) in entries(&folder).map_err(|e| Error::io(what(), e))? {
            let path = format!("{prefix}{}", name.to_string_lossy());
            if prefix.is_empty() && name.to_bytes() == b".git" {
                continue;
            }
            let read = match kind {
                FileType::Directory => {
                    sys::openat(&folder, &*name, FOLDER, Mode::empty()).map(|sub| {
                        open.push((format!("{path}/"), sub));
                        None
                    })
                }
                FileType::RegularFile => sys::openat(&folder, &*name, FILE, Mode::empty())
                    .map(|file| Some((File::from(file), Vec::new()))),
                FileType::Symlink => sys::readlinkat(&folder, &*name, Vec::new()).map(|target| {
                    let text = format!("-> {}", target.to_string_lossy());
                    contents.insert(path.clone(), text.into_bytes());
                    None
                }),
                _ => Ok(None),
            };
            match read {
                Ok(None) => {}
                Ok(Some((file, mut bytes))) => {
                    let length = file
                        .take(room + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| Error::io(what(), e))?;
                    if length as u64 > room || contents.len() >= MOST_FILES {
                        return Err(Error::refused(format!(
                            "{} holds too much for a profile.",
                            root.join(relative).display()
                        )));
                    }
                    room -= length as u64;
                    contents.insert(path, bytes);
                }
                // Someone removed or replaced it while we looked. The next look will tell.
                Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => {}
                Err(e) => return Err(Error::io(what(), e)),
            }
        }
    }
    Ok(contents)
}

/// Copies a folder into `to`, which may exist. Links stay links, pipes and devices are left out.
/// Refuses to write through a link that is already in `to`.
pub(crate) fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    let source = open_folder_below(from, Path::new("")).map_err(Error::reading(from))?;
    make_folder(CWD, to.as_os_str()).map_err(Error::writing(to))?;
    let target =
        sys::openat(CWD, to, FOLDER, Mode::empty()).map_err(|e| Error::writing(to)(e.into()))?;
    let mut open = vec![(source, target, to.to_path_buf())];
    while let Some((source, target, place)) = open.pop() {
        for (name, kind) in entries(&source).map_err(Error::reading(from))? {
            let path = place.join(OsStr::from_bytes(name.to_bytes()));
            let copied: io::Result<()> = (|| {
                match kind {
                    FileType::Directory => {
                        let below = sys::openat(&source, &*name, FOLDER, Mode::empty())?;
                        make_folder(&target, OsStr::from_bytes(name.to_bytes()))?;
                        let into = sys::openat(&target, &*name, FOLDER, Mode::empty())?;
                        open.push((below, into, path.clone()));
                    }
                    FileType::RegularFile => {
                        let mut file =
                            File::from(sys::openat(&source, &*name, FILE, Mode::empty())?);
                        let runs = file.metadata()?.permissions();
                        let new = OFlags::WRONLY
                            | OFlags::CREATE
                            | OFlags::EXCL
                            | OFlags::NOFOLLOW
                            | OFlags::CLOEXEC;
                        let mut copy =
                            File::from(sys::openat(&target, &*name, new, Mode::from(0o600))?);
                        io::copy(&mut file, &mut copy)?;
                        // Whether it can be run is all that Git remembers, so it is all that counts here.
                        use std::os::unix::fs::PermissionsExt;
                        let mode = if runs.mode() & 0o100 != 0 {
                            0o755
                        } else {
                            0o644
                        };
                        copy.set_permissions(fs::Permissions::from_mode(mode))?;
                    }
                    FileType::Symlink => {
                        let to = sys::readlinkat(&source, &*name, Vec::new())?;
                        sys::symlinkat(&*to, &target, &*name)?;
                    }
                    _ => {}
                }
                Ok(())
            })();
            copied.map_err(Error::writing(&path))?;
        }
    }
    Ok(())
}

fn make_folder(parent: impl AsFd, name: &OsStr) -> io::Result<()> {
    match sys::mkdirat(parent, name, Mode::from(0o755)) {
        Ok(()) | Err(Errno::EXIST) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Removes a folder with everything in it, also what a program has made read-only. Links are removed, not followed.
pub(crate) fn remove_folder(path: &Path) -> Result<()> {
    let failed = |e| Error::io(format!("Can't remove {}", path.display()), e);
    match fs::remove_dir_all(path) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) if e.kind() != io::ErrorKind::PermissionDenied => return Err(failed(e)),
        Err(_) => {}
    }
    open_up(path).map_err(failed)?;
    fs::remove_dir_all(path).map_err(failed)
}

/// Makes every folder writable for its owner.
fn open_up(path: &Path) -> io::Result<()> {
    let all = Mode::from(0o700);
    // The mode is changed through a handle that can't be a link.
    let handle = |parent: rustix::fd::BorrowedFd<'_>, name: &CStr| -> io::Result<OwnedFd> {
        let place = sys::openat(
            parent,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        sys::chmod(
            format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&place)),
            all,
        )?;
        Ok(sys::openat(parent, name, FOLDER, Mode::empty())?)
    };
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut open = vec![handle(CWD, &name)?];
    while let Some(folder) = open.pop() {
        for (name, kind) in entries(&folder)? {
            if kind == FileType::Directory {
                open.push(handle(folder.as_fd(), &name)?);
            }
        }
    }
    Ok(())
}

/// The size and SHA-256 of a file.
#[cfg(feature = "cases")]
pub(crate) fn hash_file(path: &Path) -> io::Result<(u64, [u8; 32])> {
    use sha2::Digest;
    let mut file = File::open(path)?;
    let mut hash = sha2::Sha256::new();
    let mut size = 0;
    let mut chunk = vec![0; 256 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok((size, hash.finalize().into())),
            Ok(n) => {
                size += n as u64;
                hash.update(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Sets the time of everything in a folder, so that a picture with dates in it looks the same every day.
pub(crate) fn set_times(path: &Path, seconds: i64, nanoseconds: i64) -> Result<()> {
    let time = rustix::time::Timespec {
        tv_sec: seconds,
        tv_nsec: nanoseconds,
    };
    let times = sys::Timestamps {
        last_access: time,
        last_modification: time,
    };
    let root = open_folder_below(path, Path::new("")).map_err(Error::writing(path))?;
    let mut open = vec![root];
    while let Some(folder) = open.pop() {
        for (name, kind) in entries(&folder).map_err(Error::writing(path))? {
            if kind == FileType::Directory {
                let below = sys::openat(&folder, &*name, FOLDER, Mode::empty())
                    .map_err(|e| Error::writing(path)(e.into()))?;
                open.push(below);
            }
            sys::utimensat(&folder, &*name, &times, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|e| Error::writing(path)(e.into()))?;
        }
    }
    sys::utimensat(CWD, path, &times, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| Error::writing(path)(e.into()))
}

/// Tells when something in one of these folders changes.
pub(crate) struct Watcher {
    inotify: OwnedFd,
}

impl Watcher {
    pub fn new() -> io::Result<Watcher> {
        Ok(Watcher {
            inotify: inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?,
        })
    }

    pub fn add(&self, folder: &Path) -> io::Result<()> {
        use inotify::WatchFlags as W;
        inotify::add_watch(
            &self.inotify,
            folder,
            W::CREATE
                | W::MOVED_TO
                | W::MOVED_FROM
                | W::DELETE
                | W::CLOSE_WRITE
                | W::ONLYDIR
                | W::DONT_FOLLOW,
        )?;
        Ok(())
    }

    /// Adds a folder and the ones in it.
    pub fn add_all(&self, folder: &Path) -> io::Result<()> {
        let mut open = vec![folder.to_path_buf()];
        while let Some(folder) = open.pop() {
            match self.add(&folder) {
                Ok(()) => {}
                // A link, for example. Whether it changes shows in the folder it is in.
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        || e.kind() == io::ErrorKind::NotADirectory =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
            for entry in fs::read_dir(&folder)?.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) && entry.file_name() != ".git" {
                    open.push(entry.path());
                }
            }
        }
        Ok(())
    }

    /// Forgets what has happened so far.
    fn drain(&self) {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        while reader.next().is_ok() {}
    }
}

impl AsFd for Watcher {
    fn as_fd(&self) -> rustix::fd::BorrowedFd<'_> {
        self.inotify.as_fd()
    }
}

/// Waits until one of these is readable. `false`: the deadline has passed.
pub(crate) fn wait_for(fds: &[rustix::fd::BorrowedFd<'_>], deadline: Instant) -> io::Result<bool> {
    let mut polled: Vec<PollFd<'_>> = fds
        .iter()
        .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN))
        .collect();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match poll(&mut polled, Some(&timespec(left))) {
            Ok(0) if left.is_zero() => return Ok(false),
            // Rounding can end the sleep a moment early.
            Ok(0) | Err(Errno::INTR) => {}
            Ok(_) => return Ok(true),
            Err(e) => return Err(e.into()),
        }
    }
}

pub(crate) fn timespec(duration: Duration) -> rustix::time::Timespec {
    rustix::time::Timespec {
        tv_sec: i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(duration.subsec_nanos()),
    }
}

/// Tries `look` now and after every change in `folders`, until it finds something or the deadline passes.
pub(crate) fn wait_until<T>(
    folders: &[PathBuf],
    deadline: Instant,
    mut look: impl FnMut() -> Result<Option<T>>,
) -> Result<Option<T>> {
    let watching = |e| Error::io("Can't watch for changes", e);
    loop {
        // Watching starts before looking, so that nothing falls in between.
        let watcher = Watcher::new().map_err(watching)?;
        for folder in folders {
            watcher.add_all(folder).map_err(watching)?;
        }
        if let Some(found) = look()? {
            return Ok(Some(found));
        }
        if !wait_for(&[watcher.as_fd()], deadline).map_err(watching)? {
            return look();
        }
        watcher.drain();
    }
}

/// For tests: the text of a file, once something has been written to it.
#[cfg(test)]
pub(crate) fn wait_for_text(path: &Path) -> String {
    let folder = path.parent().unwrap().to_path_buf();
    let watcher = Watcher::new().unwrap();
    inotify::add_watch(
        &watcher.inotify,
        &folder,
        inotify::WatchFlags::MODIFY | inotify::WatchFlags::CREATE,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text;
        }
        assert!(
            wait_for(&[watcher.as_fd()], deadline).unwrap(),
            "nothing in {}",
            path.display()
        );
        watcher.drain();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn copies_links_as_links_and_nothing_behind_them() {
        let all = tempfile::tempdir().unwrap();
        let (from, to) = (all.path().join("from"), all.path().join("to"));
        fs::create_dir_all(from.join("a/b")).unwrap();
        fs::write(from.join("a/run"), "#!").unwrap();
        fs::set_permissions(from.join("a/run"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(all.path().join("secret"), "s").unwrap();
        symlink("../../secret", from.join("a/link")).unwrap();
        sys::mkfifoat(CWD, from.join("pipe"), Mode::from(0o600)).unwrap();
        copy_folder(&from, &to).unwrap();
        assert!(to.join("a/b").is_dir());
        assert_eq!(
            fs::read_link(to.join("a/link")).unwrap(),
            Path::new("../../secret")
        );
        let mode = fs::metadata(to.join("a/run")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(!to.join("pipe").exists());
    }

    #[test]
    fn never_writes_through_a_link_in_the_target() {
        let all = tempfile::tempdir().unwrap();
        let (from, to, outside) = (
            all.path().join("from"),
            all.path().join("to"),
            all.path().join("outside"),
        );
        fs::create_dir_all(from.join("folder")).unwrap();
        fs::write(from.join("folder/file"), "new").unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, to.join("folder")).unwrap();
        assert!(copy_folder(&from, &to).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn reads_below_a_folder_and_not_through_links() {
        let all = tempfile::tempdir().unwrap();
        let home = all.path().join("home");
        fs::create_dir_all(home.join("real/.git")).unwrap();
        fs::write(home.join("real/.git/config"), "x").unwrap();
        fs::write(home.join("real/doma.toml"), "schema = 1").unwrap();
        fs::write(all.path().join("secret"), "s").unwrap();
        symlink("../../secret", home.join("real/link")).unwrap();
        symlink("real", home.join("fake")).unwrap();
        let contents = read_below(&home, Path::new("real")).unwrap();
        let names: Vec<_> = contents.keys().collect();
        assert_eq!(names, ["doma.toml", "link"]);
        assert_eq!(contents["link"], b"-> ../../secret");
        assert!(read_below(&home, Path::new("fake")).is_err());
        assert!(read_below(&home, Path::new("../..")).is_err());
        assert!(read_below(&home, Path::new("absent")).unwrap().is_empty());
        assert!(open_below(&home, Path::new("real/link")).is_err());
        assert!(open_below(&home, Path::new("fake/doma.toml")).is_err());
        assert!(open_below(&home, Path::new("real/doma.toml")).is_ok());
    }

    #[test]
    fn opening_a_pipe_does_not_wait() {
        let all = tempfile::tempdir().unwrap();
        sys::mkfifoat(CWD, all.path().join("pipe"), Mode::from(0o600)).unwrap();
        assert!(open_below(all.path(), Path::new("pipe")).is_err());
        assert!(read_below(all.path(), Path::new("")).unwrap().is_empty());
    }

    #[test]
    fn removes_what_was_made_read_only_and_nothing_behind_links() {
        let all = tempfile::tempdir().unwrap();
        let (gone, outside) = (all.path().join("gone"), all.path().join("outside"));
        fs::create_dir_all(gone.join("a/b")).unwrap();
        fs::write(gone.join("a/b/file"), "").unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("stays"), "").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o500)).unwrap();
        symlink(&outside, gone.join("a/link")).unwrap();
        for folder in ["a/b", "a", ""] {
            fs::set_permissions(gone.join(folder), fs::Permissions::from_mode(0o000)).ok();
        }
        remove_folder(&gone).unwrap();
        assert!(!gone.exists());
        assert!(outside.join("stays").exists());
        let mode = fs::metadata(&outside).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o500);
        remove_folder(&gone).unwrap();
    }

    #[test]
    fn a_change_ends_the_wait() {
        let all = tempfile::tempdir().unwrap();
        let folder = all.path().to_path_buf();
        let file = folder.join("deep/file");
        fs::create_dir(folder.join("deep")).unwrap();
        let writer = std::thread::spawn({
            let file = file.clone();
            move || fs::write(file, "there").unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        let found = wait_until(std::slice::from_ref(&folder), deadline, || {
            Ok(fs::read_to_string(&file).ok().filter(|t| !t.is_empty()))
        })
        .unwrap();
        assert_eq!(found.as_deref(), Some("there"));
        writer.join().unwrap();
        let never: Option<()> = wait_until(&[folder], Instant::now(), || Ok(None)).unwrap();
        assert_eq!(never, None);
    }
}
