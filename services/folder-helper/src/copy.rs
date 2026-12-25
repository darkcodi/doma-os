//! Copies a folder while programs may still be working in it, and knows afterwards what changed since.
//!
//! One pass copies everything that differs from what earlier passes saw. Passes repeat until one finds nothing to do
//! and a comparison of both sides agrees. What each file looked like at that moment goes into a [`Manifest`]. With it,
//! a file saved at the last moment is found later, even after a power cut: the original is then in a previous root,
//! where every inode number and every time of change is still the same.

use crate::disk::{self, MAX_DEPTH, Mounts, Skip, Stat};
use crate::error::{Error, Result, Say, reason};
use crate::job::{Job, Phase, Step};
use crate::meta::{self, Thing};
use crate::path::{self, Rel};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, SeekFrom, Timespec};
use rustix::io::{self, Errno};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::CStr;
use std::time::{Duration, Instant};

/// What a comparison says about one file or folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// The copy is like the original.
    Same,
    /// The original isn't what was copied any more. Somebody works with it, and the next pass copies it again.
    Changed,
    /// The original is as it was, and the copy is different.
    Wrong,
}

/// How often a folder that never comes to rest is copied. What changes after that is caught once the copy is in place.
const ROUNDS: u32 = 5;
const BLOCK: usize = 1 << 20;

/// What one file looked like when it was copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub stat: Stat,
    /// The inode number of the copy. Tells whether the file in the kept folder is still the one made here.
    pub copy: u64,
    /// Whether the content is certain to be the same: compared byte by byte, or shared by the file system.
    pub proven: bool,
    /// Whether it held still while it was copied. If not, it has to be copied again.
    pub settled: bool,
}

/// What was copied, by path below the folder. The folder itself has an empty path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest(pub BTreeMap<Rel, Known>);

impl Manifest {
    /// One line per file. Names can hold any byte, so they are written with `%`.
    pub fn to_bytes(&self) -> Vec<u8> {
        use std::fmt::Write;
        let mut text = String::from("doma-manifest 1\n");
        for (path, k) in &self.0 {
            let s = &k.stat;
            // Writing to a string can't fail.
            let _ = writeln!(
                text,
                "{} {} {} {} {} {} {} {}.{} {}.{} {} /{}",
                kind_letter(s.kind),
                s.inode,
                s.mode,
                s.uid,
                s.gid,
                s.size,
                u8::from(k.settled),
                s.modified.0,
                s.modified.1,
                s.changed.0,
                s.changed.1,
                k.copy,
                path::encode(path),
            );
        }
        let _ = writeln!(text, "end {}", self.0.len());
        text.into_bytes()
    }

    /// `None` if it isn't whole.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()? != "doma-manifest 1" {
            return None;
        }
        let mut entries = BTreeMap::new();
        for line in lines {
            let mut parts = line.split(' ');
            let kind = parts.next()?;
            if kind == "end" {
                let count: usize = parts.next()?.parse().ok()?;
                return (count == entries.len()).then_some(Manifest(entries));
            }
            let time = |text: &str| -> Option<disk::Time> {
                let (seconds, nanoseconds) = text.split_once('.')?;
                Some((seconds.parse().ok()?, nanoseconds.parse().ok()?))
            };
            let inode = parts.next()?.parse().ok()?;
            let mode = parts.next()?.parse().ok()?;
            let uid = parts.next()?.parse().ok()?;
            let gid = parts.next()?.parse().ok()?;
            let size = parts.next()?.parse().ok()?;
            let settled = parts.next()? == "1";
            let modified = time(parts.next()?)?;
            let changed = time(parts.next()?)?;
            let copy = parts.next()?.parse().ok()?;
            let path = path::decode(parts.next()?.strip_prefix('/')?)?;
            let stat = Stat {
                kind: letter_kind(kind)?,
                // Device numbers differ from boot to boot, so nothing compares them.
                device: (0, 0),
                inode,
                links: 1,
                mode,
                uid,
                gid,
                size,
                node: (0, 0),
                accessed: modified,
                modified,
                changed,
            };
            entries.insert(
                path,
                Known {
                    stat,
                    copy,
                    proven: true,
                    settled,
                },
            );
        }
        None
    }
}

const KINDS: [(FileType, &str); 7] = [
    (FileType::Directory, "d"),
    (FileType::RegularFile, "f"),
    (FileType::Symlink, "l"),
    (FileType::Fifo, "p"),
    (FileType::Socket, "s"),
    (FileType::CharacterDevice, "c"),
    (FileType::BlockDevice, "b"),
];

fn kind_letter(kind: FileType) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map_or("?", |k| k.1)
}

fn letter_kind(letter: &str) -> Option<FileType> {
    KINDS.iter().find(|k| k.1 == letter).map(|k| k.0)
}

/// Copies one folder. Keeps what it has seen between passes.
pub struct Copier<'a> {
    job: Job<'a>,
    /// Paths that aren't copied, because they are in persistent storage already.
    skip: Skip,
    /// How the folder is called in messages, such as `~/Sample`.
    shown: String,
    /// The path that progress is reported for. `None` says nothing.
    reported: Option<String>,
    pub manifest: Manifest,
    /// Files with several names that this pass has copied: the first name of each, by device and inode.
    links: HashMap<(disk::Device, u64), Rel>,
    done: u64,
    total: u64,
    phase: Phase,
    last_report: Option<Instant>,
    /// How often a file came out wrong although it held still.
    failures: HashMap<Rel, u32>,
}

