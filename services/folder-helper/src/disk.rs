//! Small steps on the disk that can't be led astray.
//!
//! The helper is root and works in folders that belong to somebody else, who can swap a folder for a link at any
//! moment. So nothing here takes a whole path: every step starts at an open folder, and the kernel itself refuses
//! links, `..` and other file systems on the way (`openat2`).

use crate::job::{Step, Steps};
use crate::path;
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{
    AtFlags, CWD, Dir, FileType, Gid, IFlags, Mode, OFlags, RenameFlags, ResolveFlags, StatxFlags,
    Uid,
};
use rustix::io::{self, Errno};
use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::path::Path;

/// The deepest nesting that is copied. A path through more than about 2000 folders can't be used by any program, and
/// every level holds two open folders.
pub const MAX_DEPTH: usize = 1000;

/// Whether a path may lead into another file system or a mounted folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mounts {
    Refuse,
    Cross,
}

/// Opens something below an open folder. Links and `..` are refused in every part of the path.
pub fn open(at: impl AsFd, relative: &[u8], flags: OFlags, mounts: Mounts) -> io::Result<OwnedFd> {
    let mut resolve =
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
    if mounts == Mounts::Refuse {
        resolve |= ResolveFlags::NO_XDEV;
    }
    let flags = flags | OFlags::CLOEXEC;
    let step = |at: BorrowedFd<'_>, part: &[u8], flags| {
        let part: &[u8] = if part.is_empty() { b"." } else { part };
        loop {
            match rustix::fs::openat2(at, part, flags, Mode::empty(), resolve) {
                Err(Errno::INTR | Errno::AGAIN) => continue,
                other => return other,
            }
        }
    };
    // A path inside a deep folder can be longer than what the kernel takes at once.
    let mut rest = relative;
    let mut held: Option<OwnedFd> = None;
    while rest.len() > 2048 {
        let cut = rest[..2048]
            .iter()
            .rposition(|b| *b == b'/')
            .ok_or(Errno::NAMETOOLONG)?;
        let from = held.as_ref().map_or(at.as_fd(), AsFd::as_fd);
        let next = step(
            from,
            &rest[..cut],
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        )?;
        held = Some(next);
        rest = &rest[cut + 1..];
    }
    step(held.as_ref().map_or(at.as_fd(), AsFd::as_fd), rest, flags)
}

/// Opens a folder for reading.
pub fn open_folder(at: impl AsFd, relative: &[u8], mounts: Mounts) -> io::Result<OwnedFd> {
    open(at, relative, OFlags::RDONLY | OFlags::DIRECTORY, mounts)
}

