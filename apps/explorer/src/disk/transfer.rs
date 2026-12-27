//! Copies and moves files, and asks when something is in the way.
//!
//! A copy is made under a hidden name beside its place and gets its own name once it is complete. So a stop, a full disk or
//! a power cut never leaves half a file that looks like a whole one. A move within one file system is a new name. Every
//! other move is a copy, and removes only those originals that haven't changed since they were copied.

use super::back::Older;
use super::trash::Trash;
use super::{
    Trouble, UNFINISHED, exists, free_name, is_folder, look, mounts_at, rename_new, unique,
};
use crate::home::name_of;
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{CWD, FileType, Mode, OFlags, RenameFlags, Stat, Timespec, Timestamps};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How much is copied before the next look at whether somebody has stopped it.
const BLOCK: usize = 4 << 20;
/// How often progress is told. More than a display shows would only cost time.
pub(super) const EVERY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Copy,
    Move,
}

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub what: What,
    /// What to take, and the name it gets.
    pub items: Vec<(PathBuf, OsString)>,
    pub into: PathBuf,
    /// Takes the next free name instead of asking.
    pub free_names: bool,
    /// After a move by copying, leaves the originals where they are and hands them back in [`Done::held`]. The caller
    /// removes them with [`finish`] once the copy is as safe as they are.
    pub hold: bool,
}

/// How far it has got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files are still being counted.
    pub counting: bool,
    pub files: u64,
    pub files_done: u64,
    pub bytes: u64,
    pub bytes_done: u64,
    /// The file it is at.
    pub name: String,
    /// The copy that has no name of its own yet. Whoever finds this after a sudden end can remove it with [`clean_up`].
    pub unfinished: Option<PathBuf>,
}

/// One of two things that want the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub folder: bool,
    pub size: u64,
    pub changed: i64,
}

impl Side {
    fn of(stat: &Stat) -> Self {
        Side {
            folder: is_folder(stat),
            size: stat.st_size.try_into().unwrap_or(0),
            changed: stat.st_mtime,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Something has that name already.
    Taken {
        name: String,
        into: PathBuf,
        new: Side,
        old: Side,
    },
    /// Something can't be read or written.
    Stuck { path: PathBuf, why: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Skip,
    KeepBoth,
    /// The older one goes to the Trash.
    Replace,
    /// Two folders become one.
    Merge,
    TryAgain,
    Stop,
}

/// The other end: whoever shows progress and answers questions.
pub trait Talk {
    fn progress(&mut self, progress: &Progress);
    /// Waits for the answer. The second value says that it counts for all further questions of this kind.
    fn ask(&mut self, question: Question) -> (Answer, bool);
    fn stopped(&self) -> bool;
}

/// What came out of it.
#[derive(Debug, Default)]
pub struct Done {
    /// From where, to where.
    pub landed: Vec<(PathBuf, PathBuf)>,
    /// Folders that were there before, and only got something new in them. Those that a copy went into are in `landed`,
    /// and those that a move has emptied.
    pub merged: Vec<PathBuf>,
    /// What had one of the places in `landed` before, and where it is now.
    pub replaced: Vec<(PathBuf, Older)>,
    /// What wasn't done although nobody was asked, and what else there is to know. Ends of sentences, as in [`Trouble`].
    pub left: Vec<(PathBuf, String)>,
    /// What the owner has skipped because it didn't work.
    pub skipped: Vec<(PathBuf, String)>,
    /// Originals that are still there after a move, although there is a copy.
    pub stayed: Vec<(PathBuf, String)>,
    /// Empty folders that can't go before the next restart, because a kept folder was mounted there.
    pub mounts: Vec<PathBuf>,
    pub held: Copied,
    pub stopped: bool,
}

/// What a file looked like when it was copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    size: i64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn of(stat: &Stat) -> Self {
        Stamp {
            device: stat.st_dev,
            inode: stat.st_ino,
            size: stat.st_size,
            modified: (stat.st_mtime, stat.st_mtime_nsec as i64),
            changed: (stat.st_ctime, stat.st_ctime_nsec as i64),
        }
    }
}

/// The originals behind finished copies, the contents of a folder before the folder.
#[derive(Debug, Default)]
pub struct Copied(Vec<(PathBuf, Option<Stamp>)>);

impl Copied {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Why something ends early.
enum Halt {
    Stopped,
    /// Something appeared under that name in the meantime.
    Taken,
    Trouble(Trouble),
}

struct Stopped;

impl From<Stopped> for Halt {
    fn from(_: Stopped) -> Self {
        Halt::Stopped
    }
}

impl From<Errno> for Halt {
    fn from(e: Errno) -> Self {
        Halt::Trouble(e.into())
    }
}

/// Carries out an order. Comes back when it is done, or when somebody has stopped it.
pub fn run(order: &Order, trash: &Trash, talk: &mut dyn Talk) -> Done {
    let mut work = Work {
        order,
        trash,
        talk,
        done: Done::default(),
        progress: Progress::default(),
        told: None,
        taken: [None, None],
        skip_stuck: false,
        mounts: mounts_at(Path::new("/")),
    };
    if work.everything().is_err() {
        work.done.stopped = true;
    }
    work.done
}

/// Removes originals that were held back. The second half of a move.
pub fn finish(copied: Copied, done: &mut Done) {
    remove_originals(copied, done);
}

struct Work<'a> {
    order: &'a Order,
    trash: &'a Trash,
    talk: &'a mut dyn Talk,
    done: Done,
    progress: Progress,
    told: Option<Instant>,
    /// The answer for all further files, and the one for two folders.
    taken: [Option<Answer>; 2],
    skip_stuck: bool,
    /// Everything that is mounted. A folder with a mount in it can't just get another name.
    mounts: Vec<PathBuf>,
}

enum Way {
    Clear,
    Replace,
    KeepBoth,
    Merge,
    Skip,
}

impl Work<'_> {
    fn everything(&mut self) -> Result<(), Stopped> {
        // Two ways to the same folder would otherwise look like two folders.
        let into = fs::canonicalize(&self.order.into).unwrap_or_else(|_| self.order.into.clone());
        let items: Vec<(PathBuf, &OsStr)> = self
            .order
            .items
            .iter()
            .map(|(path, name)| (straight(path), name.as_os_str()))
            .collect();
        self.count(&items, &into)?;
        for (from, name) in &items {
            self.item(from, &into, name)?;
        }
        self.tell(true);
        Ok(())
    }

