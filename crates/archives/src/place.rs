//! The folder that an archive is unpacked into. Nothing gets out of it.
//!
//! Every path is opened by the kernel with `RESOLVE_BENEATH` and without following any link, so even a link that somebody else
//! puts there in the meantime leads nowhere. What an archive says about links is only remembered at first: they are made when
//! the last file is written.

use crate::{Error, MOST_FILES, Progress, Report, Tell, names};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags, Timespec, Timestamps, UTIME_OMIT};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const BLOCK: usize = 256 << 10;
/// How much is written before the next look at how much room there is.
const LOOK: u64 = 32 << 20;
/// The same for files, because empty ones need room, too.
const LOOK_FILES: u64 = 2000;
/// So many files with the same name get one of their own.
const MOST_NAMESAKES: u32 = 100;

/// Something in an archive.
#[derive(Debug, Clone, Default)]
pub struct Item {
    /// As the archive has it, with slashes.
    pub name: Vec<u8>,
    /// The rights, if it knows any.
    pub mode: Option<u32>,
    /// Seconds since 1970.
    pub changed: Option<i64>,
    /// What it says about the length of its content.
    pub size: Option<u64>,
}

pub enum What<'a> {
    Folder,
    File(&'a mut dyn Read),
    /// Where it leads.
    Link(Vec<u8>),
    /// Another name for a file that was there before.
    Twin(Vec<u8>),
    /// A device, a pipe or a socket.
    Odd,
}

/// Why something ends early.
#[derive(Debug)]
pub enum Halt {
    /// For good.
    Over(Error),
    /// The content of this one can't be read. It is gone, and what came before is whole.
    Broken,
}

impl From<Error> for Halt {
    fn from(e: Error) -> Self {
        Halt::Over(e)
    }
}

impl From<Errno> for Halt {
    fn from(e: Errno) -> Self {
        Halt::Over(e.into())
    }
}

/// Why something doesn't get its place.
enum No {
    /// It is left out, and the rest goes on.
    Leave(&'static str),
    Halt(Halt),
}

impl From<Halt> for No {
    fn from(halt: Halt) -> Self {
        No::Halt(halt)
    }
}

impl From<Error> for No {
    fn from(e: Error) -> Self {
        No::Halt(e.into())
    }
}

impl From<Errno> for No {
    fn from(e: Errno) -> Self {
        match e {
            // The name of a folder on its way is that of a file.
            Errno::NOTDIR | Errno::LOOP | Errno::XDEV => {
                No::Leave("a file has the name of its folder")
            }
            Errno::NAMETOOLONG => No::Leave("its name is too long"),
            Errno::INVAL | Errno::ILSEQ => No::Leave("this drive doesn't take its name"),
            e => No::Halt(e.into()),
        }
    }
}

pub struct Place<'a> {
    pub(crate) root: OwnedFd,
    pub report: Report,
    pub progress: Progress,
    tell: Tell<'a>,
    /// The folder of the last file. The next one is nearly always beside it.
    near: Option<(PathBuf, OwnedFd)>,
    links: Vec<(Vec<Vec<u8>>, Vec<u8>)>,
    /// Folders with the time and rights they get once nothing is written into them any more.
    folders: Vec<(PathBuf, Option<i64>, u32)>,
    /// The next number for files that share a name.
    namesakes: HashMap<PathBuf, u32>,
    seen: u64,
    written: u64,
    most: Option<u64>,
    reserve: u64,
    /// When to look for room again: after so many bytes, and so many files.
    look: (u64, u64),
    block: Vec<u8>,
    now: i64,
    /// It is a part of a whole system, as in a package: a link that begins with a slash leads to something in here, and a single
    /// folder at the top stays where it is.
    is_system: bool,
}

impl<'a> Place<'a> {
    pub fn new(folder: &Path, most: Option<u64>, tell: Tell<'a>) -> Result<Self, Error> {
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let root = rustix::fs::open(folder, flags, Mode::empty())?;
        let space = rustix::fs::fstatvfs(&root)?;
        // The rest of the computer goes on needing some, and a small drive has less to spare.
        let reserve = (space.f_blocks * space.f_frsize / 20).min(512 << 20);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Ok(Place {
            root,
            report: Report::default(),
            progress: Progress::default(),
            tell,
            near: None,
            links: Vec::new(),
            folders: Vec::new(),
            namesakes: HashMap::new(),
            seen: 0,
            written: 0,
            most,
            reserve,
            look: (0, 0),
            block: vec![0; BLOCK],
            now: now.map_or(0, |now| now.as_secs().try_into().unwrap_or(i64::MAX)),
            is_system: false,
        })
    }