/// Opens one of the helper's own places by its full path. Never used with anything from outside.
pub fn open_own(path: &Path) -> io::Result<OwnedFd> {
    rustix::fs::openat(
        CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

/// Seconds and nanoseconds since 1970.
pub type Time = (i64, u32);
/// The device number of a file system. Every Btrfs subvolume has one of its own, and it differs from boot to boot.
pub type Device = (u32, u32);

/// What the disk knows about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub kind: FileType,
    pub device: Device,
    pub inode: u64,
    pub links: u32,
    /// Permission bits with setuid, setgid and sticky.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub node: Device,
    pub accessed: Time,
    pub modified: Time,
    /// Moves with every change, and no program can set it.
    pub changed: Time,
}

impl Stat {
    fn from(s: rustix::fs::Statx) -> Self {
        let mode = u32::from(s.stx_mode);
        Stat {
            kind: FileType::from_raw_mode(mode),
            device: (s.stx_dev_major, s.stx_dev_minor),
            inode: s.stx_ino,
            links: s.stx_nlink,
            mode: mode & 0o7777,
            uid: s.stx_uid,
            gid: s.stx_gid,
            size: s.stx_size,
            node: (s.stx_rdev_major, s.stx_rdev_minor),
            accessed: (s.stx_atime.tv_sec, s.stx_atime.tv_nsec),
            modified: (s.stx_mtime.tv_sec, s.stx_mtime.tv_nsec),
            changed: (s.stx_ctime.tv_sec, s.stx_ctime.tv_nsec),
        }
    }

    pub fn is_folder(&self) -> bool {
        self.kind == FileType::Directory
    }

    pub fn is_file(&self) -> bool {
        self.kind == FileType::RegularFile
    }

    /// Whether both are the same file or folder.
    pub fn same_place(&self, other: &Stat) -> bool {
        self.device == other.device && self.inode == other.inode
    }

    /// Whether nothing has happened to it in between: neither its content nor its owner, mode, name or attributes.
    pub fn untouched(&self, earlier: &Stat) -> bool {
        self.kind == earlier.kind
            && self.inode == earlier.inode
            && self.size == earlier.size
            && self.modified == earlier.modified
            && self.changed == earlier.changed
    }
}

/// Looks at something in a folder without following a link.
pub fn stat(folder: impl AsFd, name: &CStr) -> io::Result<Stat> {
    // DONT_SYNC keeps a dead network share from holding up the helper.
    let flags = AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT | AtFlags::STATX_DONT_SYNC;
    rustix::fs::statx(folder, name, flags, StatxFlags::BASIC_STATS).map(Stat::from)
}

/// Looks at something that is open.
pub fn stat_open(fd: impl AsFd) -> io::Result<Stat> {
    let flags = AtFlags::EMPTY_PATH | AtFlags::STATX_DONT_SYNC;
    rustix::fs::statx(fd, c"", flags, StatxFlags::BASIC_STATS).map(Stat::from)
}

/// Follows the links in `/proc/<pid>` that lead to what a program has open.
pub fn stat_held(folder: impl AsFd, name: &CStr) -> io::Result<Stat> {
    let flags = AtFlags::NO_AUTOMOUNT | AtFlags::STATX_DONT_SYNC;
    rustix::fs::statx(folder, name, flags, StatxFlags::BASIC_STATS).map(Stat::from)
}

/// `Ok(None)` if there is nothing with this name.
pub fn look(folder: impl AsFd, name: &CStr) -> io::Result<Option<Stat>> {
    match stat(folder, name) {
        Ok(s) => Ok(Some(s)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The names in a folder, sorted, without `.` and `..`.
pub fn names(folder: impl AsFd) -> io::Result<Vec<CString>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
    names.sort_unstable();
    Ok(names)
}

/// A name as the kernel takes it.
pub fn c_name(name: &[u8]) -> io::Result<CString> {
    CString::new(name).map_err(|_| Errno::INVAL)
}

/// Gives something another name. Fails with `EXIST` instead of replacing what is there.
pub fn rename_new(from: impl AsFd, name: &CStr, to: impl AsFd, new_name: &CStr) -> io::Result<()> {
    rustix::fs::renameat_with(from, name, to, new_name, RenameFlags::NOREPLACE)
}

/// Opens a folder of the helper's own, and makes it if it isn't there.
pub fn own_folder(at: impl AsFd, name: &str, mode: u32) -> io::Result<OwnedFd> {
    let name = c_name(name.as_bytes())?;
    match rustix::fs::mkdirat(&at, &*name, Mode::from_raw_mode(0o700)) {
        Ok(()) => {
            let folder = open_folder(&at, name.as_bytes(), Mounts::Cross)?;
            // Past the umask.
            rustix::fs::fchmod(&folder, Mode::from_raw_mode(mode))?;
            Ok(folder)
        }
        Err(Errno::EXIST) => open_folder(&at, name.as_bytes(), Mounts::Cross),
        Err(e) => Err(e),
    }
}

/// Writes a small file under a name of its own first. Returns that name, and the one that it is going to have.
fn write_new(
    folder: impl AsFd,
    name: &str,
    content: &[u8],
) -> io::Result<(CString, CString, std::fs::File)> {
    let name = c_name(name.as_bytes())?;
    let new = c_name(&[b".", name.as_bytes(), b".new"].concat())?;
    match rustix::fs::unlinkat(&folder, &*new, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => {}
        Err(e) => return Err(e),
    }
    let file = rustix::fs::openat(
        &folder,
        &*new,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let mut file = std::fs::File::from(file);
    if let Err(e) = file.write_all(content) {
        let _ = rustix::fs::unlinkat(&folder, &*new, AtFlags::empty());
        return Err(errno(e));
    }
    Ok((new, name, file))
}

/// Writes a small file in one step: a crash leaves the old one or the new one, never half of it.
pub fn write_whole(
    folder: impl AsFd,
    name: &str,
    content: &[u8],
    steps: &dyn Steps,
) -> io::Result<()> {
    let (new, name, file) = write_new(&folder, name, content)?;
    let written = file
        .sync_all()
        .map_err(errno)
        .and_then(|()| steps.at(Step::Saving))
        .and_then(|()| rustix::fs::renameat(&folder, &*new, &folder, &*name));
    if let Err(e) = written {
        // The old file is untouched. Half of a new one is of no use to anybody.
        let _ = rustix::fs::unlinkat(&folder, &*new, AtFlags::empty());
        return Err(e);
    }
    rustix::fs::fsync(&folder)?;
    steps.at(Step::Saved)
}

/// The same for several files, which wait for the disk only once. A crash can leave some of them new and others old.
pub fn write_together(
    folder: impl AsFd,
    files: &[(String, Vec<u8>)],
    steps: &dyn Steps,
) -> io::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let mut named = Vec::new();
    let mut write = || {
        for (name, content) in files {
            let (new, name, _) = write_new(&folder, name, content)?;
            named.push((new, name));
        }
        rustix::fs::syncfs(&folder)?;
        steps.at(Step::Saving)?;
        named
            .iter()
            .try_for_each(|(new, name)| rustix::fs::renameat(&folder, &**new, &folder, &**name))
    };
    if let Err(e) = write() {
        // Those that have their names already are whole, and aren't found by the others.
        for (new, _) in &named {
            let _ = rustix::fs::unlinkat(&folder, &**new, AtFlags::empty());
        }
        return Err(e);
    }
    rustix::fs::fsync(&folder)?;
    steps.at(Step::Saved)
}

/// Reads a small file of the helper's own. `Ok(None)` if there is none.
pub fn read_whole(folder: impl AsFd, name: &str, most: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match open(folder, name.as_bytes(), OFlags::RDONLY, Mounts::Cross) {
        Ok(file) => file,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut content = Vec::new();
    let read = std::fs::File::from(file)
        .take(most + 1)
        .read_to_end(&mut content)
        .map_err(errno)?;
    if read as u64 > most {
        return Err(Errno::FBIG);
    }
    Ok(Some(content))
}

/// The system's error number behind an error of the standard library.
pub fn errno(e: std::io::Error) -> Errno {
    Errno::from_io_error(&e).unwrap_or(Errno::IO)
}

/// Parts of a folder that a copy or a removal leaves alone, as paths below that folder.
#[derive(Debug, Clone, Default)]
pub struct Skip(HashSet<path::Rel>);

impl Skip {
    pub fn new(paths: impl IntoIterator<Item = path::Rel>) -> Self {
        Skip(paths.into_iter().collect())
    }

    /// Whether this very path is left alone.
    pub fn has(&self, relative: &[u8]) -> bool {
        self.0.contains(relative)
    }

    /// Whether something below this path is left alone, so that the folder has to stay for it.
    pub fn is_below(&self, relative: &[u8]) -> bool {
        self.0.iter().any(|kept| {
            relative.is_empty()
                || kept
                    .strip_prefix(relative)
                    .is_some_and(|rest| rest.first() == Some(&b'/'))
        })
    }
}

/// Removes something with everything in it. Never leaves the file system it is on, so a mounted folder in it is an
/// error and not a loss. Nothing there is fine.
pub fn remove(folder: impl AsFd, name: &CStr, steps: &dyn Steps) -> io::Result<()> {
    remove_except(folder, name, &Skip::default(), steps).map(|_| ())
}

/// Like [`remove`], but leaves some paths below it, together with the folders that lead there. Returns whether
/// everything is gone.
pub fn remove_except(
    folder: impl AsFd,
    name: &CStr,
    skip: &Skip,
    steps: &dyn Steps,
) -> io::Result<bool> {
    let Some(found) = look(&folder, name)? else {
        return Ok(true);
    };
    if !found.is_folder() {
        unlink(&folder, name, &found)?;
        steps.at(Step::Removing)?;
        return Ok(true);
    }
    let top = open_folder(&folder, name.to_bytes(), Mounts::Refuse)?;
    let mut work = Removal {
        top: &top,
        skip,
        steps,
        lifted: 0,
    };
    // A folder that is nested very deep moves to the top, and its turn comes in the next round.
    loop {
        let before = work.lifted;
        let empty = work.empty(&top, &mut Vec::new(), 0)?;
        if work.lifted == before {
            if empty {
                unlink(&folder, name, &found)?;
                steps.at(Step::Removing)?;
            }
            return Ok(empty);
        }
    }
}

struct Removal<'a> {
    top: &'a OwnedFd,
    skip: &'a Skip,
    steps: &'a dyn Steps,
    lifted: u64,
}

impl Removal<'_> {
    /// Empties a folder. Returns whether nothing is left.
    fn empty(&mut self, folder: &OwnedFd, at: &mut path::Rel, depth: usize) -> io::Result<bool> {
        let mut empty = true;
        // If this fails, so does the removal below, and with a better error.
        let _ = crate::btrfs::make_writable(folder.as_fd());
        for name in names(folder)? {
            let relative = path::join(at, name.to_bytes());
            if self.skip.has(&relative) {
                empty = false;
                continue;
            }
            let Some(found) = look(folder, &name)? else {
                continue;
            };
            if found.is_folder() {
                if depth >= 200 && !self.skip.is_below(&relative) {
                    self.lift(folder, &name)?;
                    continue;
                }
                let inner = open_folder(folder, name.to_bytes(), Mounts::Refuse)?;
                let mut inside = relative;
                if !self.empty(&inner, &mut inside, depth + 1)? {
                    empty = false;
                    continue;
                }
            }
            unlink(folder, &name, &found)?;
            self.steps.at(Step::Removing)?;
        }
        Ok(empty)
    }

    /// Moves a deep folder to the top, so that the depth of what a program made never matters.
    fn lift(&mut self, folder: &OwnedFd, name: &CStr) -> io::Result<()> {
        loop {
            self.lifted += 1;
            let new_name = c_name(format!(".doma-lifted-{}", self.lifted).as_bytes())?;
            match rename_new(folder, name, self.top, &new_name) {
                Err(Errno::EXIST) => continue,
                other => return other,
            }
        }
    }
}

/// Removes one name, with the "immutable" mark that root can take off.
fn unlink(folder: impl AsFd, name: &CStr, found: &Stat) -> io::Result<()> {
    let flags = if found.is_folder() {
        AtFlags::REMOVEDIR
    } else {
        AtFlags::empty()
    };
    match rustix::fs::unlinkat(&folder, name, flags) {
        Ok(()) | Err(Errno::NOENT) => return Ok(()),
        Err(Errno::PERM) => {}
        Err(e) => return Err(e),
    }
    let _ = loosen(folder.as_fd());
    if found.is_folder() || found.is_file() {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK;
        if let Ok(open) = open(&folder, name.to_bytes(), flags, Mounts::Refuse) {
            let _ = loosen(open.as_fd());
        }
    }
    match rustix::fs::unlinkat(&folder, name, flags) {
        Err(Errno::NOENT) => Ok(()),
        other => other,
    }
}

fn loosen(fd: BorrowedFd<'_>) -> io::Result<()> {
    let flags = rustix::fs::ioctl_getflags(fd)?;
    let fixed = IFlags::IMMUTABLE | IFlags::APPEND;
    if flags.intersects(fixed) {
        rustix::fs::ioctl_setflags(fd, flags - fixed)?;
    }
    Ok(())
}

/// Makes the folders on a path that aren't there yet, owned by this person and closed to others. Refuses links.
///
/// The parent may belong to somebody who renames things at the same moment. A new folder therefore gets its owner
/// through the open folder, and only if it is still the one that was made here.
pub fn make_folders(at: impl AsFd, relative: &[u8], uid: u32, gid: u32) -> io::Result<OwnedFd> {
    let mut folder = open_folder(&at, b"", Mounts::Cross)?;
    if relative.is_empty() {
        return Ok(folder);
    }
    for name in relative.split(|b| *b == b'/') {
        let c = c_name(name)?;
        folder = match open_folder(&folder, name, Mounts::Cross) {
            Ok(inner) => inner,
            Err(Errno::NOENT) => {
                match rustix::fs::mkdirat(&folder, &*c, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(e),
                }
                let inner = open_folder(&folder, name, Mounts::Refuse)?;
                let mine = rustix::process::geteuid().as_raw();
                if stat_open(&inner)?.uid == mine && names(&inner)?.is_empty() {
                    chown(&inner, uid, gid)?;
                }
                inner
            }
            Err(e) => return Err(e),
        };
    }
    Ok(folder)
}

/// Sets the owner of something open.
pub fn chown(fd: impl AsFd, uid: u32, gid: u32) -> io::Result<()> {
    rustix::fs::fchown(fd, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))
}

/// A name nobody has used: `notes.txt` becomes `notes 2.txt`, then `notes 3.txt`.
pub fn own_name(name: &[u8], number: u32) -> Vec<u8> {
    // The dot of `.bashrc` begins a name and no ending.
    let dot = name.iter().rposition(|b| *b == b'.').filter(|at| *at > 0);
    let (stem, ending) = name.split_at(dot.unwrap_or(name.len()));
    // An "ending" with a space or of great length is part of a sentence.
    let (stem, ending) = if ending.len() > 16 || ending.contains(&b' ') {
        (name, &[][..])
    } else {
        (stem, ending)
    };
    let number = format!(" {number}");
    let mut stem = &stem[..stem.len().min(255 - number.len() - ending.len())];
    // Don't cut a letter in half.
    if std::str::from_utf8(name).is_ok() {
        while std::str::from_utf8(stem).is_err() {
            stem = &stem[..stem.len() - 1];
        }
    }
    [stem, number.as_bytes(), ending].concat()
}

/// A random name for something that is on its way.
pub fn fresh_id() -> io::Result<String> {
    // Every read of this file gives a new random number.
    let text = std::fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(errno)?;
    Ok(text.chars().filter(char::is_ascii_hexdigit).collect())
}

/// Lets this process hold as many open files as the system allows. A deep folder needs two for every level.
pub fn raise_open_files() {
    use rustix::process::{Resource, getrlimit, setrlimit};
    let mut limit = getrlimit(Resource::Nofile);
    limit.current = limit.maximum;
    if let Err(e) = setrlimit(Resource::Nofile, limit) {
        tracing::warn!("The limit for open files can't be raised: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::NoSteps;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};

    fn folder() -> (tempfile::TempDir, OwnedFd) {
        let dir = tempfile::tempdir().unwrap();
        let fd = open_own(dir.path()).unwrap();
        (dir, fd)
    }

    #[test]
    fn links_are_refused_in_every_part() {
        let (dir, fd) = folder();
        let p = dir.path();
        fs::create_dir_all(p.join("real/inner")).unwrap();
        symlink("real", p.join("link")).unwrap();
        symlink("/etc", p.join("real/etc")).unwrap();
        assert!(open_folder(&fd, b"real/inner", Mounts::Refuse).is_ok());
        for bad in [&b"link"[..], b"link/inner", b"real/etc"] {
            assert_eq!(
                open_folder(&fd, bad, Mounts::Refuse).unwrap_err(),
                Errno::LOOP
            );
        }
        for bad in [&b".."[..], b"real/../..", b"/etc"] {
            assert_eq!(
                open_folder(&fd, bad, Mounts::Refuse).unwrap_err(),
                Errno::XDEV
            );
        }
    }

    #[test]
    fn paths_longer_than_the_kernel_takes() {
        let (_dir, fd) = folder();
        let mut path = Vec::new();
        let mut at = fd.try_clone().unwrap();
        for _ in 0..60 {
            let name = [b'n'; 200];
            rustix::fs::mkdirat(&at, &name[..], Mode::from_raw_mode(0o700)).unwrap();
            at = open_folder(&at, &name, Mounts::Refuse).unwrap();
            path = crate::path::join(&path, &name);
        }
        assert!(path.len() > 8192);
        let found = open_folder(&fd, &path, Mounts::Refuse).unwrap();
        assert!(
            stat_open(&found)
                .unwrap()
                .same_place(&stat_open(&at).unwrap())
        );
        remove(&fd, &c_name(&[b'n'; 200]).unwrap(), &NoSteps).unwrap();
        assert!(names(&fd).unwrap().is_empty());
    }

    #[test]
    fn removes_any_depth() {
        let (_dir, fd) = folder();
        rustix::fs::mkdirat(&fd, c"deep", Mode::from_raw_mode(0o700)).unwrap();
        let mut at = open_folder(&fd, b"deep", Mounts::Refuse).unwrap();
        for _ in 0..3000 {
            rustix::fs::mkdirat(&at, c"d", Mode::from_raw_mode(0o700)).unwrap();
            at = open_folder(&at, b"d", Mounts::Refuse).unwrap();
        }
        drop(at);
        remove(&fd, c"deep", &NoSteps).unwrap();
        assert!(names(&fd).unwrap().is_empty());
        // Nothing there is fine too.
        remove(&fd, c"deep", &NoSteps).unwrap();
    }

    #[test]
    fn removal_never_follows_a_link() {
        let (dir, fd) = folder();
        let p = dir.path();
        fs::create_dir_all(p.join("precious")).unwrap();
        fs::write(p.join("precious/file"), "x").unwrap();
        fs::create_dir(p.join("doomed")).unwrap();
        symlink("../precious", p.join("doomed/link")).unwrap();
        symlink("precious", p.join("link")).unwrap();
        remove(&fd, c"doomed", &NoSteps).unwrap();
        remove(&fd, c"link", &NoSteps).unwrap();
        assert_eq!(fs::read(p.join("precious/file")).unwrap(), b"x");
    }

    #[test]
    fn removal_leaves_what_is_kept() {
        let (dir, fd) = folder();
        let p = dir.path();
        fs::create_dir_all(p.join("Sample/Work/Projects/film")).unwrap();
        fs::create_dir_all(p.join("Sample/Work/old/deeper")).unwrap();
        fs::write(p.join("Sample/Work/Projects/film/a"), "x").unwrap();
        fs::write(p.join("Sample/Work/note"), "x").unwrap();
        let skip = Skip::new([b"Work/Projects".to_vec()]);
        assert!(!remove_except(&fd, c"Sample", &skip, &NoSteps).unwrap());
        assert!(p.join("Sample/Work/Projects/film/a").exists());
        assert!(!p.join("Sample/Work/note").exists());
        assert!(!p.join("Sample/Work/old").exists());
    }

    #[test]
    fn removes_a_read_only_snapshot_with_a_folder_in_it() {
        let (dir, _) = folder();
        let run = |args: &[&str]| {
            std::process::Command::new("btrfs")
                .args(args)
                .current_dir(dir.path())
                .output()
                .is_ok_and(|o| o.status.success())
        };
        if !run(&["subvolume", "create", "made"]) {
            eprintln!("left out: the temporary folder isn't on Btrfs");
            return;
        }
        fs::create_dir_all(dir.path().join("made/inner")).unwrap();
        fs::write(dir.path().join("made/inner/file"), "x").unwrap();
        assert!(run(&["property", "set", "made", "ro", "true"]));
        let fd = open_own(dir.path()).unwrap();
        remove(&fd, c"made", &NoSteps).unwrap();
        assert!(names(&fd).unwrap().is_empty());
    }

    #[test]
    fn a_file_is_replaced_in_one_step() {
        let (dir, fd) = folder();
        write_whole(&fd, "list.json", b"one", &NoSteps).unwrap();
        let first = fs::metadata(dir.path().join("list.json")).unwrap();
        write_whole(&fd, "list.json", b"two", &NoSteps).unwrap();
        let second = fs::metadata(dir.path().join("list.json")).unwrap();
        assert_ne!(first.ino(), second.ino());
        assert_eq!(second.mode() & 0o777, 0o600);
        assert_eq!(read_whole(&fd, "list.json", 10).unwrap().unwrap(), b"two");
        assert_eq!(read_whole(&fd, "list.json", 2).unwrap_err(), Errno::FBIG);
        assert!(read_whole(&fd, "other", 10).unwrap().is_none());
    }

    #[test]
    fn names_of_their_own() {
        let name = |n: &str, i| String::from_utf8(own_name(n.as_bytes(), i)).unwrap();
        assert_eq!(name("notes.txt", 2), "notes 2.txt");
        assert_eq!(name("notes.txt", 10), "notes 10.txt");
        assert_eq!(name("Projects", 2), "Projects 2");
        assert_eq!(name(".bashrc", 2), ".bashrc 2");
        assert_eq!(
            name("Dr. Miller and friends", 2),
            "Dr. Miller and friends 2"
        );
        let long = "ä".repeat(125) + ".txt";
        let new = name(&long, 2);
        assert!(new.len() <= 255 && new.ends_with("ä 2.txt"), "{new}");
        assert_eq!(own_name(b"\xff\xfe.txt", 2), b"\xff\xfe 2.txt");
    }

    #[test]
    fn makes_missing_folders_but_no_detours() {
        let (dir, fd) = folder();
        let me = rustix::process::geteuid().as_raw();
        let group = rustix::process::getegid().as_raw();
        make_folders(&fd, b"a/b/c", me, group).unwrap();
        assert_eq!(
            fs::metadata(dir.path().join("a/b/c")).unwrap().mode() & 0o777,
            0o700
        );
        symlink("/tmp", dir.path().join("a/out")).unwrap();
        assert_eq!(
            make_folders(&fd, b"a/out/x", me, group).unwrap_err(),
            Errno::LOOP
        );
    }
}