    /// Adds up what has to be copied. What only gets another name takes no time.
    fn count(&mut self, items: &[(PathBuf, &OsStr)], into: &Path) -> Result<(), Stopped> {
        let device = look(into).map(|stat| stat.st_dev).ok();
        self.progress.counting = true;
        for (from, _) in items {
            let Ok(stat) = look(from) else { continue };
            let moves = self.order.what == What::Move
                && Some(stat.st_dev) == device
                && !self.has_mount(from);
            if !moves {
                self.count_in(from, &stat)?;
            }
        }
        self.progress.counting = false;
        Ok(())
    }

    fn count_in(&mut self, path: &Path, stat: &Stat) -> Result<(), Stopped> {
        self.check()?;
        if is_folder(stat) {
            for child in fs::read_dir(path).into_iter().flatten().flatten() {
                let child = child.path();
                if let Ok(stat) = look(&child) {
                    self.count_in(&child, &stat)?;
                }
            }
        } else {
            self.progress.files += 1;
            self.progress.bytes += u64::try_from(stat.st_size).unwrap_or(0);
            self.tell(false);
        }
        Ok(())
    }

    fn has_mount(&self, path: &Path) -> bool {
        self.mounts.iter().any(|mount| mount.starts_with(path))
    }

    fn check(&self) -> Result<(), Stopped> {
        if self.talk.stopped() {
            Err(Stopped)
        } else {
            Ok(())
        }
    }

    fn tell(&mut self, now: bool) {
        if now || self.told.is_none_or(|told| told.elapsed() >= EVERY) {
            self.told = Some(Instant::now());
            self.talk.progress(&self.progress);
        }
    }