impl<'a> Copier<'a> {
    pub fn new(job: Job<'a>, skip: Skip, shown: impl Into<String>) -> Self {
        Copier {
            job,
            skip,
            shown: shown.into(),
            reported: None,
            manifest: Manifest::default(),
            links: HashMap::new(),
            done: 0,
            total: 0,
            phase: Phase::Copying,
            last_report: None,
            failures: HashMap::new(),
        }
    }

    /// Sends progress for this path to whoever listens.
    pub fn reporting(mut self, path: impl Into<String>) -> Self {
        self.reported = Some(path.into());
        self
    }

    /// The device and inode numbers of everything in the original. For finding programs that have it open.
    pub fn inodes(&self) -> HashSet<(disk::Device, u64)> {
        self.manifest
            .0
            .values()
            .map(|k| (k.stat.device, k.stat.inode))
            .collect()
    }

    /// Copies these files again in the next pass, whatever they look like. A program that had one mapped into memory
    /// can change it without any trace.
    pub fn doubt(&mut self, held: &HashSet<(disk::Device, u64)>) {
        for known in self.manifest.0.values_mut() {
            if held.contains(&(known.stat.device, known.stat.inode)) && !known.stat.is_folder() {
                known.settled = false;
            }
        }
    }

    /// Adds up the size of a folder, and finds out early about everything that can't be copied.
    pub fn measure(&mut self, from: BorrowedFd<'_>) -> Result<()> {
        self.total = 0;
        self.measure_folder(from, &mut Vec::new(), 0)?;
        self.report(true);
        Ok(())
    }

    fn measure_folder(&mut self, folder: BorrowedFd<'_>, at: &mut Rel, depth: usize) -> Result<()> {
        self.check_depth(at, depth)?;
        self.check_cancel()?;
        for name in self.read_names(folder, at)? {
            let relative = path::join(at, name.to_bytes());
            if self.skip.has(&relative) {
                continue;
            }
            let Some(stat) = self.look(folder, &name, &relative)? else {
                continue;
            };
            if stat.is_folder() {
                if let Some(inner) = self.open_inner(folder, &name, &relative)? {
                    let mut inside = relative;
                    self.measure_folder(inner.as_fd(), &mut inside, depth + 1)?;
                }
            } else if stat.is_file() {
                self.total += stat.size;
            }
        }
        Ok(())
    }