    /// What comes now are the files of a package. See `is_system`.
    pub fn of_a_system(mut self) -> Self {
        self.is_system = true;
        self
    }

    /// Whether so much fits, going by what an archive says about itself.
    pub fn expect(&mut self, files: u64, bytes: u64) -> Result<(), Error> {
        if files > MOST_FILES {
            return Err(Error::TooMany);
        }
        (self.progress.files, self.progress.bytes) = (files, bytes);
        let room = self.room()?;
        if bytes > room {
            let (needs, free) = (Some(bytes), room);
            return Err(Error::Full { needs, free });
        }
        Ok(())
    }

    /// Bytes that may still be written.
    fn room(&self) -> Result<u64, Error> {
        let space = rustix::fs::fstatvfs(&self.root)?;
        let free = (space.f_bavail * space.f_frsize).saturating_sub(self.reserve);
        let most = self.most.map(|most| most.saturating_sub(self.written));
        Ok(most.map_or(free, |most| most.min(free)))
    }

    /// Before so much is written.
    fn needs(&mut self, bytes: u64) -> Result<(), Error> {
        let may = self.most.is_none_or(|most| self.written + bytes <= most);
        if !may || self.written >= self.look.0 || self.seen >= self.look.1 {
            let free = self.room()?;
            if free < bytes.max(1) {
                return Err(Error::Full { needs: None, free });
            }
            self.look = (self.written + LOOK, self.seen + LOOK_FILES);
        }
        self.written += bytes;
        Ok(())
    }

    /// Leaves something out.
    pub fn leave(&mut self, name: &[u8], why: &str) {
        self.report.leave(name, why);
    }

    pub fn tell(&mut self) {
        (self.tell)(&self.progress);
    }

    /// Puts one thing where it belongs.
    pub fn put(&mut self, item: &Item, what: What) -> Result<(), Halt> {
        self.seen += 1;
        if self.seen > MOST_FILES {
            return Err(Error::TooMany.into());
        }
        match self.try_put(item, what) {
            Ok(()) => Ok(()),
            Err(No::Leave(why)) => {
                self.leave(&item.name, why);
                Ok(())
            }
            Err(No::Halt(halt)) => Err(halt),
        }
    }

    fn try_put(&mut self, item: &Item, what: What) -> Result<(), No> {
        let parts = names::parts(&item.name).map_err(No::Leave)?;
        let Some((name, above)) = parts.split_last() else {
            // The folder itself.
            return match what {
                What::Folder => Ok(()),
                _ => Err(No::Leave("it has no name")),
            };
        };
        self.progress.name = names::shown(name);
        match what {
            What::Folder => {
                self.needs(0)?;
                let path = joined(&parts);
                self.enter(&path)?;
                let mode = item.mode.map_or(0o755, |mode| mode & 0o755 | 0o700);
                self.folders.push((path, item.changed, mode));
            }
            What::File(content) => {
                self.needs(0)?;
                let folder = joined(above);
                self.enter(&folder)?;
                let file = self.create(&folder, name, item.mode)?;
                self.fill(&file.0, content, item.size).inspect_err(|_| {
                    // Half a file is worse than none.
                    if let Some((_, folder)) = &self.near {
                        let _ = rustix::fs::unlinkat(folder, &file.1, AtFlags::empty());
                    }
                })?;
                self.set_time(file.0.as_fd(), item.changed);
                self.report.files += 1;
                self.progress.files_done += 1;
                self.tell();
            }
            What::Link(to) => {
                let is_path = !to.is_empty() && !to.contains(&0) && to.len() < 4096;
                if !is_path {
                    return Err(No::Leave("it is a link that leads nowhere"));
                }
                let to = match to.strip_prefix(b"/") {
                    Some(inside) if self.is_system => {
                        [&b"../".repeat(above.len())[..], inside].concat()
                    }
                    _ => to,
                };
                self.links.push((parts, to));
            }
            What::Twin(of) => {
                self.needs(0)?;
                self.twin(name, above, &of, item)?;
                self.report.files += 1;
                self.progress.files_done += 1;
            }
            What::Odd => return Err(No::Leave("it is a device and no file")),
        }
        Ok(())
    }