    /// Takes one thing to its place, with everything in it.
    fn item(&mut self, from: &Path, into: &Path, name: &OsStr) -> Result<(), Stopped> {
        let mut name = name.to_owned();
        loop {
            self.check()?;
            let to = into.join(&name);
            let new = match look(from) {
                Ok(new) => new,
                Err(e) => match self.stuck(from, e.into())? {
                    true => continue,
                    false => return Ok(()),
                },
            };
            if is_folder(&new) && into.starts_with(from) {
                let why = "a folder can't go into itself".to_string();
                self.done.left.push((from.to_owned(), why));
                return Ok(());
            }
            if to == from {
                if self.order.what == What::Move {
                    return Ok(());
                }
                name = free_name(into, &name);
                continue;
            }
            let way = match look(&to) {
                Ok(old) => self.in_the_way(&name, into, &new, &old)?,
                Err(Errno::NOENT) => Way::Clear,
                Err(e) => match self.stuck(&to, e.into())? {
                    true => continue,
                    false => return Ok(()),
                },
            };
            let replace = match way {
                Way::Clear => false,
                Way::Replace => true,
                Way::Skip => return Ok(()),
                Way::KeepBoth => {
                    name = free_name(into, &name);
                    continue;
                }
                Way::Merge => return self.merge(from, &to),
            };
            match self.place(from, into, &to, replace) {
                Ok(true) => {
                    self.done.landed.push((from.to_owned(), to));
                    return Ok(());
                }
                Ok(false) => return Ok(()),
                Err(Halt::Stopped) => return Err(Stopped),
                Err(Halt::Taken) => {}
                Err(Halt::Trouble(why)) => {
                    if !self.stuck(from, why)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Puts the contents of one folder into another.
    fn merge(&mut self, from: &Path, to: &Path) -> Result<(), Stopped> {
        // First, because whoever stops it in the middle has two folders in one as well.
        self.done.merged.push(to.to_owned());
        let names = loop {
            match names_in(from) {
                Ok(names) => break names,
                Err(why) => {
                    if !self.stuck(from, why)? {
                        return Ok(());
                    }
                }
            }
        };
        for name in names {
            self.item(&from.join(&name), to, &name)?;
        }
        if self.order.what == What::Copy {
            self.done.landed.push((from.to_owned(), to.to_owned()));
        } else if fs::remove_dir(from).is_ok() {
            // Only now is the whole folder there. If something stayed behind, its rules have to stay with it.
            self.done.landed.push((from.to_owned(), to.to_owned()));
        }
        Ok(())
    }

    fn in_the_way(
        &mut self,
        name: &OsStr,
        into: &Path,
        new: &Stat,
        old: &Stat,
    ) -> Result<Way, Stopped> {
        if self.order.free_names {
            return Ok(Way::KeepBoth);
        }
        let (new, old) = (Side::of(new), Side::of(old));
        let folders = new.folder && old.folder;
        let answer = match self.taken[usize::from(folders)] {
            Some(answer) => answer,
            None => {
                self.tell(true);
                let (answer, all) = self.talk.ask(Question::Taken {
                    name: crate::home::shown(name),
                    into: into.to_owned(),
                    new,
                    old,
                });
                if all {
                    self.taken[usize::from(folders)] = Some(answer);
                }
                answer
            }
        };
        Ok(match answer {
            Answer::Stop => return Err(Stopped),
            Answer::KeepBoth => Way::KeepBoth,
            Answer::Merge if folders => Way::Merge,
            Answer::Replace => Way::Replace,
            Answer::Skip | Answer::TryAgain | Answer::Merge => Way::Skip,
        })
    }

    /// Says that something doesn't work. `true` means to try it again. Otherwise it is on the list of what is left.
    fn stuck(&mut self, path: &Path, why: Trouble) -> Result<bool, Stopped> {
        if !self.skip_stuck {
            self.tell(true);
            let (answer, all) = self.talk.ask(Question::Stuck {
                path: path.to_owned(),
                why: why.0.clone(),
            });
            match answer {
                Answer::TryAgain => return Ok(true),
                Answer::Stop => return Err(Stopped),
                _ => self.skip_stuck = all,
            }
        }
        self.done.skipped.push((path.to_owned(), why.0));
        Ok(false)
    }

    /// Moves or copies to a place that is free, or whose owner agreed to give it up. `false` if there was nothing left to
    /// put there, because it was skipped.
    fn place(&mut self, from: &Path, into: &Path, to: &Path, replace: bool) -> Result<bool, Halt> {
        // A mounted folder can't get another name, and one below it would take its mount along into the Trash.
        if self.order.what == What::Move && !self.has_mount(from) {
            match self.take_place(from, into, to, replace) {
                Ok(()) => return Ok(true),
                Err(Errno::XDEV | Errno::BUSY) => {}
                Err(Errno::EXIST | Errno::NOTEMPTY) => return Err(Halt::Taken),
                Err(e) => return Err(e.into()),
            }
        }
        let unfinished = into.join(format!("{UNFINISHED}{:016x}", unique()));
        let mut copied = Copied::default();
        self.progress.unfinished = Some(unfinished.clone());
        let result = self.copy(from, &unfinished, &mut copied).and_then(|there| {
            if !there {
                return Ok(false);
            }
            if self.order.what == What::Move {
                // The originals go next, so the copy has to be on the disk and not only in memory.
                self.tell(true);
                let folder =
                    rustix::fs::open(into, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
                rustix::fs::syncfs(folder)?;
            }
            match self.take_place(&unfinished, into, to, replace) {
                Ok(()) => Ok(true),
                Err(Errno::EXIST | Errno::NOTEMPTY) => Err(Halt::Taken),
                Err(e) => Err(e.into()),
            }
        });
        self.progress.unfinished = None;
        match result {
            Ok(true) => {
                if self.order.what == What::Move {
                    if self.order.hold {
                        self.done.held.0.append(&mut copied.0);
                    } else {
                        remove_originals(copied, &mut self.done);
                    }
                }
                Ok(true)
            }
            result => {
                remove_copy(&unfinished);
                result
            }
        }
    }

    /// Gives something its name. What had the name before goes to the Trash. Whatever happens in between, both of them have
    /// a name that somebody can find.
    fn take_place(
        &mut self,
        ready: &Path,
        into: &Path,
        to: &Path,
        replace: bool,
    ) -> Result<(), Errno> {
        if !replace {
            return rename_new(ready, to);
        }
        if self.order.what == What::Move
            && !super::is_unfinished(ready.file_name().unwrap_or_default())
        {
            // The two change places in one step. Afterwards, the older one is where the new one came from.
            match rustix::fs::renameat_with(CWD, ready, CWD, to, RenameFlags::EXCHANGE) {
                Ok(()) => {
                    let older = match self.trash.put_as(ready, to, None, self.talk) {
                        Ok(put) => Older::Trash(put.item),
                        Err(why) => self.name_older(ready, into, to, &why)?,
                    };
                    self.done.replaced.push((to.to_owned(), older));
                    return Ok(());
                }
                Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
                Err(e) => return Err(e),
            }
        }
        match self.trash.put_as(to, to, None, self.talk) {
            Ok(put) => {
                if let Err(e) = rename_new(ready, to) {
                    if let Err(why) = self.trash.put_back(&put.item) {
                        let why = format!("the older one is in the Trash: {why}");
                        self.done.left.push((to.to_owned(), why));
                    }
                    return Err(e);
                }
                self.done
                    .replaced
                    .push((to.to_owned(), Older::Trash(put.item)));
                Ok(())
            }
            Err(why) => {
                let older = self.name_older(to, into, to, &why)?;
                rename_new(ready, to)?;
                self.done.replaced.push((to.to_owned(), older));
                Ok(())
            }
        }
    }

    /// No Trash on this drive, or it is full. The older file gets a name of its own instead of being lost.
    fn name_older(
        &mut self,
        older: &Path,
        into: &Path,
        to: &Path,
        why: &Trouble,
    ) -> Result<Older, Errno> {
        let name = free_name(into, to.file_name().unwrap_or(to.as_os_str()));
        let beside = into.join(&name);
        rename_new(older, &beside)?;
        let why = format!(
            "the older one is called {} now, because it can't go to the Trash: {why}",
            crate::home::shown(&name)
        );
        self.done.left.push((to.to_owned(), why));
        Ok(Older::Beside(beside))
    }

    /// Copies a file, a link or a folder with everything in it. `false` if it was skipped.
    fn copy(&mut self, from: &Path, to: &Path, copied: &mut Copied) -> Result<bool, Halt> {
        loop {
            self.check()?;
            match self.copy_once(from, to, copied) {
                Err(Halt::Trouble(why)) => {
                    remove_copy(to);
                    if !self.stuck(from, why)? {
                        return Ok(false);
                    }
                }
                Err(halt) => return Err(halt),
                Ok(()) => return Ok(true),
            }
        }
    }

    fn copy_once(&mut self, from: &Path, to: &Path, copied: &mut Copied) -> Result<(), Halt> {
        let stat = look(from)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => {
                let names = names_in(from).map_err(Halt::Trouble)?;
                rustix::fs::mkdir(to, Mode::RWXU)?;
                for name in names {
                    self.copy(&from.join(&name), &to.join(&name), copied)?;
                }
                let folder = rustix::fs::open(
                    to,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                dress(&folder, &stat)?;
                copied.0.push((from.to_owned(), None));
            }
            FileType::Symlink => {
                let target = rustix::fs::readlink(from, Vec::new())?;
                rustix::fs::symlink(&*target, to)?;
                self.progress.files_done += 1;
                copied.0.push((from.to_owned(), Some(Stamp::of(&stat))));
            }
            FileType::RegularFile => {
                self.progress.name = name_of(from);
                self.tell(false);
                let before = self.progress.bytes_done;
                match self.copy_file(from, to) {
                    Ok(stamp) => copied.0.push((from.to_owned(), Some(stamp))),
                    Err(halt) => {
                        self.progress.bytes_done = before;
                        return Err(halt);
                    }
                }
                self.progress.files_done += 1;
            }
            // Two ways for running programs to talk to each other. There is nothing in them to copy.
            FileType::Socket => copied.0.push((from.to_owned(), Some(Stamp::of(&stat)))),
            FileType::Fifo => {
                rustix::fs::mknodat(
                    CWD,
                    to,
                    FileType::Fifo,
                    Mode::from_raw_mode(stat.st_mode & 0o777),
                    0,
                )?;
                copied.0.push((from.to_owned(), Some(Stamp::of(&stat))));
            }
            _ => {
                let why = "it is a device and not a file";
                return Err(Halt::Trouble(Trouble::new(why)));
            }
        }
        self.tell(false);
        Ok(())
    }

    /// Copies one file and makes sure that it held still meanwhile.
    fn copy_file(&mut self, from: &Path, to: &Path) -> Result<Stamp, Halt> {
        let start = self.progress.bytes_done;
        for _ in 0..3 {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let source = rustix::fs::open(from, flags, Mode::empty())?;
            let before = rustix::fs::fstat(&source)?;
            if FileType::from_raw_mode(before.st_mode) != FileType::RegularFile {
                break;
            }
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
            let target = rustix::fs::open(to, flags, Mode::RUSR | Mode::WUSR)?;
            // Btrfs can share the data between two files. That takes no time and no space.
            match rustix::fs::ioctl_ficlone(&target, &source) {
                Ok(()) => self.progress.bytes_done += u64::try_from(before.st_size).unwrap_or(0),
                Err(_) => self.stream(&source, &target, &before)?,
            }
            copy_attributes(&source, &target);
            dress(&target, &before)?;
            let after = rustix::fs::fstat(&source)?;
            if Stamp::of(&before) == Stamp::of(&after) {
                return Ok(Stamp::of(&before));
            }
            drop(target);
            rustix::fs::unlink(to)?;
            self.progress.bytes_done = start;
        }
        let why = "a program keeps writing to it. Close that program and try again";
        Err(Halt::Trouble(Trouble::new(why)))
    }

    /// Copies the bytes, and shows how far it has got.
    fn stream(&mut self, source: &OwnedFd, target: &OwnedFd, stat: &Stat) -> Result<(), Halt> {
        let mut any = false;
        loop {
            self.check()?;
            match rustix::fs::copy_file_range(source, None, target, None, BLOCK) {
                Ok(0) if any || stat.st_size == 0 => return Ok(()),
                // Some file systems answer "nothing left" at the start of a file that has something in it.
                Ok(0) => break,
                Ok(count) => {
                    any = true;
                    self.progress.bytes_done += count as u64;
                    self.tell(false);
                }
                Err(Errno::INTR) => {}
                Err(e @ (Errno::NOSPC | Errno::DQUOT | Errno::IO | Errno::FBIG)) => {
                    return Err(e.into());
                }
                // Not between these two file systems. Both files are where the last block ended.
                Err(_) => break,
            }
        }
        let mut block = vec![0u8; 1 << 20];
        loop {
            self.check()?;
            let count = match rustix::io::read(source, &mut block) {
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            };
            let mut rest = &block[..count];
            while !rest.is_empty() {
                match rustix::io::write(target, rest) {
                    Ok(0) => return Err(Errno::NOSPC.into()),
                    Ok(written) => rest = &rest[written..],
                    Err(Errno::INTR) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            self.progress.bytes_done += count as u64;
            self.tell(false);
        }
    }
}

/// The path without links on the way, but with the last name as it is: a link itself can be moved.
fn straight(path: &Path) -> PathBuf {
    match (path.parent().map(fs::canonicalize), path.file_name()) {
        (Some(Ok(parent)), Some(name)) => parent.join(name),
        _ => path.to_owned(),
    }
}

fn names_in(folder: &Path) -> Result<Vec<OsString>, Trouble> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name();
        if !super::is_unfinished(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// Gives a copy the rights and the time of its original. Drives without rights, such as most USB sticks, say no.
fn dress(copy: &impl AsFd, stat: &Stat) -> Result<(), Errno> {
    let quiet = |result: Result<(), Errno>| match result {
        Err(Errno::PERM | Errno::OPNOTSUPP | Errno::INVAL) => Ok(()),
        result => result,
    };
    quiet(rustix::fs::fchmod(
        copy,
        Mode::from_raw_mode(stat.st_mode & 0o777),
    ))?;
    quiet(rustix::fs::futimens(
        copy,
        &Timestamps {
            last_access: Timespec {
                tv_sec: stat.st_atime,
                tv_nsec: stat.st_atime_nsec as _,
            },
            last_modification: Timespec {
                tv_sec: stat.st_mtime,
                tv_nsec: stat.st_mtime_nsec as _,
            },
        },
    ))
}

/// Notes that programs attach to files, such as where one was downloaded from. Nice to have, so nothing fails over them.
fn copy_attributes(source: &OwnedFd, target: &OwnedFd) {
    let mut names = vec![0u8; 8 << 10];
    let Ok(length) = rustix::fs::flistxattr(source, &mut names[..]) else {
        return;
    };
    for name in names[..length].split(|byte| *byte == 0) {
        if !name.starts_with(b"user.") {
            continue;
        }
        let mut value = vec![0u8; 64 << 10];
        if let Ok(length) = rustix::fs::fgetxattr(source, name, &mut value[..]) {
            let flags = rustix::fs::XattrFlags::empty();
            let _ = rustix::fs::fsetxattr(target, name, &value[..length], flags);
        }
    }
}

/// Removes what is left of copies that were cut off, because the program or the computer ended in the middle of them:
/// the one that is known, and everything half done in this folder.
pub fn clean_up(into: Option<&Path>, known: Option<PathBuf>) {
    let in_folder = into.and_then(|into| fs::read_dir(into).ok());
    let found: Vec<PathBuf> = in_folder
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .chain(known)
        // Nothing else is ever removed here, whatever the saved state says.
        .filter(|path| path.file_name().is_some_and(super::is_unfinished))
        .collect();
    for path in found {
        remove_copy(&path);
    }
}

/// Removes a copy that isn't needed. Only ever called with a name that was made here.
fn remove_copy(path: &Path) {
    let Ok(stat) = look(path) else { return };
    let result = if is_folder(&stat) {
        make_removable(path);
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    if let Err(e) = result {
        tracing::warn!("{} can't be removed: {e}", path.display());
    }
}

/// A copy of a folder that nobody may write to has the same rights, which would keep its contents from being removed.
pub(super) fn make_removable(folder: &Path) {
    let Ok(stat) = look(folder) else { return };
    if !is_folder(&stat) {
        return;
    }
    if stat.st_mode & 0o700 != 0o700 {
        let _ = rustix::fs::chmodat(
            CWD,
            folder,
            Mode::from_raw_mode(stat.st_mode & 0o777 | 0o700),
            rustix::fs::AtFlags::empty(),
        );
    }
    for child in fs::read_dir(folder).into_iter().flatten().flatten() {
        if child.file_type().is_ok_and(|t| t.is_dir()) {
            make_removable(&child.path());
        }
    }
}

fn remove_originals(copied: Copied, done: &mut Done) {
    for (path, stamp) in copied.0 {
        let now = match look(&path) {
            Ok(now) => now,
            // Gone already. That is what we want.
            Err(_) => continue,
        };
        let result = match stamp {
            Some(stamp) if Stamp::of(&now) != stamp => {
                let why = "it changed while it was being moved, so the original stayed".into();
                done.stayed.push((path, why));
                continue;
            }
            Some(_) => rustix::fs::unlink(&path),
            None => rustix::fs::rmdir(&path),
        };
        match result {
            Ok(()) | Err(Errno::NOENT) => {}
            // A kept folder is mounted here until the next restart. It is empty now.
            Err(Errno::BUSY) if stamp.is_none() => done.mounts.push(path),
            // Something in it was skipped, or is new. It has been named already, or belongs to somebody else.
            Err(Errno::NOTEMPTY | Errno::EXIST) if stamp.is_none() => {}
            Err(e) => done.stayed.push((path, Trouble::from(e).0)),
        }
    }
}

/// How many files there are and how large they are together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sum {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

/// Adds up everything at this path. Tells how far it has got every now and then, and ends when `go_on` says no.
pub fn measure(path: &Path, go_on: &mut dyn FnMut(&Sum) -> bool) -> Sum {
    fn walk(
        path: &Path,
        sum: &mut Sum,
        told: &mut Instant,
        go_on: &mut dyn FnMut(&Sum) -> bool,
    ) -> bool {
        let Ok(stat) = look(path) else { return true };
        if told.elapsed() >= 2 * EVERY {
            *told = Instant::now();
            if !go_on(sum) {
                return false;
            }
        }
        if !is_folder(&stat) {
            sum.files += 1;
            sum.bytes += u64::try_from(stat.st_size).unwrap_or(0);
            return true;
        }
        sum.folders += 1;
        let children = fs::read_dir(path).into_iter().flatten().flatten();
        for child in children {
            if !walk(&child.path(), sum, told, go_on) {
                return false;
            }
        }
        true
    }
    let mut sum = Sum::default();
    walk(path, &mut sum, &mut Instant::now(), go_on);
    sum
}

/// Whether two things would be on the same file system, so that a move is quick.
pub fn is_near(a: &Path, b: &Path) -> bool {
    matches!((look(a), look(b)), (Ok(a), Ok(b)) if a.st_dev == b.st_dev)
}

/// Whether the folder has nothing in it.
pub fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none())
}

/// For callers that only want to know whether a path is taken.
pub fn is_taken(folder: &Path, name: &OsStr) -> bool {
    exists(&folder.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Home;
    use std::collections::VecDeque;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// Answers from a list, and notes what it was asked.
    #[derive(Default)]
    struct Person {
        answers: VecDeque<(Answer, bool)>,
        asked: Vec<String>,
        /// Stops once this many files are done.
        stops_at: Option<u64>,
        stop: bool,
        last: Progress,
    }

    impl Person {
        fn says(answers: &[(Answer, bool)]) -> Self {
            Person {
                answers: answers.iter().copied().collect(),
                ..Person::default()
            }
        }
    }

    impl Talk for Person {
        fn progress(&mut self, progress: &Progress) {
            assert!(
                progress.counting || progress.bytes_done <= progress.bytes,
                "{progress:?}"
            );
            self.last = progress.clone();
            self.stop |= self
                .stops_at
                .is_some_and(|at| !progress.counting && progress.files_done >= at);
        }
        fn ask(&mut self, question: Question) -> (Answer, bool) {
            self.asked.push(match question {
                Question::Taken { name, .. } => format!("taken {name}"),
                Question::Stuck { path, why } => format!("stuck {}: {why}", name_of(&path)),
            });
            self.answers.pop_front().expect("a question too many")
        }
        fn stopped(&self) -> bool {
            self.stop
        }
    }

    struct Place {
        dir: tempfile::TempDir,
        trash: Trash,
    }

    impl Place {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let trash = Trash::new(Home::new(dir.path()), &dir.path().join(".local/share"));
            for folder in ["a/film/shots", "b"] {
                fs::create_dir_all(dir.path().join(folder)).unwrap();
            }
            let place = Place { dir, trash };
            place.write("a/notes.txt", "new notes");
            place.write("a/film/script.txt", "script");
            place.write("a/film/shots/1.png", "one");
            place
        }
        fn at(&self, path: &str) -> PathBuf {
            fs::canonicalize(self.dir.path()).unwrap().join(path)
        }
        fn write(&self, path: &str, text: &str) {
            fs::write(self.at(path), text).unwrap();
        }
        fn text(&self, path: &str) -> String {
            fs::read_to_string(self.at(path)).unwrap_or_else(|e| format!("{path}: {e}"))
        }
        fn order(&self, what: What, items: &[&str], into: &str) -> Order {
            let items = items.iter().map(|item| {
                let path = self.at(item);
                let name = path.file_name().unwrap().to_owned();
                (path, name)
            });
            Order {
                what,
                items: items.collect(),
                into: self.at(into),
                free_names: false,
                hold: false,
            }
        }
        fn run(&self, order: &Order, person: &mut Person) -> Done {
            let done = run(order, &self.trash, person);
            assert!(
                person.answers.is_empty(),
                "answers left over: {:?}",
                person.answers
            );
            // Whatever happened, nothing half-finished is lying around.
            for folder in ["a", "a/film", "b", "b/film"] {
                for name in fs::read_dir(self.at(folder)).into_iter().flatten() {
                    assert!(
                        !super::super::is_unfinished(&name.unwrap().file_name()),
                        "in {folder}"
                    );
                }
            }
            done
        }
    }

    #[test]
    fn copies_a_folder_with_everything() {
        let p = Place::new();
        symlink("script.txt", p.at("a/film/link")).unwrap();
        fs::set_permissions(p.at("a/film/shots"), fs::Permissions::from_mode(0o500)).unwrap();
        fs::set_permissions(p.at("a/film/script.txt"), fs::Permissions::from_mode(0o750)).unwrap();
        let mut person = Person::default();
        let done = p.run(
            &p.order(What::Copy, &["a/film", "a/notes.txt"], "b"),
            &mut person,
        );
        assert_eq!(done.landed.len(), 2);
        assert!(done.left.is_empty() && !done.stopped);
        assert_eq!(p.text("b/film/shots/1.png"), "one");
        assert_eq!(
            fs::read_link(p.at("b/film/link")).unwrap(),
            Path::new("script.txt")
        );
        let (old, new) = (
            look(&p.at("a/film/script.txt")).unwrap(),
            look(&p.at("b/film/script.txt")).unwrap(),
        );
        assert_eq!(
            (old.st_mode, old.st_mtime, old.st_mtime_nsec),
            (new.st_mode, new.st_mtime, new.st_mtime_nsec)
        );
        assert_eq!(look(&p.at("b/film/shots")).unwrap().st_mode & 0o777, 0o500);
        assert_eq!(p.text("a/film/script.txt"), "script");
        assert_eq!((person.last.files, person.last.files_done), (4, 4));
        for folder in ["a/film/shots", "b/film/shots"] {
            fs::set_permissions(p.at(folder), fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    #[test]
    fn moves_by_name() {
        let p = Place::new();
        let inode = look(&p.at("a/film/script.txt")).unwrap().st_ino;
        let done = p.run(
            &p.order(What::Move, &["a/film"], "b"),
            &mut Person::default(),
        );
        assert_eq!(done.landed, [(p.at("a/film"), p.at("b/film"))]);
        assert!(!p.at("a/film").exists());
        assert_eq!(look(&p.at("b/film/script.txt")).unwrap().st_ino, inode);
    }

    #[test]
    fn asks_before_it_replaces_and_keeps_the_older_one_in_the_trash() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            p.write("b/notes.txt", "old notes");
            let mut person = Person::says(&[(Answer::Replace, false)]);
            let done = p.run(&p.order(what, &["a/notes.txt"], "b"), &mut person);
            assert_eq!(person.asked, ["taken notes.txt"]);
            assert_eq!(p.text("b/notes.txt"), "new notes");
            assert!(done.left.is_empty(), "{:?}", done.left);
            assert_eq!(p.at("a/notes.txt").exists(), what == What::Copy);
            let trashed = p.trash.list(&[]).unwrap();
            assert_eq!(trashed.len(), 1);
            assert_eq!(trashed[0].from, p.at("b/notes.txt"));
            fs::remove_file(p.at("b/notes.txt")).unwrap();
            p.trash.put_back(&trashed[0]).unwrap();
            assert_eq!(p.text("b/notes.txt"), "old notes");
        }
    }

    #[test]
    fn without_a_trash_the_older_one_gets_another_name() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            p.write("b/notes.txt", "old notes");
            p.write(".local", "in the way");
            let mut person = Person::says(&[(Answer::Replace, false)]);
            let done = p.run(&p.order(what, &["a/notes.txt"], "b"), &mut person);
            assert_eq!(p.text("b/notes.txt"), "new notes");
            assert_eq!(p.text("b/notes 2.txt"), "old notes");
            assert!(
                done.left[0]
                    .1
                    .starts_with("the older one is called notes 2.txt now"),
                "{:?}",
                done.left
            );
        }
    }

    #[test]
    fn keeps_both_or_skips() {
        let p = Place::new();
        p.write("b/notes.txt", "old notes");
        let both = &mut Person::says(&[(Answer::KeepBoth, false)]);
        p.run(&p.order(What::Copy, &["a/notes.txt"], "b"), both);
        assert_eq!(
            (p.text("b/notes.txt"), p.text("b/notes 2.txt")),
            ("old notes".into(), "new notes".into())
        );
        let skip = &mut Person::says(&[(Answer::Skip, false)]);
        let done = p.run(&p.order(What::Move, &["a/notes.txt"], "b"), skip);
        assert!(done.landed.is_empty());
        assert_eq!(
            (p.text("a/notes.txt"), p.text("b/notes.txt")),
            ("new notes".into(), "old notes".into())
        );
    }

    #[test]
    fn merges_folders_and_one_answer_counts_for_all() {
        let p = Place::new();
        fs::create_dir_all(p.at("b/film/shots")).unwrap();
        p.write("b/film/script.txt", "old script");
        p.write("b/film/shots/1.png", "old one");
        p.write("b/film/shots/2.png", "two");
        let mut person = Person::says(&[(Answer::Merge, true), (Answer::KeepBoth, true)]);
        let done = p.run(&p.order(What::Move, &["a/film"], "b"), &mut person);
        assert_eq!(person.asked.len(), 2, "{:?}", person.asked);
        assert_eq!(p.text("b/film/script 2.txt"), "script");
        assert_eq!(p.text("b/film/shots/1.png"), "old one");
        assert_eq!(p.text("b/film/shots/2.png"), "two");
        assert!(!p.at("a/film").exists());
        assert!(done.landed.contains(&(p.at("a/film"), p.at("b/film"))));
    }

    #[test]
    fn a_folder_doesnt_go_into_itself() {
        let p = Place::new();
        for what in [What::Copy, What::Move] {
            let done = p.run(
                &p.order(what, &["a/film"], "a/film/shots"),
                &mut Person::default(),
            );
            assert_eq!(done.left[0].1, "a folder can't go into itself");
        }
        // The same place through a link.
        symlink("a", p.at("way")).unwrap();
        let done = p.run(
            &p.order(What::Move, &["a/film"], "way/film/shots"),
            &mut Person::default(),
        );
        assert_eq!(done.left.len(), 1);
        assert_eq!(p.text("a/film/script.txt"), "script");
    }

    #[test]
    fn a_copy_beside_its_original_gets_the_next_name() {
        let p = Place::new();
        p.run(
            &p.order(What::Copy, &["a/notes.txt"], "a"),
            &mut Person::default(),
        );
        assert_eq!(p.text("a/notes 2.txt"), "new notes");
        p.run(
            &p.order(What::Move, &["a/notes.txt"], "a"),
            &mut Person::default(),
        );
        assert_eq!(p.text("a/notes.txt"), "new notes");
    }

    #[test]
    fn a_stop_leaves_whole_files_only() {
        let p = Place::new();
        for i in 0..20 {
            p.write(&format!("a/film/shots/{i}.png"), &"x".repeat(100_000));
        }
        let mut person = Person {
            stops_at: Some(1),
            ..Person::default()
        };
        let done = p.run(&p.order(What::Copy, &["a/film"], "b"), &mut person);
        if done.stopped {
            assert!(!p.at("b/film").exists() && done.landed.is_empty());
        }
        assert_eq!(p.text("a/film/script.txt"), "script");
    }

    #[test]
    fn names_what_cant_be_read_and_goes_on() {
        let p = Place::new();
        if rustix::process::getuid().is_root() {
            return;
        }
        fs::set_permissions(p.at("a/film/script.txt"), fs::Permissions::from_mode(0o0)).unwrap();
        let mut person = Person::says(&[(Answer::TryAgain, false), (Answer::Skip, false)]);
        let done = p.run(&p.order(What::Copy, &["a/film"], "b"), &mut person);
        let why = "stuck script.txt: it belongs to the system or to somebody else";
        assert_eq!(person.asked, [why, why]);
        assert_eq!(done.skipped.len(), 1);
        assert_eq!(p.text("b/film/shots/1.png"), "one");
    }

    /// `/dev/shm` is another file system than the temporary folder. Without two, there is nothing to test.
    fn elsewhere() -> Option<(Place, tempfile::TempDir)> {
        let p = Place::new();
        let other = tempfile::tempdir_in("/dev/shm").ok()?;
        (!is_near(&p.at("a"), other.path())).then_some((p, other))
    }

    #[test]
    fn moves_to_another_file_system_and_removes_only_what_it_copied() {
        let Some((p, other)) = elsewhere() else {
            return;
        };
        let mut order = p.order(What::Move, &["a/film", "a/notes.txt"], "b");
        order.into = other.path().to_owned();
        let mut person = Person::default();
        let done = run(&order, &p.trash, &mut person);
        assert_eq!(done.landed.len(), 2, "{:?}", done.left);
        assert!(!p.at("a/film").exists() && !p.at("a/notes.txt").exists());
        assert_eq!(
            fs::read(other.path().join("film/shots/1.png")).unwrap(),
            b"one"
        );
        assert_eq!((person.last.files, person.last.files_done), (3, 3));
    }

    #[test]
    fn what_changed_after_the_copy_stays() {
        let Some((p, other)) = elsewhere() else {
            return;
        };
        let mut order = p.order(What::Move, &["a/film"], "b");
        order.into = other.path().to_owned();
        order.hold = true;
        let mut done = run(&order, &p.trash, &mut Person::default());
        assert!(p.at("a/film/script.txt").exists() && !done.held.is_empty());
        p.write("a/film/script.txt", "saved at the last moment");
        p.write("a/film/new.txt", "new");
        let held = std::mem::take(&mut done.held);
        finish(held, &mut done);
        assert_eq!(p.text("a/film/script.txt"), "saved at the last moment");
        assert_eq!(p.text("a/film/new.txt"), "new");
        assert!(!p.at("a/film/shots").exists());
        assert_eq!(done.stayed.len(), 1);
    }

    #[test]
    fn replaces_across_file_systems() {
        let Some((p, other)) = elsewhere() else {
            return;
        };
        fs::write(other.path().join("notes.txt"), "from the stick").unwrap();
        p.write("b/notes.txt", "old notes");
        let mut order = p.order(What::Move, &[], "b");
        order.items = vec![(other.path().join("notes.txt"), "notes.txt".into())];
        let done = p.run(&order, &mut Person::says(&[(Answer::Replace, false)]));
        assert_eq!(done.landed.len(), 1, "{:?}", done.left);
        assert_eq!(p.text("b/notes.txt"), "from the stick");
        assert!(!other.path().join("notes.txt").exists());
        assert_eq!(p.trash.list(&[]).unwrap().len(), 1);
    }

    #[test]
    fn measures() {
        let p = Place::new();
        let sum = measure(&p.at("a"), &mut |_| true);
        assert_eq!(
            sum,
            Sum {
                files: 3,
                folders: 3,
                bytes: 9 + 6 + 3
            }
        );
    }
}