    /// Copies `from` into the empty or half-filled folder `to` until both agree. Returns `false` if the original
    /// never came to rest: the copy is then complete except for files that keep changing.
    pub fn copy(&mut self, from: BorrowedFd<'_>, to: BorrowedFd<'_>) -> Result<bool> {
        for _ in 0..ROUNDS {
            if self.round(from, to)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// One pass and one comparison. Returns whether there was nothing to do.
    pub fn round(&mut self, from: BorrowedFd<'_>, to: BorrowedFd<'_>) -> Result<bool> {
        self.phase = Phase::Copying;
        self.done = 0;
        let changed = self.pass(from, to)?;
        self.phase = Phase::Checking;
        self.done = 0;
        let wrong = self.check(from, to)?;
        self.report(true);
        Ok(changed == 0 && wrong == 0)
    }

    /// Copies what is new or has changed, and removes from the copy what is gone. Returns how much that was.
    fn pass(&mut self, from: BorrowedFd<'_>, to: BorrowedFd<'_>) -> Result<usize> {
        self.links.clear();
        let stat = disk::stat_open(from).or_say(|| self.cant(&[], "read"))?;
        self.pass_folder(from, to, to, &mut Vec::new(), &stat, 0)
    }

    fn pass_folder(
        &mut self,
        from: BorrowedFd<'_>,
        to: BorrowedFd<'_>,
        top: BorrowedFd<'_>,
        at: &mut Rel,
        stat: &Stat,
        depth: usize,
    ) -> Result<usize> {
        self.check_depth(at, depth)?;
        self.check_cancel()?;
        let mut changed = 0;
        let names = self.read_names(from, at)?;
        for name in &names {
            let relative = path::join(at, name.to_bytes());
            if self.skip.has(&relative) {
                continue;
            }
            let Some(stat) = self.look(from, name, &relative)? else {
                // Gone since the folder was read. The next pass sees that.
                changed += 1;
                continue;
            };
            let present = disk::look(to, name).or_say(|| self.cant(&relative, "copied"))?;
            if stat.is_folder() {
                let Some(inner) = self.open_inner(from, name, &relative)? else {
                    changed += 1;
                    continue;
                };
                let stat = disk::stat_open(&inner).or_say(|| self.cant(&relative, "read"))?;
                if !present.is_some_and(|p| p.is_folder()) {
                    self.drop_copy(to, name, &relative)?;
                    rustix::fs::mkdirat(to, name, Mode::from_raw_mode(0o700))
                        .or_say(|| self.cant(&relative, "copied"))?;
                    changed += 1;
                }
                let copy = disk::open_folder(to, name.to_bytes(), Mounts::Refuse)
                    .or_say(|| self.cant(&relative, "copied"))?;
                let mut inside = relative;
                changed += self.pass_folder(
                    inner.as_fd(),
                    copy.as_fd(),
                    top,
                    &mut inside,
                    &stat,
                    depth + 1,
                )?;
                continue;
            }
            let known = self.manifest.0.get(&relative);
            if let (Some(known), Some(present)) = (known, present)
                && known.settled
                && known.stat.untouched(&stat)
                && known.copy == present.inode
            {
                if stat.links > 1 {
                    self.links
                        .entry((stat.device, stat.inode))
                        .or_insert_with(|| relative.clone());
                }
                self.advance(stat.size);
                continue;
            }
            changed += 1;
            self.drop_copy(to, name, &relative)?;
            match self.copy_one(from, to, top, name, &relative, &stat)? {
                Some(known) => {
                    self.manifest.0.insert(relative, known);
                }
                // It went away while it was copied. Half a file must not stay behind.
                None => self.drop_copy(to, name, &relative)?,
            }
            self.job
                .steps
                .at(Step::Copying)
                .or_say(|| self.cant(at, "copied"))?;
        }
        // What the original doesn't have any more.
        let still_there: HashSet<_> = names.iter().collect();
        for name in disk::names(to).or_say(|| self.cant(at, "copied"))? {
            let relative = path::join(at, name.to_bytes());
            if !still_there.contains(&name) && !self.skip.has(&relative) {
                self.drop_copy(to, &name, &relative)?;
                changed += 1;
            }
        }
        // The folder itself comes last, because every file put into it changes its times.
        let known = self.manifest.0.get(at.as_slice());
        if changed > 0 || !known.is_some_and(|k| k.settled && k.stat.untouched(stat)) {
            if known.is_none_or(|k| !k.stat.untouched(stat)) {
                changed += 1;
            }
            meta::copy_marks(from, to)
                .and_then(|()| meta::copy(Thing::Open(from), Thing::Open(to), stat))
                .or_say(|| self.cant(at, "copied"))?;
            let copy = disk::stat_open(to)
                .or_say(|| self.cant(at, "copied"))?
                .inode;
            self.manifest.0.insert(
                at.clone(),
                Known {
                    stat: *stat,
                    copy,
                    proven: true,
                    settled: true,
                },
            );
        }
        Ok(changed)
    }

    /// Removes something from the copy and forgets about it.
    fn drop_copy(&mut self, to: BorrowedFd<'_>, name: &CStr, relative: &[u8]) -> Result<()> {
        // Nothing was copied yet, which is the usual case.
        if disk::look(to, name)
            .or_say(|| self.cant(relative, "copied"))?
            .is_some()
        {
            disk::remove(to, name, &crate::job::NoSteps)
                .or_say(|| self.cant(relative, "copied"))?;
        }
        self.manifest.0.remove(relative);
        let inside = [relative, b"/"].concat();
        let gone: Vec<Rel> = self
            .manifest
            .0
            .range(inside.clone()..)
            .take_while(|(path, _)| path.starts_with(&inside))
            .map(|(path, _)| path.clone())
            .collect();
        for path in gone {
            self.manifest.0.remove(&path);
        }
        Ok(())
    }

    /// Copies one thing that isn't a folder. `None` if it is gone or has become something else in the meantime.
    pub fn copy_one(
        &mut self,
        from: BorrowedFd<'_>,
        to: BorrowedFd<'_>,
        top: BorrowedFd<'_>,
        name: &CStr,
        relative: &[u8],
        stat: &Stat,
    ) -> Result<Option<Known>> {
        // Another name of a file that is copied already.
        if stat.links > 1
            && let Some(first) = self.links.get(&(stat.device, stat.inode))
            && let Some(known) = self.manifest.0.get(first)
            && known.settled
            && known.stat.untouched(stat)
        {
            let (folder, first_name) = path::split(first);
            let linked = disk::open(
                top,
                folder,
                OFlags::PATH | OFlags::DIRECTORY,
                Mounts::Refuse,
            )
            .and_then(|folder| {
                let first_name = disk::c_name(first_name)?;
                rustix::fs::linkat(&folder, &*first_name, to, name, AtFlags::empty())
            });
            match linked {
                Ok(()) => {
                    let known = known.clone();
                    self.advance(stat.size);
                    return Ok(Some(known));
                }
                // Some file systems allow fewer names than others. A copy of its own is complete too.
                Err(Errno::MLINK) => {}
                Err(e) => return Err(self.failed(relative, "copied", e)),
            }
        }
        let known = if stat.is_file() {
            self.copy_file(from, to, name, relative)?
        } else {
            self.copy_other(from, to, name, relative, stat)?
        };
        if let Some(known) = &known
            && stat.links > 1
        {
            self.links
                .insert((known.stat.device, known.stat.inode), relative.to_vec());
        }
        Ok(known)
    }

    fn copy_file(
        &mut self,
        from: BorrowedFd<'_>,
        to: BorrowedFd<'_>,
        name: &CStr,
        relative: &[u8],
    ) -> Result<Option<Known>> {
        let Some(source) = self.open_file(from, name, relative)? else {
            return Ok(None);
        };
        let before = settle(source.as_fd()).or_say(|| self.cant(relative, "read"))?;
        if !before.is_file() {
            return Ok(None);
        }
        let copy = rustix::fs::openat(
            to,
            name,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .or_say(|| self.cant(relative, "copied"))?;
        meta::copy_marks(&source, &copy).or_say(|| self.cant(relative, "copied"))?;
        let shared = match rustix::fs::ioctl_ficlone(&copy, &source) {
            Ok(()) => true,
            // Not on Btrfs, not on the same disk, or the two files are stored in different ways.
            Err(
                Errno::OPNOTSUPP
                | Errno::XDEV
                | Errno::INVAL
                | Errno::NOTTY
                | Errno::NOSYS
                | Errno::PERM
                | Errno::TXTBSY,
            ) => false,
            Err(e) => return Err(self.failed(relative, "copied", e)),
        };
        if shared {
            self.advance(before.size);
        } else {
            // Pages that a program changes through memory are written out first. The next change then has to go through
            // the kernel again, which moves the time of change.
            rustix::fs::fdatasync(&source).or_say(|| self.cant(relative, "read"))?;
            self.copy_bytes(&source, &copy, before.size, relative)?;
        }
        let after = disk::stat_open(&source).or_say(|| self.cant(relative, "read"))?;
        meta::copy(
            Thing::Open(source.as_fd()),
            Thing::Open(copy.as_fd()),
            &after,
        )
        .or_say(|| self.cant(relative, "copied"))?;
        let made = disk::stat_open(&copy).or_say(|| self.cant(relative, "copied"))?;
        // Another name for the same file may have come or gone meanwhile. Its content is what counts here.
        Ok(Some(Known {
            stat: before,
            copy: made.inode,
            proven: shared,
            settled: after.untouched(&before),
        }))
    }

    /// Opens a file for reading without waiting for anything and without leaving a trace.
    fn open_file(
        &self,
        from: BorrowedFd<'_>,
        name: &CStr,
        relative: &[u8],
    ) -> Result<Option<OwnedFd>> {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY;
        let mut opened = disk::open(
            from,
            name.to_bytes(),
            flags | OFlags::NOATIME,
            Mounts::Refuse,
        );
        if matches!(opened, Err(Errno::PERM)) {
            opened = disk::open(from, name.to_bytes(), flags, Mounts::Refuse);
        }
        match opened {
            Ok(file) => Ok(Some(file)),
            // Gone, or replaced by a link, a socket or a pipe since the folder was read.
            Err(Errno::NOENT | Errno::LOOP | Errno::NXIO) => Ok(None),
            Err(Errno::XDEV) => Err(self.mounted(relative)),
            Err(e) => Err(self.failed(relative, "read", e)),
        }
    }

    /// Copies the parts of a file that hold data. Empty stretches stay empty and take no space.
    fn copy_bytes(
        &mut self,
        from: &OwnedFd,
        to: &OwnedFd,
        size: u64,
        relative: &[u8],
    ) -> Result<()> {
        rustix::fs::ftruncate(to, size).or_say(|| self.cant(relative, "copied"))?;
        let mut buffer = vec![0u8; BLOCK.min(size.max(1) as usize)];
        let mut at = 0;
        while at < size {
            let start = match rustix::fs::seek(from, SeekFrom::Data(at)) {
                Ok(start) => start.min(size),
                // Nothing but emptiness until the end.
                Err(Errno::NXIO) => size,
                Err(Errno::INVAL) => at,
                Err(e) => return Err(self.failed(relative, "read", e)),
            };
            self.advance(start - at);
            let end = match rustix::fs::seek(from, SeekFrom::Hole(start)) {
                Ok(end) => end.min(size),
                Err(Errno::NXIO | Errno::INVAL) => size,
                Err(e) => return Err(self.failed(relative, "read", e)),
            };
            at = start;
            while at < end {
                self.check_cancel()?;
                let want = (end - at).min(buffer.len() as u64) as usize;
                let read = read_at(from, &mut buffer[..want], at)
                    .or_say(|| self.cant(relative, "read"))?;
                if read == 0 {
                    // Shorter than it was. The time of change says so too.
                    return Ok(());
                }
                write_at(to, &buffer[..read], at).or_say(|| self.cant(relative, "copied"))?;
                at += read as u64;
                self.advance(read as u64);
            }
        }
        Ok(())
    }

    fn copy_other(
        &mut self,
        from: BorrowedFd<'_>,
        to: BorrowedFd<'_>,
        name: &CStr,
        relative: &[u8],
        stat: &Stat,
    ) -> Result<Option<Known>> {
        let made = match stat.kind {
            FileType::Symlink => match rustix::fs::readlinkat(from, name, Vec::new()) {
                Ok(target) => rustix::fs::symlinkat(&*target, to, name),
                Err(Errno::NOENT | Errno::INVAL) => return Ok(None),
                Err(e) => Err(e),
            },
            kind => {
                // A device that is somebody's own file, such as the marks that container tools leave for removed files.
                let node = rustix::fs::makedev(stat.node.0, stat.node.1);
                rustix::fs::mknodat(to, name, kind, Mode::from_raw_mode(0o600), node)
            }
        };
        made.or_say(|| self.cant(relative, "copied"))?;
        match meta::copy(Thing::Named(from, name), Thing::Named(to, name), stat) {
            Ok(()) => {}
            Err(Errno::NOENT) if matches!(disk::look(from, name), Ok(None)) => return Ok(None),
            Err(e) => return Err(self.failed(relative, "copied", e)),
        }
        let copy = disk::stat(to, name).or_say(|| self.cant(relative, "copied"))?;
        let after = self.look(from, name, relative)?;
        Ok(Some(Known {
            stat: *stat,
            copy: copy.inode,
            proven: true,
            settled: after.is_some_and(|a| a.untouched(stat)),
        }))
    }

    /// Compares the copy with the original, and marks what doesn't agree. Returns how much that was.
    fn check(&mut self, from: BorrowedFd<'_>, to: BorrowedFd<'_>) -> Result<usize> {
        let paths: Vec<Rel> = self.manifest.0.keys().cloned().collect();
        // Neighbours share a folder, so it stays open until another one is needed.
        let mut folders: Option<(Rel, OwnedFd, OwnedFd)> = None;
        let mut wrong = 0;
        for relative in paths {
            self.check_cancel()?;
            let (folder, name) = path::split(&relative);
            if folders.as_ref().is_none_or(|f| f.0 != folder) {
                let source = disk::open_folder(from, folder, Mounts::Refuse);
                let copy = disk::open_folder(to, folder, Mounts::Refuse);
                folders = match (source, copy) {
                    (Ok(source), Ok(copy)) => Some((folder.to_vec(), source, copy)),
                    (Err(Errno::MFILE | Errno::NFILE), _)
                    | (_, Err(Errno::MFILE | Errno::NFILE)) => {
                        return Err(self.failed(&relative, "compared", Errno::MFILE));
                    }
                    // The original changed since. The next pass deals with it.
                    _ => None,
                };
            }
            let found = match &folders {
                Some((_, source, copy)) => {
                    self.agrees(source.as_fd(), copy.as_fd(), name, &relative)?
                }
                None => Found::Changed,
            };
            let Some(known) = self.manifest.0.get_mut(&relative) else {
                continue;
            };
            if found == Found::Same {
                known.proven = true;
                continue;
            }
            wrong += 1;
            known.settled = false;
            if found == Found::Wrong {
                let failures = self.failures.entry(relative.clone()).or_default();
                *failures += 1;
                if *failures > ROUNDS {
                    return Err(Error::failed(format!(
                        "The copy of {} doesn't match the original. The disk may be failing. Nothing was changed.",
                        self.show(&relative)
                    )));
                }
            }
        }
        Ok(wrong)
    }

    fn agrees(
        &mut self,
        from: BorrowedFd<'_>,
        to: BorrowedFd<'_>,
        name: &[u8],
        relative: &[u8],
    ) -> Result<Found> {
        let Some(known) = self.manifest.0.get(relative) else {
            return Ok(Found::Same);
        };
        if !known.settled {
            return Ok(Found::Changed);
        }
        let (proven, known) = (known.proven, known.stat);
        let name = disk::c_name(if name.is_empty() { b"." } else { name })
            .or_say(|| self.cant(relative, "compared"))?;
        let source = self.look(from, &name, relative)?;
        let Some(source) = source.filter(|s| s.untouched(&known)) else {
            return Ok(Found::Changed);
        };
        let Some(copy) = disk::look(to, &name).or_say(|| self.cant(relative, "compared"))? else {
            return Ok(Found::Wrong);
        };
        let size = if source.is_file() { source.size } else { 0 };
        let (a, b) = (
            Side {
                folder: from,
                name: &name,
                stat: &source,
            },
            Side {
                folder: to,
                name: &name,
                stat: &copy,
            },
        );
        let same = same(a, b, !proven, &mut |bytes| self.advance(bytes))
            .or_say(|| self.cant(relative, "compared"))?;
        if proven {
            self.advance(size);
        }
        // Not while this ran either.
        let after = self.look(from, &name, relative)?;
        Ok(match after.is_some_and(|s| s.untouched(&known)) {
            false => Found::Changed,
            true if same => Found::Same,
            true => Found::Wrong,
        })
    }

    fn look(&self, folder: BorrowedFd<'_>, name: &CStr, relative: &[u8]) -> Result<Option<Stat>> {
        disk::look(folder, name).or_say(|| self.cant(relative, "read"))
    }

    fn read_names(&self, folder: BorrowedFd<'_>, at: &[u8]) -> Result<Vec<std::ffi::CString>> {
        disk::names(folder).or_say(|| self.cant(at, "read"))
    }

    /// Opens a folder of the original. `None` if it is gone or has become something else.
    fn open_inner(
        &self,
        folder: BorrowedFd<'_>,
        name: &CStr,
        relative: &[u8],
    ) -> Result<Option<OwnedFd>> {
        match disk::open_folder(folder, name.to_bytes(), Mounts::Refuse) {
            Ok(inner) => Ok(Some(inner)),
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => Ok(None),
            Err(Errno::XDEV) => Err(self.mounted(relative)),
            Err(e) => Err(self.failed(relative, "read", e)),
        }
    }

    fn mounted(&self, relative: &[u8]) -> Error {
        Error::refused(format!(
            "{} is a drive of its own. Eject it first, then keep the folder.",
            self.show(relative)
        ))
    }

    fn check_depth(&self, at: &[u8], depth: usize) -> Result<()> {
        if depth <= MAX_DEPTH {
            return Ok(());
        }
        let top = at.split(|b| *b == b'/').next().unwrap_or_default();
        Err(Error::refused(format!(
            "{} has more than {MAX_DEPTH} folders inside each other, which is too many to keep.",
            self.show(top)
        )))
    }

    fn check_cancel(&self) -> Result<()> {
        match self.job.cancel.why() {
            None => Ok(()),
            Some(_) => Err(Error::refused(format!("{} isn't kept.", self.shown))),
        }
    }

    /// How a path is called in a message.
    fn show(&self, relative: &[u8]) -> String {
        let relative = String::from_utf8_lossy(relative);
        let relative: String = relative
            .chars()
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect();
        match (relative.is_empty(), self.shown.ends_with('/')) {
            (true, _) => self.shown.clone(),
            (false, true) => format!("{}{relative}", self.shown),
            (false, false) => format!("{}/{relative}", self.shown),
        }
    }

    fn cant(&self, relative: &[u8], verb: &str) -> String {
        format!("{} can't be {verb}", self.show(relative))
    }

    fn failed(&self, relative: &[u8], verb: &str, e: Errno) -> Error {
        Error::failed(format!("{}: {}.", self.cant(relative, verb), reason(e)))
    }

    fn advance(&mut self, bytes: u64) {
        self.done += bytes;
        self.report(false);
    }

    /// Tells how far the work is, four times a second at most.
    fn report(&mut self, now: bool) {
        let Some(path) = &self.reported else {
            return;
        };
        let due = self
            .last_report
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(250));
        if now || due {
            self.last_report = Some(Instant::now());
            // The folder may have grown since it was measured.
            let done = self.done.min(self.total);
            self.job
                .report
                .moving(path, self.phase, done, self.total, "");
        }
    }
}

/// One of two things to compare.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub folder: BorrowedFd<'a>,
    pub name: &'a CStr,
    pub stat: &'a Stat,
}

/// Whether two things are the same in every way a program can see, except for the time of the last access.
/// `content` says whether to read the bytes too. `progress` hears about every block that was read.
pub fn same(
    a: Side<'_>,
    b: Side<'_>,
    content: bool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<bool> {
    Ok(a.stat.modified == b.stat.modified && same_apart_from_time(a, b, content, progress)?)
}

/// Like [`same`], but a file that was only saved again without a change counts as the same.
pub fn same_apart_from_time(
    a: Side<'_>,
    b: Side<'_>,
    content: bool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<bool> {
    if a.stat.kind != b.stat.kind
        || a.stat.node != b.stat.node
        || (!a.stat.is_folder() && a.stat.size != b.stat.size)
    {
        return Ok(false);
    }
    if !(a.stat.is_file() || a.stat.is_folder()) {
        if a.stat.kind == FileType::Symlink
            && rustix::fs::readlinkat(a.folder, a.name, Vec::new())?
                != rustix::fs::readlinkat(b.folder, b.name, Vec::new())?
        {
            return Ok(false);
        }
        return meta::same(
            (Thing::Named(a.folder, a.name), a.stat),
            (Thing::Named(b.folder, b.name), b.stat),
        );
    }
    let flags = OFlags::RDONLY | OFlags::NONBLOCK;
    let left = disk::open(a.folder, a.name.to_bytes(), flags, Mounts::Refuse)?;
    let right = disk::open(b.folder, b.name.to_bytes(), flags, Mounts::Refuse)?;
    let belongings = meta::same(
        (Thing::Open(left.as_fd()), a.stat),
        (Thing::Open(right.as_fd()), b.stat),
    )?;
    if !belongings || a.stat.is_folder() || !content {
        return Ok(belongings);
    }
    same_bytes(&left, &right, a.stat.size, progress)
}

fn same_bytes(
    a: &OwnedFd,
    b: &OwnedFd,
    size: u64,
    progress: &mut dyn FnMut(u64),
) -> io::Result<bool> {
    let length = BLOCK.min(size.max(1) as usize);
    let (mut left, mut right) = (vec![0u8; length], vec![0u8; length]);
    let mut at = 0;
    while at < size {
        let read = read_at(a, &mut left, at)?;
        let other = read_at(b, &mut right, at)?;
        if read != other || left[..read] != right[..read] {
            return Ok(false);
        }
        if read == 0 {
            return Ok(false);
        }
        at += read as u64;
        progress(read as u64);
    }
    Ok(true)
}

/// Fills the buffer, unless the file ends before that.
fn read_at(file: &OwnedFd, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match io::pread(file, &mut buffer[filled..], at + filled as u64) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(Errno::INTR) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn write_at(file: &OwnedFd, mut bytes: &[u8], mut at: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        match io::pwrite(file, bytes, at) {
            Ok(0) => return Err(Errno::IO),
            Ok(written) => {
                bytes = &bytes[written..];
                at += written as u64;
            }
            Err(Errno::INTR) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Looks at a file, but not in the same instant in which it changed.
///
/// Older kernels stamp changes with a clock that moves every few milliseconds. Two changes within one tick look like
/// one, and the second would go unnoticed. Once the tick has passed, that can't happen any more.
fn settle(file: BorrowedFd<'_>) -> io::Result<Stat> {
    const TICK: i128 = 20_000_000;
    for _ in 0..3 {
        let stat = disk::stat_open(file)?;
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Realtime);
        let since = (i128::from(now.tv_sec) - i128::from(stat.changed.0)) * 1_000_000_000
            + i128::from(now.tv_nsec)
            - i128::from(stat.changed.1);
        // A time in the future means that the clock was set back, and says nothing about ticks.
        if !(0..TICK).contains(&since) {
            return Ok(stat);
        }
        let rest = Timespec {
            tv_sec: 0,
            tv_nsec: (TICK - since) as _,
        };
        let _ = rustix::thread::nanosleep(&rest);
    }
    // It keeps changing, so the next look at it will differ anyway.
    disk::stat_open(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Cancel, NoSteps, Quiet, Why};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::Path;

    struct Fixture {
        dir: tempfile::TempDir,
        cancel: Cancel,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join("from")).unwrap();
            fs::create_dir(dir.path().join("to")).unwrap();
            Fixture {
                dir,
                cancel: Cancel::new().unwrap(),
            }
        }
        fn from(&self) -> std::path::PathBuf {
            self.dir.path().join("from")
        }
        fn to(&self) -> std::path::PathBuf {
            self.dir.path().join("to")
        }
        fn copier(&self, skip: Skip) -> Copier<'_> {
            Copier::new(
                Job {
                    report: &Quiet,
                    cancel: &self.cancel,
                    steps: &NoSteps,
                },
                skip,
                "~/Sample",
            )
        }
        fn fds(&self) -> (OwnedFd, OwnedFd) {
            (
                disk::open_own(&self.from()).unwrap(),
                disk::open_own(&self.to()).unwrap(),
            )
        }
    }

    fn write(path: &Path, content: impl AsRef<[u8]>) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn a_folder_that_never_comes_to_rest_is_no_broken_disk() {
        let f = Fixture::new();
        for i in 0..200 {
            write(&f.from().join(format!("file {i}")), "quiet");
        }
        write(&f.from().join("log"), "0");
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            // Saves the way most programs do, again and again: long enough for one copy, and too short for a comparison.
            scope.spawn(|| {
                let (new, log) = (f.from().join("log.new"), f.from().join("log"));
                let mut i = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    i += 1;
                    write(&new, i.to_string());
                    fs::rename(&new, &log).unwrap();
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            let (from, to) = f.fds();
            let mut copier = f.copier(Skip::default());
            // As often as a move does it before it goes on.
            let mut copied = copier.copy(from.as_fd(), to.as_fd());
            for _ in 0..ROUNDS {
                copied = copied.and_then(|_| copier.round(from.as_fd(), to.as_fd()));
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            copied.unwrap();
        });
        assert_eq!(
            fs::read_to_string(f.to().join("file 199")).unwrap(),
            "quiet"
        );
    }

    #[test]
    fn copies_everything_with_all_that_belongs_to_it() {
        let f = Fixture::new();
        write(&f.from().join("a/one"), "one");
        write(&f.from().join("two"), vec![7u8; 3 << 20]);
        fs::hard_link(f.from().join("two"), f.from().join("a/two again")).unwrap();
        symlink("/nowhere", f.from().join("link")).unwrap();
        fs::set_permissions(f.from().join("a/one"), fs::Permissions::from_mode(0o4751)).unwrap();
        fs::set_permissions(f.from().join("a"), fs::Permissions::from_mode(0o2710)).unwrap();
        rustix::fs::setxattr(
            f.from().join("two"),
            c"user.note",
            b"any\0bytes",
            rustix::fs::XattrFlags::empty(),
        )
        .unwrap();
        rustix::fs::mknodat(
            disk::open_own(&f.from()).unwrap(),
            c"pipe",
            FileType::Fifo,
            Mode::from_raw_mode(0o640),
            0,
        )
        .unwrap();
        // A file name that isn't text.
        let odd = disk::c_name(b"odd \xff\n").unwrap();
        let (from, to) = f.fds();
        rustix::fs::symlinkat(c"x", &from, &*odd).unwrap();
        let old = std::time::UNIX_EPOCH + Duration::new(1_000_000_000, 123_456_789);
        for name in ["a/one", "a", ""] {
            fs::File::open(f.from().join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }

        let mut copier = f.copier(Skip::default());
        copier.measure(from.as_fd()).unwrap();
        assert_eq!(copier.total, 3 + 2 * (3 << 20));
        assert!(copier.copy(from.as_fd(), to.as_fd()).unwrap());

        assert_eq!(fs::read(f.to().join("a/one")).unwrap(), b"one");
        assert_eq!(fs::read(f.to().join("two")).unwrap(), vec![7u8; 3 << 20]);
        let one = fs::metadata(f.to().join("a/one")).unwrap();
        assert_eq!(one.mode() & 0o7777, 0o4751);
        for name in ["a/one", "a", ""] {
            assert_eq!(
                fs::metadata(f.to().join(name)).unwrap().modified().unwrap(),
                old,
                "{name}"
            );
        }
        assert_eq!(
            fs::metadata(f.to().join("a")).unwrap().mode() & 0o7777,
            0o2710
        );
        assert_eq!(
            fs::metadata(f.to().join("two")).unwrap().ino(),
            fs::metadata(f.to().join("a/two again")).unwrap().ino()
        );
        assert_eq!(
            fs::read_link(f.to().join("link")).unwrap(),
            Path::new("/nowhere")
        );
        let mut buffer = [0u8; 32];
        let length =
            rustix::fs::getxattr(f.to().join("two"), c"user.note", &mut buffer[..]).unwrap();
        assert_eq!(&buffer[..length], b"any\0bytes");
        let pipe = disk::stat(&to, c"pipe").unwrap();
        assert_eq!((pipe.kind, pipe.mode), (FileType::Fifo, 0o640));
        assert_eq!(disk::stat(&to, &odd).unwrap().kind, FileType::Symlink);
    }

    #[test]
    fn later_passes_follow_every_change() {
        let f = Fixture::new();
        write(&f.from().join("same"), "same");
        write(&f.from().join("grows"), "a");
        write(&f.from().join("goes"), "x");
        write(&f.from().join("folder/inner/goes"), "x");
        write(&f.from().join("becomes a folder"), "x");
        write(&f.from().join("becomes a file/x"), "x");
        let (from, to) = f.fds();
        let mut copier = f.copier(Skip::default());
        assert!(copier.copy(from.as_fd(), to.as_fd()).unwrap());
        assert!(copier.round(from.as_fd(), to.as_fd()).unwrap());
        let same = fs::metadata(f.to().join("same")).unwrap().ino();

        write(&f.from().join("grows"), "abc");
        fs::remove_file(f.from().join("goes")).unwrap();
        fs::remove_dir_all(f.from().join("folder")).unwrap();
        fs::remove_file(f.from().join("becomes a folder")).unwrap();
        write(&f.from().join("becomes a folder/now"), "y");
        fs::remove_dir_all(f.from().join("becomes a file")).unwrap();
        write(&f.from().join("becomes a file"), "z");
        write(&f.from().join("new/deep/file"), "n");
        assert!(!copier.round(from.as_fd(), to.as_fd()).unwrap());
        assert!(copier.copy(from.as_fd(), to.as_fd()).unwrap());

        assert_eq!(fs::read(f.to().join("grows")).unwrap(), b"abc");
        assert!(!f.to().join("goes").exists());
        assert!(!f.to().join("folder").exists());
        assert_eq!(fs::read(f.to().join("becomes a folder/now")).unwrap(), b"y");
        assert_eq!(fs::read(f.to().join("becomes a file")).unwrap(), b"z");
        assert_eq!(fs::read(f.to().join("new/deep/file")).unwrap(), b"n");
        assert_eq!(fs::metadata(f.to().join("same")).unwrap().ino(), same);
        let paths: Vec<_> = copier.manifest.0.keys().map(|p| path::encode(p)).collect();
        assert!(!paths.iter().any(|p| p.contains("goes")), "{paths:?}");
    }

    #[test]
    fn a_change_that_hides_behind_the_old_time_is_noticed() {
        // The content changes, but size and modification time are what they were.
        let f = Fixture::new();
        write(&f.from().join("file"), "before");
        let (from, to) = f.fds();
        let mut copier = f.copier(Skip::default());
        copier.copy(from.as_fd(), to.as_fd()).unwrap();
        let time = fs::metadata(f.from().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        write(&f.from().join("file"), "after!");
        fs::File::open(f.from().join("file"))
            .unwrap()
            .set_modified(time)
            .unwrap();
        copier.copy(from.as_fd(), to.as_fd()).unwrap();
        assert_eq!(fs::read(f.to().join("file")).unwrap(), b"after!");
    }

    #[test]
    fn a_damaged_copy_is_made_again() {
        let f = Fixture::new();
        write(&f.from().join("file"), "content");
        let (from, to) = f.fds();
        let mut copier = f.copier(Skip::default());
        copier.copy(from.as_fd(), to.as_fd()).unwrap();
        // As if the copy had never been compared.
        for known in copier.manifest.0.values_mut() {
            known.proven = false;
        }
        let time = fs::metadata(f.to().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        fs::write(f.to().join("file"), "c0ntent").unwrap();
        fs::File::open(f.to().join("file"))
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert!(!copier.round(from.as_fd(), to.as_fd()).unwrap());
        assert!(copier.copy(from.as_fd(), to.as_fd()).unwrap());
        assert_eq!(fs::read(f.to().join("file")).unwrap(), b"content");
    }

    #[test]
    fn holes_take_no_space() {
        let f = Fixture::new();
        let file = fs::File::create(f.from().join("sparse")).unwrap();
        file.set_len(64 << 20).unwrap();
        std::os::unix::fs::FileExt::write_all_at(&file, b"data", 32 << 20).unwrap();
        file.sync_all().unwrap();
        let (from, _) = f.fds();
        // Byte by byte, as on a file system that can't share data.
        let source = disk::open(&from, b"sparse", OFlags::RDONLY, Mounts::Refuse).unwrap();
        let copy: OwnedFd = fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(f.to().join("sparse"))
            .unwrap()
            .into();
        let mut copier = f.copier(Skip::default());
        copier
            .copy_bytes(&source, &copy, 64 << 20, b"sparse")
            .unwrap();
        rustix::fs::fsync(&copy).unwrap();
        assert!(same_bytes(&source, &copy, 64 << 20, &mut |_| {}).unwrap());
        let blocks = fs::metadata(f.to().join("sparse")).unwrap().blocks();
        assert!(blocks * 512 < 1 << 20, "{blocks} blocks");
    }

    #[test]
    fn what_is_kept_already_is_left_out() {
        let f = Fixture::new();
        write(&f.from().join("Work/Projects/film"), "x");
        write(&f.from().join("Work/note"), "x");
        let (from, to) = f.fds();
        let mut copier = f.copier(Skip::new([b"Work/Projects".to_vec()]));
        assert!(copier.copy(from.as_fd(), to.as_fd()).unwrap());
        assert!(f.to().join("Work/note").exists());
        assert!(!f.to().join("Work/Projects").exists());
    }

    #[test]
    fn too_deep_is_refused_before_anything_is_copied() {
        let f = Fixture::new();
        let (from, _) = f.fds();
        disk::raise_open_files();
        let mut at = from.try_clone().unwrap();
        for _ in 0..MAX_DEPTH + 2 {
            rustix::fs::mkdirat(&at, c"d", Mode::from_raw_mode(0o700)).unwrap();
            at = disk::open_folder(&at, b"d", Mounts::Refuse).unwrap();
        }
        let mut copier = f.copier(Skip::default());
        let e = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || copier.measure(from.as_fd()).unwrap_err())
                .unwrap()
                .join()
                .unwrap()
        });
        assert!(
            e.message.starts_with("~/Sample/d has more than 1000"),
            "{e}"
        );
        disk::remove(disk::open_own(f.dir.path()).unwrap(), c"from", &NoSteps).unwrap();
    }

    #[test]
    fn stops_when_asked() {
        let f = Fixture::new();
        write(&f.from().join("file"), "x");
        let (from, to) = f.fds();
        f.cancel.cancel(Why::Stopped);
        let mut copier = f.copier(Skip::default());
        assert!(copier.copy(from.as_fd(), to.as_fd()).is_err());
    }

    #[test]
    fn the_manifest_survives_the_disk() {
        let f = Fixture::new();
        write(&f.from().join("with space/\u{e4}"), "x");
        symlink("x", f.from().join("link")).unwrap();
        let (from, to) = f.fds();
        let mut copier = f.copier(Skip::default());
        copier.copy(from.as_fd(), to.as_fd()).unwrap();
        let bytes = copier.manifest.to_bytes();
        let read = Manifest::from_bytes(&bytes).unwrap();
        assert_eq!(read.0.len(), copier.manifest.0.len());
        for (path, known) in &copier.manifest.0 {
            let again = &read.0[path];
            assert!(again.stat.untouched(&known.stat));
            assert_eq!(
                (again.copy, again.settled, again.stat.mode, again.stat.uid),
                (known.copy, known.settled, known.stat.mode, known.stat.uid)
            );
        }
        // Half of it is as good as none.
        for cut in [0, 10, bytes.len() / 2, bytes.len() - 7] {
            assert!(Manifest::from_bytes(&bytes[..cut]).is_none(), "{cut}");
        }
    }
}