    /// Opens a folder in here, and makes it first if it isn't there.
    fn enter(&mut self, path: &Path) -> Result<(), No> {
        if self.near.as_ref().is_some_and(|(near, _)| near == path) {
            return Ok(());
        }
        let folder = match beneath(self.root.as_fd(), path) {
            Err(Errno::NOENT) => {
                let mut way = PathBuf::new();
                for part in path {
                    way.push(part);
                    match rustix::fs::mkdirat(&self.root, &way, Mode::from_raw_mode(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(e) => return Err(e.into()),
                    }
                    // Whatever is there now has to be a folder, and not a way to somewhere else.
                    beneath(self.root.as_fd(), &way)?;
                }
                beneath(self.root.as_fd(), path)?
            }
            folder => folder?,
        };
        self.near = Some((path.to_owned(), folder));
        Ok(())
    }

    fn near(&self) -> BorrowedFd<'_> {
        self.near
            .as_ref()
            .map_or(self.root.as_fd(), |(_, folder)| folder.as_fd())
    }

    /// Runs this with the name, and with the next free one as long as something has it.
    fn named<T>(
        &mut self,
        folder: &Path,
        name: &[u8],
        make: impl Fn(BorrowedFd, &OsStr) -> Result<T, Errno>,
    ) -> Result<(T, Vec<u8>), No> {
        match make(self.near(), OsStr::from_bytes(name)) {
            Ok(made) => return Ok((made, name.to_vec())),
            Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        let path = folder.join(OsStr::from_bytes(name));
        loop {
            let number = self.namesakes.entry(path.clone()).or_insert(1);
            *number += 1;
            if *number > MOST_NAMESAKES {
                return Err(No::Leave("too many others have the same name"));
            }
            let next = numbered(name, *number);
            match make(self.near(), OsStr::from_bytes(&next)) {
                Ok(made) => return Ok((made, next)),
                Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn create(
        &mut self,
        folder: &Path,
        name: &[u8],
        mode: Option<u32>,
    ) -> Result<(File, Vec<u8>), No> {
        // Nobody but the owner may write to it, and it never runs as somebody else.
        let mode = Mode::from_raw_mode(mode.map_or(0o644, |mode| mode & 0o755 | 0o600));
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        self.named(folder, name, |near, name| {
            rustix::fs::openat(near, name, flags, mode).map(File::from)
        })
    }

    fn fill(
        &mut self,
        mut file: &File,
        content: &mut dyn Read,
        size: Option<u64>,
    ) -> Result<(), Halt> {
        let mut block = std::mem::take(&mut self.block);
        let mut length = 0;
        let result = loop {
            let read = match content.read(&mut block) {
                Ok(0) if size.is_some_and(|size| length < size) => {
                    break Err(Halt::Broken);
                }
                Ok(0) => break Ok(()),
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break Err(Halt::Broken),
            };
            if let Err(e) = self.needs(read as u64) {
                break Err(e.into());
            }
            if let Err(e) = file.write_all(&block[..read]) {
                break Err(Halt::Over(e.into()));
            }
            length += read as u64;
            if size.is_some() {
                self.progress.bytes_done += read as u64;
            }
            self.tell();
        };
        self.block = block;
        result
    }

    fn twin(&mut self, name: &[u8], above: &[Vec<u8>], of: &[u8], item: &Item) -> Result<(), No> {
        const GONE: No = No::Leave("the file it is another name for isn't there");
        let of = names::parts(of).map_err(No::Leave)?;
        let Some((first, folder)) = of.split_last() else {
            return Err(GONE);
        };
        let from = beneath(self.root.as_fd(), &joined(folder)).map_err(|_| GONE)?;
        let first = OsStr::from_bytes(first);
        let stat = rustix::fs::statat(&from, first, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| GONE)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(GONE);
        }
        let folder = joined(above);
        self.enter(&folder)?;
        let linked = self.named(&folder, name, |near, name| {
            rustix::fs::linkat(&from, first, near, name, AtFlags::empty())
        });
        match linked {
            Err(No::Halt(Halt::Over(Error::Disk(_)))) => {}
            linked => return linked.map(|_| ()),
        }
        // Not every drive has files with two names. There, it is a copy.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut content = File::from(rustix::fs::openat(&from, first, flags, Mode::empty())?);
        let (file, _) = self.create(&folder, name, Some(stat.st_mode))?;
        self.fill(&file, &mut content, None)?;
        self.set_time(file.as_fd(), item.changed);
        Ok(())
    }

    fn set_time(&self, file: BorrowedFd, changed: Option<i64>) {
        if let Some(times) = self.times(changed) {
            // A drive that can't keep it is no reason to stop.
            let _ = rustix::fs::futimens(file, &times);
        }
    }

    /// Nothing was changed before 1970, or will be tomorrow.
    fn times(&self, changed: Option<i64>) -> Option<Timestamps> {
        let changed = changed.filter(|changed| *changed > 0)?;
        let time = |tv_sec, tv_nsec| Timespec { tv_sec, tv_nsec };
        Some(Timestamps {
            last_access: time(0, UTIME_OMIT),
            last_modification: time(changed.min(self.now), 0),
        })
    }

    /// Makes the links, and gives folders their times.
    pub fn finish(mut self) -> Result<Report, Error> {
        let links = std::mem::take(&mut self.links);
        let mut made = Vec::new();
        for (parts, to) in links {
            let Some((name, above)) = parts.split_last() else {
                continue;
            };
            let folder = joined(above);
            let result = self.needs(0).map_err(Halt::Over).map_err(No::Halt);
            let result = result.and_then(|()| self.enter(&folder));
            let result = result.and_then(|()| {
                self.named(&folder, name, |near, name| {
                    rustix::fs::symlinkat(OsStr::from_bytes(&to), near, name)
                })
            });
            match result {
                Ok((_, name)) => made.push((folder.join(OsStr::from_bytes(&name)), to)),
                Err(No::Leave(why)) => self.leave(&parts.join(&b'/'), why),
                Err(No::Halt(Halt::Over(full @ (Error::Full { .. } | Error::TooMany)))) => {
                    return Err(full);
                }
                Err(No::Halt(_)) => {
                    self.leave(&parts.join(&b'/'), "this drive doesn't take links");
                }
            }
        }
        self.keep_links_inside(made)?;
        for (path, changed, mode) in self.folders.iter().rev() {
            // Open, and not by their names: the limits of this process hold only what is opened (see `limits.rs`).
            let Ok(folder) = open_beneath(self.root.as_fd(), path, OFlags::RDONLY) else {
                continue;
            };
            self.set_time(folder.as_fd(), *changed);
            if *mode != 0o755 {
                let _ = rustix::fs::fchmod(&folder, Mode::from_raw_mode(*mode));
            }
        }
        self.tell();
        Ok(self.report)
    }

    /// Follows every link once all of them are there, and removes those that lead out. One alone can look harmless and lead out
    /// through another one, so only the kernel can tell.
    fn keep_links_inside(&mut self, mut made: Vec<(PathBuf, Vec<u8>)>) -> Result<(), Error> {
        // Without one of them, the folder beside it can be the only thing at the top, and then the others have less room.
        while !made.is_empty() {
            let gone = self.remove_links_that_lead_out(&made)?;
            if gone.is_empty() {
                break;
            }
            made.retain(|(path, _)| !gone.contains(path));
        }
        Ok(())
    }

    fn remove_links_that_lead_out(
        &mut self,
        made: &[(PathBuf, Vec<u8>)],
    ) -> Result<HashSet<PathBuf>, Error> {
        // A single folder at the top is all that will be left of this place.
        let top = match self.is_system {
            true => None,
            false => self.only_folder()?,
        };
        let around = beneath(self.root.as_fd(), top.as_deref().unwrap_or(Path::new("")))?;
        let mut left = Vec::new();
        for (path, to) in made {
            let inside = match &top {
                Some(top) => path.strip_prefix(top).unwrap_or(path),
                None => path,
            };
            let flags = OFlags::PATH | OFlags::CLOEXEC;
            let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;
            let result = open_again(around.as_fd(), inside, flags, resolve);
            let why = match result {
                Ok(_) => continue,
                // It leads to something that isn't there, but would be inside.
                Err(Errno::NOENT) if stays_inside(inside, to) => continue,
                Err(Errno::LOOP) => "it is a link that leads in a circle",
                Err(_) => "it is a link that leads out of the folder",
            };
            left.push((path, why));
        }
        for (path, why) in &left {
            rustix::fs::unlinkat(&self.root, *path, AtFlags::empty())?;
            self.report.leave(path.as_os_str().as_bytes(), why);
        }
        Ok(left.into_iter().map(|(path, _)| path.clone()).collect())
    }

    /// The folder at the top, if there is nothing beside it.
    fn only_folder(&self) -> Result<Option<PathBuf>, Error> {
        let mut only = None;
        for entry in rustix::fs::Dir::read_from(&self.root)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            if only.is_some() {
                return Ok(None);
            }
            only = Some(name.to_vec());
        }
        let only = only.filter(|name| goes_alone(name));
        let only = only.map(|name| joined(&[name]));
        Ok(only.filter(|path| beneath(self.root.as_fd(), path).is_ok()))
    }
}

/// Whether the only thing at the top needs no folder around it. A hidden one does, or nobody would see it.
pub(crate) fn goes_alone(name: &[u8]) -> bool {
    !name.starts_with(b".")
}

fn joined(parts: &[Vec<u8>]) -> PathBuf {
    parts.iter().map(|part| OsStr::from_bytes(part)).collect()
}

/// Opens a folder without leaving `root` and without following any link.
fn beneath(root: BorrowedFd, path: &Path) -> Result<OwnedFd, Errno> {
    open_beneath(root, path, OFlags::PATH)
}

fn open_beneath(root: BorrowedFd, path: &Path, how: OFlags) -> Result<OwnedFd, Errno> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    let flags = how | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
    open_again(root, path, flags, resolve)
}

/// While anything on this computer is renamed or mounted, the kernel can't say where a `..` leads, and wants to be asked again. That says nothing
/// about a link.
fn open_again(
    root: BorrowedFd,
    path: &Path,
    flags: OFlags,
    resolve: ResolveFlags,
) -> Result<OwnedFd, Errno> {
    let mut tries = 0;
    loop {
        match rustix::fs::openat2(root, path, flags, Mode::empty(), resolve) {
            // Whoever renames all the time could keep it busy for ever.
            Err(Errno::AGAIN) if tries < 100 => tries += 1,
            result => return result,
        }
    }
}

/// Where a link leads, by its words alone.
fn stays_inside(link: &Path, to: &[u8]) -> bool {
    let mut depth = link.components().count() as i64 - 1;
    if to.starts_with(b"/") {
        return false;
    }
    for part in to.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => depth -= 1,
            _ => depth += 1,
        }
        if depth < 0 {
            return false;
        }
    }
    true
}

/// `notes 2.txt` for the second `notes.txt`.
fn numbered(name: &[u8], number: u32) -> Vec<u8> {
    let dot = name.iter().rposition(|byte| *byte == b'.');
    let at = dot.filter(|at| *at > 0).unwrap_or(name.len());
    let number = format!(" {number}");
    let (mut stem, end) = name.split_at(at);
    while stem.len() + number.len() + end.len() > 255 && !stem.is_empty() {
        let mut cut = stem.len() - 1;
        // Not in the middle of a letter.
        while cut > 0 && stem[cut] & 0xc0 == 0x80 {
            cut -= 1;
        }
        stem = &stem[..cut];
    }
    [stem, number.as_bytes(), end].concat()
}

/// Nothing at the top, or the one thing that is there.
pub fn only_one(folder: &Path) -> io::Result<Option<Option<PathBuf>>> {
    let mut entries = std::fs::read_dir(folder)?;
    let Some(first) = entries.next().transpose()? else {
        return Ok(None);
    };
    let alone = entries.next().is_none() && goes_alone(first.file_name().as_bytes());
    let whole = !first.file_type()?.is_symlink();
    Ok(Some((alone && whole).then(|| first.path())))
}
