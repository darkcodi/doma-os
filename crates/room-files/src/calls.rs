//! What the kernel asks for, one function for each kind.

use crate::disk::{self, Identity, Stat, path_of};
use crate::fs::{Answers, Found, Fs, Listed, Stop, home};
use crate::links;
use crate::locks::{Lock, Locks};
use crate::nodes::{self, Place, Side, Spot};
use crate::wire::{self, Answer, Header, MOST, Reader, init, op, set};
use doma_permissions::Verdict;
use rustix::fs::{
    Access, AtFlags, FallocateFlags, FileType, Gid, Mode, OFlags, RenameFlags, SeekFrom, Timespec,
    Timestamps, UTIME_NOW, UTIME_OMIT, Uid, XattrFlags,
};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// How many seconds the kernel believes what it was told about a file of the owner. Other programs change them, too.
const OWNERS: u64 = 1;
/// The same for the app's own files, which only it changes.
const OWN: u64 = 10;

/// Something that the app has open.
struct Handle {
    node: u64,
    file: Option<OwnedFd>,
    /// For a file of the owner.
    id: Option<Identity>,
    /// Which processes have locks through this one.
    locks: Mutex<Vec<u64>>,
    listing: Mutex<Option<Arc<Listing>>>,
}

struct Listing {
    entries: Vec<Listed>,
    /// A one-time answer covers all the pages of this listing.
    once: bool,
}

pub struct Files {
    pub fs: Fs,
    handles: RwLock<HashMap<u64, Arc<Handle>>>,
    next: AtomicU64,
    locks: Locks,
}

type Done = Result<(), Stop>;

impl Files {
    pub fn new(fs: Fs) -> Files {
        Files {
            fs,
            handles: RwLock::default(),
            next: AtomicU64::new(1),
            locks: Locks::default(),
        }
    }

    /// Does one call and writes the answer. Everything that needs the owner is asked before anything is changed, because the call begins
    /// again after the answer.
    pub fn call(&self, h: &Header, mut body: Reader, a: &Answers, out: &mut Answer) -> Done {
        let b = &mut body;
        match h.opcode {
            op::INIT => self.init(b, out),
            op::LOOKUP => self.lookup(h.node, b.name()?, a, out),
            op::GETATTR => self.getattr(h.node, a, out),
            op::SETATTR => self.setattr(h.node, b, a, out),
            op::READLINK => self.readlink(h.node, a, out),
            op::SYMLINK => self.symlink(h.node, b, a, out),
            op::MKNOD => self.mknod(h.node, b, a, out),
            op::MKDIR => self.mkdir(h.node, b, a, out),
            op::UNLINK => self.remove(h.node, b.name()?, a, false),
            op::RMDIR => self.remove(h.node, b.name()?, a, true),
            op::RENAME => {
                let folder = b.u64()?;
                self.rename(h.node, folder, 0, b, a)
            }
            op::RENAME2 => {
                let (folder, flags, _) = (b.u64()?, b.u32()?, b.u32()?);
                self.rename(h.node, folder, flags, b, a)
            }
            op::LINK => self.hardlink(h.node, b, a, out),
            op::OPEN => self.open(h.node, b.u32()?, a, out),
            op::CREATE => self.create(h.node, b, a, out),
            op::READ => self.read(b, out),
            op::WRITE => self.write(b, out),
            op::FLUSH => self.flush(b),
            op::RELEASE | op::RELEASEDIR => self.release(b),
            op::FSYNC | op::FSYNCDIR => self.fsync(h.node, b),
            op::OPENDIR => self.opendir(h.node, a, out),
            op::READDIR => self.readdir(h.node, b, a, false, out),
            op::READDIRPLUS => self.readdir(h.node, b, a, true, out),
            op::STATFS => self.statfs(h.node, out),
            op::ACCESS => self.access(h.node, b.u32()?, a),
            op::SETXATTR => self.setxattr(h.node, b, a),
            op::GETXATTR => self.getxattr(h.node, b, a, out),
            op::LISTXATTR => self.listxattr(h.node, b, a, out),
            op::REMOVEXATTR => self.removexattr(h.node, b, a),
            op::GETLK => self.getlk(b, out),
            op::SETLK => self.setlk(b, false),
            op::SETLKW => self.setlk(b, true),
            op::FALLOCATE => self.fallocate(b),
            op::LSEEK => self.lseek(b, out),
            op::COPY_FILE_RANGE => self.copy(b, out),
            op::IOCTL => Err(Errno::NOTTY.into()),
            op::DESTROY => Ok(()),
            _ => Err(Errno::NOSYS.into()),
        }
    }

    pub fn forget(&self, h: &Header, mut b: Reader) -> Result<(), Errno> {
        let mut nodes = self.fs.nodes.lock().unwrap();
        if h.opcode == op::FORGET {
            nodes.forget(h.node, b.u64()?);
            return Ok(());
        }
        let (count, _) = (b.u32()?, b.u32()?);
        for _ in 0..count {
            let (node, times) = (b.u64()?, b.u64()?);
            nodes.forget(node, times);
        }
        Ok(())
    }

    fn init(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (major, minor, ahead, flags) = (b.u32()?, b.u32()?, b.u32()?, b.u32()?);
        if major != 7 || minor < 31 {
            return Err(Errno::PROTO.into());
        }
        let flags = flags & init::WANTED;
        out.u32s([7, 36.min(minor), ahead.max(MOST as u32), flags]);
        out.put(&64u16.to_ne_bytes()); // Requests at once that nobody waits for
        out.put(&48u16.to_ne_bytes());
        out.u32s([MOST as u32, 1]); // Times are exact to the nanosecond
        out.put(&((MOST / 4096) as u16).to_ne_bytes());
        out.put(&[0; 2]);
        out.put(&[0; 32]);
        Ok(())
    }

    // Answers

    /// Always the true ones, also before the owner has decided. Programs ask for the size before they open a file and then read that
    /// much, and copies get the time from here. With a size of 0, a full file would look empty to them.
    fn attributes(&self, stat: &Stat, out: &mut Answer) {
        let number = self.fs.number(stat.id.dev, stat.id.ino);
        out.u64s([number, stat.size, stat.blocks]);
        let times = [stat.atime, stat.mtime, stat.ctime];
        out.u64s(times.map(|t| t.0 as u64));
        out.u32s(times.map(|t| t.1));
        // A group that a namespace doesn't know would make a file unwritable there.
        out.u32s([stat.mode, stat.nlink, stat.uid, self.fs.gid]);
        out.u32s([stat.rdev, stat.blksize, 0]);
    }

    /// The kernel remembers nothing about what the app may not read, so that the next answer counts at once.
    fn seconds(side: Side, shown: bool) -> u64 {
        match (side, shown) {
            (_, false) => 0,
            (Side::Own, true) => OWN,
            _ => OWNERS,
        }
    }

    /// Tells the kernel a name.
    fn entry(&self, folder: u64, name: &OsStr, found: &Found, out: &mut Answer) -> u64 {
        let side = found.place.side;
        self.tell(folder, name, side, &found.stat, found.shown, out)
    }

    fn tell(
        &self,
        folder: u64,
        name: &OsStr,
        side: Side,
        stat: &Stat,
        shown: bool,
        out: &mut Answer,
    ) -> u64 {
        let mut nodes = self.fs.nodes.lock().unwrap();
        let node = nodes.enter(folder, name, side, stat.id);
        drop(nodes);
        let seconds = Self::seconds(side, shown);
        out.u64s([node, 0, seconds, seconds, 0]);
        self.attributes(stat, out);
        node
    }

    // Where something is

    fn spot(&self, node: u64) -> Result<Spot, Errno> {
        self.fs.nodes.lock().unwrap().spot(node)
    }

    /// The place of something that isn't one of the folders which are only there to hold others.
    fn place(&self, node: u64) -> Result<Place, Errno> {
        match self.spot(node)? {
            Spot::Top | Spot::Others => Err(Errno::PERM),
            Spot::Home => Ok(home(Side::Own)),
            Spot::In(place) => Ok(place),
        }
    }

    /// The place, if the same file is still there.
    fn known(&self, node: u64) -> Result<(Place, Stat), Errno> {
        let place = self.place(node)?;
        let stat = self.fs.stat(&place).map_err(|e| match e {
            Errno::NOENT => Errno::STALE,
            other => other,
        })?;
        self.same(node, &stat)?;
        Ok((place, stat))
    }

    fn same(&self, node: u64, stat: &Stat) -> Result<(), Errno> {
        let id = self.fs.nodes.lock().unwrap().identity(node);
        match id.is_none_or(|id| id == stat.id) {
            true => Ok(()),
            false => Err(Errno::STALE),
        }
    }

    /// Opens what this number stands for, and nothing that has taken its name.
    fn reach(&self, node: u64, place: &Place, flags: OFlags) -> Result<(OwnedFd, Stat), Errno> {
        // `NONBLOCK`, or a pipe that somebody has put there would hold us.
        let flags = match flags.contains(OFlags::PATH) {
            true => flags,
            false => flags | OFlags::NONBLOCK,
        };
        let open = self.fs.open(place, flags, Mode::empty());
        let open = open.map_err(|e| match e {
            Errno::LOOP | Errno::NOENT | Errno::NOTDIR | Errno::NXIO => Errno::STALE,
            other => other,
        })?;
        let stat = disk::stat(&open, OsStr::new(""))?;
        self.same(node, &stat)?;
        Ok((open, stat))
    }

    /// A descriptor for everything but reading and writing: chmod, times and notes. Also for a file that is open and has no name.
    fn hold(&self, node: u64, a: &Answers, change: bool) -> Result<(String, OwnedFd, Stat), Stop> {
        match self.known(node) {
            Ok((place, stat)) => {
                if change {
                    self.fs.right(a, &place, &stat, true)?;
                }
                let (file, stat) = self.reach(node, &place, OFlags::PATH | OFlags::NOFOLLOW)?;
                Ok((path_of(&file), file, stat))
            }
            Err(error) => {
                let handle = self.an_open_one(node).ok_or(error)?;
                let file = handle.file.as_ref().ok_or(error)?;
                // Nobody knows where it is now, and so not what the answers say. To change it is only for who could write into it.
                let writes = rustix::fs::fcntl_getfl(file)? & OFlags::RWMODE != OFlags::RDONLY;
                if change && handle.id.is_some() && !writes {
                    return Err(Errno::ACCESS.into());
                }
                let file = rustix::io::fcntl_dupfd_cloexec(file, 0)?;
                let stat = disk::stat(&file, OsStr::new(""))?;
                Ok((path_of(&file), file, stat))
            }
        }
    }

    fn an_open_one(&self, node: u64) -> Option<Arc<Handle>> {
        let handle = self.fs.nodes.lock().unwrap().an_open_one(node)?;
        self.handle(handle).ok()
    }

    fn handle(&self, number: u64) -> Result<Arc<Handle>, Errno> {
        let handles = self.handles.read().unwrap();
        handles.get(&number).cloned().ok_or(Errno::BADF)
    }

    /// The same for a file.
    fn file(&self, number: u64) -> Result<Arc<Handle>, Errno> {
        self.handle(number)
            .and_then(|h| h.file.is_some().then_some(h).ok_or(Errno::BADF))
    }

    fn opened(&self, node: u64, file: Option<OwnedFd>, id: Option<Identity>) -> u64 {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        if let Some(id) = id {
            self.fs.used(id);
        }
        let handle = Handle {
            node,
            file,
            id,
            locks: Mutex::default(),
            listing: Mutex::default(),
        };
        let mut handles = self.handles.write().unwrap();
        handles.insert(number, Arc::new(handle));
        drop(handles);
        self.fs.nodes.lock().unwrap().opened(node, number);
        number
    }

    // Names

    fn lookup(&self, folder: u64, name: &OsStr, a: &Answers, out: &mut Answer) -> Done {
        let spot = self.spot(folder)?;
        let fixed = match &spot {
            Spot::Top if name == "home" => Some(nodes::HOME),
            Spot::Top if name == "others" => Some(nodes::OTHERS),
            Spot::Others => {
                let n = name.to_str().and_then(|n| n.parse::<u64>().ok());
                n.filter(|n| *n < self.fs.folders.others.len() as u64)
                    .map(|n| nodes::FIRST_OTHER + n)
            }
            _ => None,
        };
        if let Some(node) = fixed {
            out.u64s([node, 0, OWN, 0, 0]);
            self.fixed(node, a, out)?;
            return Ok(());
        }
        let found = self.fs.child(a, &spot, name, None)?;
        self.entry(folder, name, &found, out);
        Ok(())
    }

    /// The attributes of the folders that hold the others, and of the tops of the places. Those must be there, also while no drive is.
    fn fixed(&self, node: u64, a: &Answers, out: &mut Answer) -> Result<bool, Errno> {
        let place = match self.spot(node)? {
            Spot::Top | Spot::Others => None,
            Spot::Home => Some(home(Side::Own)),
            Spot::In(place) => Some(place),
        };
        let known = place.and_then(|place| Some((self.fs.stat(&place).ok()?, place)));
        let shown = known
            .as_ref()
            .is_some_and(|(stat, place)| self.fs.shown(a, place, stat));
        let stat = known.map(|(stat, _)| stat).unwrap_or(Stat {
            id: Identity {
                dev: (0, 0),
                ino: node,
                born: (0, 0),
            },
            mode: FileType::Directory.as_raw_mode() | 0o500,
            nlink: 2,
            uid: self.fs.uid,
            rdev: 0,
            blksize: 4096,
            size: 0,
            blocks: 0,
            atime: (0, 0),
            mtime: (0, 0),
            ctime: (0, 0),
        });
        self.attributes(&stat, out);
        Ok(shown)
    }

    fn getattr(&self, node: u64, a: &Answers, out: &mut Answer) -> Done {
        let is_top = matches!(self.spot(node), Ok(Spot::Top | Spot::Others | Spot::Home))
            || matches!(self.spot(node), Ok(Spot::In(place)) if place.rel.as_os_str().is_empty());
        if is_top {
            out.u64s([0, 0]);
            self.fixed(node, a, out)?;
            return Ok(());
        }
        let (stat, side, shown) = match self.known(node) {
            Ok((place, stat)) => {
                if self.fs.closed(&place) {
                    return Err(Errno::STALE.into());
                }
                let shown = self.fs.shown(a, &place, &stat);
                (stat, place.side, shown)
            }
            Err(error) => {
                // It has no name any more, but it is open.
                let handle = self.an_open_one(node).ok_or(error)?;
                let file = handle.file.as_ref().ok_or(error)?;
                (disk::stat(file, OsStr::new(""))?, Side::Owner, true)
            }
        };
        out.u64s([Self::seconds(side, shown), 0]);
        self.attributes(&stat, out);
        Ok(())
    }

    fn setattr(&self, node: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (valid, _) = (b.u32()?, b.u32()?);
        let (fh, size, _owner) = (b.u64()?, b.u64()?, b.u64()?);
        let times = [b.u64()? as i64, b.u64()? as i64];
        let _changed = b.u64()?;
        let nanoseconds = [b.u32()?, b.u32()?];
        let (_changed, mode, _) = (b.u32()?, b.u32()?, b.u32()?);
        let (uid, gid) = (b.u32()?, b.u32()?);

        if valid & set::SIZE != 0 {
            // Whoever has it open for writing has had the right for that. An old descriptor for reading fails by itself.
            let open = (valid & set::FH != 0).then(|| self.file(fh)).transpose()?;
            match open.as_ref().and_then(|h| h.file.as_ref()) {
                Some(file) => rustix::fs::ftruncate(file, size)?,
                None => {
                    let (place, stat) = self.known(node)?;
                    self.fs.right(a, &place, &stat, true)?;
                    let (file, _) = self.reach(node, &place, OFlags::WRONLY)?;
                    rustix::fs::ftruncate(file, size)?;
                }
            }
        }
        let others = set::MODE | set::UID | set::GID | set::ATIME | set::MTIME;
        if valid & others != 0 {
            let (path, file, stat) = self.hold(node, a, true)?;
            if valid & (set::UID | set::GID) != 0 {
                let foreign = (valid & set::UID != 0 && uid != self.fs.uid)
                    || (valid & set::GID != 0 && gid != self.fs.gid);
                if foreign || stat.uid != self.fs.uid {
                    return Err(Errno::PERM.into());
                }
                let gid = (valid & set::GID != 0).then(|| Gid::from_raw(gid));
                let flags = AtFlags::EMPTY_PATH;
                rustix::fs::chownat(&file, "", None::<Uid>, gid, flags)?;
            }
            if valid & set::MODE != 0 {
                if stat.is_link() {
                    return Err(Errno::OPNOTSUPP.into());
                }
                let mode = Mode::from_raw_mode(harmless(mode, stat.is_folder()));
                rustix::fs::chmod(&path, mode)?;
            }
            if valid & (set::ATIME | set::MTIME) != 0 {
                let time = |n: usize, is_set: u32, is_now: u32| Timespec {
                    tv_sec: times[n],
                    tv_nsec: match valid {
                        v if v & is_set == 0 => UTIME_OMIT as _,
                        v if v & is_now != 0 => UTIME_NOW as _,
                        _ => nanoseconds[n].into(),
                    },
                };
                let times = Timestamps {
                    last_access: time(0, set::ATIME, set::ATIME_NOW),
                    last_modification: time(1, set::MTIME, set::MTIME_NOW),
                };
                rustix::fs::utimensat(&file, "", &times, AtFlags::EMPTY_PATH)?;
            }
        }
        self.getattr(node, a, out)
    }

    fn readlink(&self, node: u64, a: &Answers, out: &mut Answer) -> Done {
        let (place, _) = self.known(node)?;
        let target = self.fs.link(&place)?;
        // The kernel needs it to go there, so it is no question. But nobody hears of a closed folder this way.
        if place.side == Side::Owner && self.fs.look(a, &place, false, false) != Verdict::Yes {
            let folder = place.parent().unwrap_or(place.clone());
            let there = self.fs.path(&folder).join(&target);
            if self
                .fs
                .place_of(&tidied(&there))
                .is_some_and(|p| self.fs.closed(&p))
            {
                return Err(Errno::NOENT.into());
            }
        }
        out.put(target.as_bytes());
        Ok(())
    }

    // Making

    /// Where something new goes. It must not be there yet.
    fn new_place(&self, folder: u64, name: &OsStr, a: &Answers) -> Result<Place, Errno> {
        let spot = self.spot(folder)?;
        match self.fs.child(a, &spot, name, None) {
            Ok(_) => Err(Errno::EXIST),
            Err(Errno::NOENT) => match spot {
                Spot::Home => Ok(self.fs.new_at_home(a, name)),
                Spot::In(place) => Ok(place.join(name)),
                _ => Err(Errno::PERM),
            },
            Err(error) => Err(error),
        }
    }

    /// Tells the kernel about something that was just made.
    fn made(
        &self,
        folder: u64,
        place: Place,
        beside: Option<Place>,
        out: &mut Answer,
    ) -> Result<u64, Errno> {
        let stat = self.fs.stat(&place)?;
        if beside.is_some() {
            self.fs.made(&place, stat.id, beside);
        }
        let name = place.name().to_owned();
        let shown = true;
        let found = Found { place, stat, shown };
        Ok(self.entry(folder, &name, &found, out))
    }

    fn symlink(&self, folder: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (name, target) = (b.name()?, b.text()?);
        let place = self.new_place(folder, name, a)?;
        let _still = self.fs.moving.read().unwrap();
        let beside = self.fs.right_to_make(a, &place, folder, false)?;
        if place.side == Side::Owner {
            let around = place.parent().ok_or(Errno::PERM)?;
            if !links::stays_inside(&self.fs, a, &around, target) {
                return Err(Errno::PERM.into());
            }
        }
        rustix::fs::symlinkat(target, self.fs.around(&place)?, name)?;
        self.made(folder, place, beside, out)?;
        Ok(())
    }

    fn mknod(&self, folder: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (mode, _device, _mask, _) = (b.u32()?, b.u32()?, b.u32()?, b.u32()?);
        let name = b.name()?;
        let place = self.new_place(folder, name, a)?;
        let kind = FileType::from_raw_mode(mode);
        let mode = Mode::from_raw_mode(harmless(mode, false));
        match kind {
            FileType::RegularFile => {}
            // Nobody else waits at a pipe or a socket that an app has put into a folder.
            FileType::Fifo | FileType::Socket if place.side != Side::Owner => {}
            _ => return Err(Errno::PERM.into()),
        }
        let beside = self.fs.right_to_make(a, &place, folder, false)?;
        let around = self.fs.around(&place)?;
        rustix::fs::mknodat(around, name, kind, mode, 0)?;
        self.made(folder, place, beside, out)?;
        Ok(())
    }

    fn mkdir(&self, folder: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (mode, _mask) = (b.u32()?, b.u32()?);
        let name = b.name()?;
        let place = self.new_place(folder, name, a)?;
        self.fs.right_to_make(a, &place, folder, true)?;
        let mode = Mode::from_raw_mode(harmless(mode, true));
        rustix::fs::mkdirat(self.fs.around(&place)?, name, mode)?;
        self.made(folder, place, None, out)?;
        Ok(())
    }

    fn create(&self, folder: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (flags, mode, _mask, _) = (b.u32()?, b.u32()?, b.u32()?, b.u32()?);
        let name = b.name()?;
        let how = OFlags::from_bits_retain(flags);
        let spot = self.spot(folder)?;
        let there = match self.fs.child(a, &spot, name, None) {
            Ok(_) if how.contains(OFlags::EXCL) => return Err(Errno::EXIST.into()),
            Ok(found) => Some(found),
            Err(Errno::NOENT) => None,
            Err(error) => return Err(error.into()),
        };
        // Somebody else was quicker.
        if let Some(found) = there {
            if !found.stat.is_file() {
                return Err(Errno::STALE.into());
            }
            self.may_open(&found.place, &found.stat, how, a)?;
            let node = self.entry(folder, name, &found, out);
            let begin = out.len();
            let result = self.open(node, flags, a, out);
            if result.is_err() {
                out.back_to(begin);
                self.fs.nodes.lock().unwrap().forget(node, 1);
            }
            return result;
        }
        let place = self.new_place(folder, name, a)?;
        let beside = self.fs.right_to_make(a, &place, folder, false)?;
        let mode = Mode::from_raw_mode(harmless(mode, false));
        let flags = kept(how) | OFlags::CREATE | OFlags::EXCL;
        let file = self.fs.open(&place, flags, mode).map_err(|e| match e {
            Errno::EXIST | Errno::LOOP if !how.contains(OFlags::EXCL) => Errno::STALE,
            other => other,
        })?;
        let stat = disk::stat(&file, OsStr::new(""))?;
        if beside.is_some() {
            self.fs.made(&place, stat.id, beside);
        }
        let id = (place.side == Side::Owner).then_some(stat.id);
        let shown = true;
        let node = self.entry(folder, name, &Found { place, stat, shown }, out);
        let handle = self.opened(node, Some(file), id);
        out.u64s([handle]);
        out.u32s([0, 0]);
        Ok(())
    }

    // Changing names

    fn remove(&self, folder: u64, name: &OsStr, a: &Answers, is_folder: bool) -> Done {
        let spot = self.spot(folder)?;
        let found = self.fs.child(a, &spot, name, None)?;
        match (found.stat.is_folder(), is_folder) {
            (true, false) => return Err(Errno::ISDIR.into()),
            (false, true) => return Err(Errno::NOTDIR.into()),
            _ => {}
        }
        self.fs.right(a, &found.place, &found.stat, true)?;
        let flags = match is_folder {
            true => AtFlags::REMOVEDIR,
            false => AtFlags::empty(),
        };
        rustix::fs::unlinkat(self.fs.around(&found.place)?, name, flags)?;
        self.fs.nodes.lock().unwrap().leave(folder, name);
        self.fs.made(&found.place, found.stat.id, None);
        Ok(())
    }

    fn rename(&self, from: u64, to: u64, flags: u32, b: &mut Reader, a: &Answers) -> Done {
        let (old, new) = (b.name()?, b.name()?);
        let flags = RenameFlags::from_bits(flags).ok_or(Errno::INVAL)?;
        let exchange = flags.contains(RenameFlags::EXCHANGE);
        if flags.contains(RenameFlags::WHITEOUT) {
            return Err(Errno::INVAL.into());
        }
        let source = self.fs.child(a, &self.spot(from)?, old, None)?;
        let spot = self.spot(to)?;
        let target = match self.fs.child(a, &spot, new, None) {
            Ok(found) => Some(found),
            Err(Errno::NOENT) => None,
            Err(error) => return Err(error.into()),
        };
        match &target {
            Some(_) if flags.contains(RenameFlags::NOREPLACE) => return Err(Errno::EXIST.into()),
            None if exchange => return Err(Errno::NOENT.into()),
            _ => {}
        }
        let place = match (&target, &spot) {
            (Some(found), _) => found.place.clone(),
            (None, Spot::Home) => self.fs.new_at_home(a, new),
            (None, Spot::In(place)) => place.join(new),
            _ => return Err(Errno::PERM.into()),
        };
        // A new file that takes the place of the owner's at the top of Home, where new files are the app's own.
        let saves = (source.place.side, place.side) == (Side::Own, Side::Owner)
            && spot == Spot::Home
            && !exchange
            && source.stat.is_file()
            && target.as_ref().is_none_or(|found| found.stat.is_file());
        if source.place.side != place.side && !saves {
            return Err(Errno::XDEV.into());
        }
        // First everything that may be a question.
        self.fs.right(a, &source.place, &source.stat, true)?;
        let beside = match &target {
            Some(found) => {
                self.fs.right(a, &found.place, &found.stat, true)?;
                self.fs.has_made(a, &found.place, &found.stat.id)
            }
            None => {
                let is_folder = source.stat.is_folder();
                self.fs.right_to_make(a, &place, to, is_folder)?
            }
        };
        if saves {
            let id = self.carry(&source, &place, target.is_some())?;
            let mut nodes = self.fs.nodes.lock().unwrap();
            nodes.rename((from, old), (to, new), false);
            nodes.becomes(to, new, Side::Owner, id);
            return Ok(());
        }
        let _alone = self.fs.moving.write().unwrap();
        if place.side == Side::Owner {
            // Something else can have come there since, such as a link.
            for found in std::iter::once(&source).chain(&target) {
                if self.fs.stat(&found.place)?.id != found.stat.id {
                    return Err(Errno::STALE.into());
                }
            }
            self.can_move(&source, &place, a)?;
            if let Some(found) = target.as_ref().filter(|_| exchange) {
                self.can_move(found, &source.place, a)?;
            }
        }
        let (folder, new_folder) = (self.fs.around(&source.place)?, self.fs.around(&place)?);
        let go = |flags| rustix::fs::renameat_with(&folder, old, &new_folder, new, flags);
        match &target {
            Some(_) => go(flags)?,
            // Something is there that the app doesn't know of, or that has just come. It must not be replaced.
            None => match go(flags | RenameFlags::NOREPLACE) {
                Err(Errno::INVAL | Errno::NOSYS) if disk::stat(&new_folder, new).is_err() => {
                    go(flags)?
                }
                other => other?,
            },
        }
        let mut nodes = self.fs.nodes.lock().unwrap();
        nodes.rename((from, old), (to, new), exchange);
        drop(nodes);
        // It is as good as the file whose place it has taken. The right for that one counts from now on.
        if place.side == Side::Owner {
            let before = self.fs.has_made(a, &source.place, &source.stat.id);
            self.fs.made(&source.place, source.stat.id, None);
            self.fs.made(&place, source.stat.id, beside);
            if let Some(found) = target.filter(|_| exchange) {
                self.fs.made(&source.place, found.stat.id, before);
            }
        }
        Ok(())
    }

    /// Brings a file of the app over to the owner's. The two can be on different disks, so it is a copy, which is there in one step
    /// and whole. Until then, the old one stays.
    fn carry(&self, source: &Found, place: &Place, replaces: bool) -> Result<Identity, Stop> {
        let from = self.fs.open(
            &source.place,
            OFlags::RDONLY | OFlags::NONBLOCK,
            Mode::empty(),
        )?;
        if disk::stat(&from, OsStr::new(""))?.id != source.stat.id {
            return Err(Errno::STALE.into());
        }
        let folder = place.parent().ok_or(Errno::BUSY)?;
        let mode = Mode::from_raw_mode(harmless(source.stat.mode, false));
        let copy = self
            .fs
            .open(&folder, OFlags::WRONLY | OFlags::TMPFILE, mode);
        // Programs know what to do then.
        let copy = copy.map_err(|_| Errno::XDEV)?;
        let (mut from, mut copy) = (File::from(from), File::from(copy));
        std::io::copy(&mut from, &mut copy).map_err(error_of)?;
        rustix::fs::fchmod(&copy, mode)?;
        copy.sync_all().map_err(error_of)?;
        let (folder, open) = (self.fs.around(place)?, path_of(&copy));
        let link = |name: &OsStr| {
            let follow = AtFlags::SYMLINK_FOLLOW;
            rustix::fs::linkat(rustix::fs::CWD, open.as_str(), &folder, name, follow)
        };
        if replaces {
            let number = self.next.fetch_add(1, Ordering::Relaxed);
            let between = format!(".doma-{}-{number}.part", std::process::id());
            link(OsStr::new(&between))?;
            let put = rustix::fs::renameat(&folder, between.as_str(), &folder, place.name());
            put.inspect_err(|_| {
                let _ = rustix::fs::unlinkat(&folder, between.as_str(), AtFlags::empty());
            })?;
        } else {
            link(place.name())?;
        }
        let own = self.fs.around(&source.place)?;
        rustix::fs::unlinkat(own, source.place.name(), AtFlags::empty())?;
        Ok(disk::stat(&copy, OsStr::new(""))?.id)
    }

    fn can_move(&self, what: &Found, to: &Place, a: &Answers) -> Result<(), Errno> {
        if what.stat.is_folder() {
            return self.fs.can_move(a, &what.place, to);
        }
        if what.stat.is_link() && what.place.parent() != to.parent() {
            let target = self.fs.link(&what.place)?;
            let around = to.parent().ok_or(Errno::PERM)?;
            if !links::stays_inside(&self.fs, a, &around, &target) {
                return Err(Errno::PERM);
            }
        }
        Ok(())
    }

    fn hardlink(&self, folder: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let node = b.u64()?;
        let name = b.name()?;
        // Nobody puts something else there after this was looked at.
        let _still = self.fs.moving.read().unwrap();
        let (from, stat) = self.known(node)?;
        let place = self.new_place(folder, name, a)?;
        if from.side != place.side {
            return Err(Errno::XDEV.into());
        }
        let mut beside = None;
        if from.side == Side::Owner {
            self.fs.right(a, &from, &stat, true)?;
            if self.fs.has_made(a, &from, &stat.id).is_some() {
                beside = self.fs.right_to_make(a, &place, folder, false)?;
            } else if !self.one_right_for_both(&from, &place, a) {
                return Err(Errno::PERM.into());
            }
            // Somewhere else, a link leads somewhere else.
            let (place_of_it, shown) = (from.clone(), true);
            let what = Found {
                place: place_of_it,
                stat,
                shown,
            };
            self.can_move(&what, &place, a)?;
        }
        let folders = (self.fs.around(&from)?, self.fs.around(&place)?);
        let flags = AtFlags::empty();
        rustix::fs::linkat(folders.0, from.name(), folders.1, name, flags)?;
        self.made(folder, place, beside, out)?;
        Ok(())
    }

    /// A file with two names has two rules. So a second name is fine only where one folder around both gives the right for both. Or it
    /// would still be open here after the owner has closed it there.
    fn one_right_for_both(&self, one: &Place, other: &Place, a: &Answers) -> bool {
        if one.space != other.space {
            return false;
        }
        let same = |(a, b): &(std::path::Component, std::path::Component)| a == b;
        let parts = one.rel.components().zip(other.rel.components());
        let rel = parts.take_while(same).map(|(part, _)| part).collect();
        let around = Place { rel, ..one.clone() };
        self.fs.look(a, &around, true, true) == Verdict::Yes
            && self.fs.look(a, other, false, true) == Verdict::Yes
    }

    // Open files

    /// Whether the app may open this. This is where most questions come from.
    fn may_open(&self, place: &Place, stat: &Stat, how: OFlags, a: &Answers) -> Done {
        let reads = (how & OFlags::RWMODE) == OFlags::RDONLY;
        let change = !reads || how.contains(OFlags::TRUNC);
        self.fs.right(a, place, stat, change)
    }

    fn open(&self, node: u64, flags: u32, a: &Answers, out: &mut Answer) -> Done {
        let how = OFlags::from_bits_retain(flags);
        let (place, stat) = self.known(node)?;
        self.fs.still(a, &place)?;
        self.may_open(&place, &stat, how, a)?;
        let (file, stat) = self.reach(node, &place, kept(how))?;
        if !stat.is_file() {
            return Err(Errno::STALE.into());
        }
        if how.contains(OFlags::TRUNC) {
            rustix::fs::ftruncate(&file, 0)?;
        }
        // What the kernel still has of it is good, if nobody has changed the file.
        let looks = (stat.mtime, stat.ctime, stat.size);
        let mut answer = 0;
        if self.fs.nodes.lock().unwrap().looks_the_same(node, looks) {
            answer |= wire::FOPEN_KEEP_CACHE;
        }
        if (how & OFlags::RWMODE) == OFlags::RDONLY {
            answer |= wire::FOPEN_NOFLUSH;
        }
        let id = (place.side == Side::Owner).then_some(stat.id);
        let handle = self.opened(node, Some(file), id);
        out.u64s([handle]);
        out.u32s([answer, 0]);
        Ok(())
    }

    fn read(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (fh, offset, size) = (b.u64()?, b.u64()?, b.u32()?);
        let handle = self.file(fh)?;
        let file = handle.file.as_ref().unwrap();
        let n = rustix::io::pread(file, out.space(size as usize), offset)?;
        out.filled(n);
        Ok(())
    }

    fn write(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (fh, offset, size) = (b.u64()?, b.u64()?, b.u32()?);
        b.take(20)?;
        let data = b.take(size as usize)?;
        let handle = self.file(fh)?;
        let file = handle.file.as_ref().unwrap();
        let mut done = 0;
        while done < data.len() {
            match rustix::io::pwrite(file, &data[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(Errno::INTR) => {}
                Err(_) if done > 0 => break,
                Err(error) => return Err(error.into()),
            }
        }
        out.u32s([done as u32, 0]);
        Ok(())
    }

    fn flush(&self, b: &mut Reader) -> Done {
        let (fh, _, owner) = (b.u64()?, b.u64()?, b.u64()?);
        let handle = self.handle(fh)?;
        self.locks.leave(handle.node, owner);
        Ok(())
    }

    fn release(&self, b: &mut Reader) -> Done {
        let fh = b.u64()?;
        let handle = self.handles.write().unwrap().remove(&fh);
        let Some(handle) = handle else { return Ok(()) };
        for owner in handle.locks.lock().unwrap().drain(..) {
            self.locks.leave(handle.node, owner);
        }
        if let Some(id) = handle.id {
            self.fs.unused(id);
        }
        self.fs.nodes.lock().unwrap().closed(handle.node, fh);
        Ok(())
    }

    fn fsync(&self, node: u64, b: &mut Reader) -> Done {
        let (fh, only_data) = (b.u64()?, b.u32()? & 1 != 0);
        let handle = self.handle(fh)?;
        match &handle.file {
            Some(file) if only_data => rustix::fs::fdatasync(file)?,
            Some(file) => rustix::fs::fsync(file)?,
            None => {
                let place = self.place(node)?;
                let flags = OFlags::RDONLY | OFlags::DIRECTORY;
                rustix::fs::fsync(self.fs.open(&place, flags, Mode::empty())?)?;
            }
        }
        Ok(())
    }

    fn fallocate(&self, b: &mut Reader) -> Done {
        let (fh, offset, length, mode) = (b.u64()?, b.u64()?, b.u64()?, b.u32()?);
        let handle = self.file(fh)?;
        let mode = FallocateFlags::from_bits(mode).ok_or(Errno::OPNOTSUPP)?;
        rustix::fs::fallocate(handle.file.as_ref().unwrap(), mode, offset, length)?;
        Ok(())
    }

    fn lseek(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (fh, offset, whence) = (b.u64()?, b.u64()?, b.u32()?);
        let handle = self.file(fh)?;
        let to = match whence as i32 {
            libc::SEEK_DATA => SeekFrom::Data(offset),
            libc::SEEK_HOLE => SeekFrom::Hole(offset),
            _ => return Err(Errno::INVAL.into()),
        };
        out.u64s([rustix::fs::seek(handle.file.as_ref().unwrap(), to)?]);
        Ok(())
    }

    fn copy(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (from, mut start, _node) = (b.u64()?, b.u64()?, b.u64()?);
        let (to, mut end, length) = (b.u64()?, b.u64()?, b.u64()?);
        let (from, to) = (self.file(from)?, self.file(to)?);
        let (source, target) = (from.file.as_ref().unwrap(), to.file.as_ref().unwrap());
        let most = length.min(1 << 30) as usize;
        let n =
            rustix::fs::copy_file_range(source, Some(&mut start), target, Some(&mut end), most)?;
        out.u32s([n as u32, 0]);
        Ok(())
    }

    // Folders

    fn opendir(&self, node: u64, a: &Answers, out: &mut Answer) -> Done {
        if let Spot::In(place) = self.spot(node)? {
            self.fs.still(a, &place)?;
        }
        out.u64s([self.opened(node, None, None)]);
        out.u32s([0, 0]);
        Ok(())
    }

    /// The owner is asked here and not when the folder is opened: programs also open folders that they never look into.
    fn readdir(
        &self,
        node: u64,
        b: &mut Reader,
        a: &Answers,
        more: bool,
        out: &mut Answer,
    ) -> Done {
        let (fh, offset, size) = (b.u64()?, b.u64()?, b.u32()?);
        let handle = self.handle(fh)?;
        let spot = self.spot(node)?;
        if let Spot::In(place) = &spot {
            // A directory can stay open while the owner switches to or from Empty folder.
            self.fs.still(a, place)?;
        }
        let known = handle.listing.lock().unwrap().clone();
        let listing = match known {
            Some(listing) if offset > 0 => {
                if let Spot::In(place) = &spot {
                    match self.fs.look(a, place, true, false) {
                        Verdict::Yes => {}
                        Verdict::Ask if listing.once => {}
                        _ => return Err(Errno::ACCESS.into()),
                    }
                }
                listing
            }
            _ => {
                let mut all: Vec<Listed> = [".", ".."]
                    .into_iter()
                    .map(|name| Listed {
                        name: name.into(),
                        number: node,
                        kind: FileType::Directory,
                    })
                    .collect();
                all.extend(self.fs.listing(a, &spot)?);
                let once = matches!(&spot, Spot::In(place) if
                    a.contains(&(self.fs.request(place, true, false), Verdict::Yes)));
                let all = Arc::new(Listing { entries: all, once });
                *handle.listing.lock().unwrap() = Some(all.clone());
                all
            }
        };
        let (folder, all_open) = match &spot {
            Spot::In(place) if more => {
                let folder = self.fs.folder(place)?;
                let side = self.fs.all_open(a, place).then_some(place.side);
                (Some(folder), side)
            }
            _ => (None, None),
        };
        let size = (size as usize).min(MOST);
        for (n, line) in listing.entries.iter().enumerate().skip(offset as usize) {
            let name = line.name.as_bytes();
            let head = if more { 128 } else { 0 };
            let length = (24 + name.len()).next_multiple_of(8);
            if out.len() + head + length > size {
                break;
            }
            if more {
                let known = match (name, &folder, all_open) {
                    (b"." | b"..", ..) => None,
                    (_, Some(folder), Some(side)) => disk::stat(folder, &line.name)
                        .ok()
                        .filter(|stat| !self.fs.is_shut(stat))
                        .map(|stat| self.tell(node, &line.name, side, &stat, true, out)),
                    _ => (self.fs.child(a, &spot, &line.name, folder.as_ref()).ok())
                        .map(|found| self.entry(node, &line.name, &found, out)),
                };
                if known.is_none() {
                    out.put(&[0; 128]);
                }
            }
            out.u64s([line.number, n as u64 + 1]);
            out.u32s([name.len() as u32, line.kind.as_raw_mode() >> 12]);
            out.put(name);
            out.put(&[0; 8][..length - 24 - name.len()]);
        }
        Ok(())
    }

    fn statfs(&self, node: u64, out: &mut Answer) -> Done {
        let place = match self.spot(node) {
            Ok(Spot::In(place)) => place,
            _ => home(Side::Owner),
        };
        let folder = match self.fs.folder(&place) {
            Err(Errno::STALE) => self.fs.around(&place),
            other => other,
        };
        let folder = folder.or_else(|_| self.fs.folder(&home(Side::Owner)))?;
        let s = rustix::fs::fstatvfs(folder)?;
        out.u64s([s.f_blocks, s.f_bfree, s.f_bavail, s.f_files, s.f_ffree]);
        out.u32s([s.f_bsize as u32, s.f_namemax as u32, s.f_frsize as u32, 0]);
        out.u32s([0; 6]);
        Ok(())
    }

    /// `access` is no question: programs ask it for everything that they show. What the owner may still allow counts as allowed.
    fn access(&self, node: u64, mask: u32, a: &Answers) -> Done {
        let place = match self.spot(node)? {
            Spot::In(place) if !place.rel.as_os_str().is_empty() => place,
            _ => return Ok(()),
        };
        let (_, stat) = self.known(node)?;
        let mask = Access::from_bits_truncate(mask);
        if !self.fs.shown(a, &place, &stat) {
            let verdict = self.fs.look(a, &place, stat.is_folder(), false);
            let starts = mask.contains(Access::EXEC_OK) && !stat.is_folder();
            return match verdict == Verdict::No && !stat.is_folder() || starts {
                true => Err(Errno::ACCESS.into()),
                false => Ok(()),
            };
        }
        if mask.contains(Access::WRITE_OK)
            && self.fs.look(a, &place, stat.is_folder(), true) == Verdict::No
            && self.fs.has_made(a, &place, &stat.id).is_none()
        {
            return Err(Errno::ACCESS.into());
        }
        let around = self.fs.around(&place)?;
        let flags = AtFlags::SYMLINK_NOFOLLOW;
        rustix::fs::accessat(around, place.name(), mask, flags)?;
        Ok(())
    }

    // Notes on files. Only those that everybody may write.

    fn setxattr(&self, node: u64, b: &mut Reader, a: &Answers) -> Done {
        let (size, flags) = (b.u32()?, b.u32()?);
        let name = b.text()?;
        let value = b.take(size as usize)?;
        if !name.as_bytes().starts_with(b"user.") {
            return Err(Errno::OPNOTSUPP.into());
        }
        let (path, _file, _) = self.hold(node, a, true)?;
        let flags = XattrFlags::from_bits_truncate(flags);
        rustix::fs::setxattr(path, name, value, flags)?;
        Ok(())
    }

    /// The path of a file whose notes the app may read.
    fn noted(&self, node: u64, a: &Answers) -> Result<Option<(String, OwnedFd)>, Stop> {
        let (path, file, stat) = self.hold(node, a, false)?;
        let shown = self.place(node).map(|p| self.fs.shown(a, &p, &stat));
        let readable = shown.unwrap_or(true) && (stat.is_file() || stat.is_folder());
        Ok(readable.then_some((path, file)))
    }

    fn getxattr(&self, node: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (size, _) = (b.u32()?, b.u32()?);
        let name = b.text()?;
        if !name.as_bytes().starts_with(b"user.") {
            return Err(Errno::NODATA.into());
        }
        let (path, _file) = self.noted(node, a)?.ok_or(Errno::NODATA)?;
        if size == 0 {
            let mut none: [u8; 0] = [];
            let n = rustix::fs::getxattr(path, name, &mut none)?;
            out.u32s([n as u32, 0]);
            return Ok(());
        }
        let n = rustix::fs::getxattr(path, name, out.space(size as usize))?;
        out.filled(n);
        Ok(())
    }

    fn listxattr(&self, node: u64, b: &mut Reader, a: &Answers, out: &mut Answer) -> Done {
        let (size, _) = (b.u32()?, b.u32()?);
        let mut all = vec![0u8; 65536];
        let n = match self.noted(node, a)? {
            Some((path, _file)) => rustix::fs::listxattr(path, &mut all)?,
            None => 0,
        };
        let names = all[..n].split_inclusive(|b| *b == 0);
        let names: Vec<&[u8]> = names.filter(|n| n.starts_with(b"user.")).collect();
        let names = names.concat();
        match size as usize {
            0 => out.u32s([names.len() as u32, 0]),
            size if size < names.len() => return Err(Errno::RANGE.into()),
            _ => out.put(&names),
        }
        Ok(())
    }

    fn removexattr(&self, node: u64, b: &mut Reader, a: &Answers) -> Done {
        let name = b.text()?;
        if !name.as_bytes().starts_with(b"user.") {
            return Err(Errno::OPNOTSUPP.into());
        }
        let (path, _file, _) = self.hold(node, a, true)?;
        rustix::fs::removexattr(path, name)?;
        Ok(())
    }

    // Locks

    fn lock(b: &mut Reader) -> Result<(u64, u64, Lock, u32), Errno> {
        let (fh, owner) = (b.u64()?, b.u64()?);
        let (start, end) = (b.u64()?, b.u64()?);
        let (kind, _process, flags) = (b.u32()?, b.u32()?, b.u32()?);
        Ok((fh, owner, Lock { start, end, kind }, flags))
    }

    fn getlk(&self, b: &mut Reader, out: &mut Answer) -> Done {
        let (fh, owner, lock, _) = Self::lock(b)?;
        let handle = self.file(fh)?;
        let file = handle.file.as_ref().unwrap();
        let other = self.locks.get(file, handle.node, owner, lock)?;
        out.u64s([other.start, other.end]);
        // Nobody outside of the room has a process ID in there.
        out.u32s([other.kind, 0]);
        Ok(())
    }

    fn setlk(&self, b: &mut Reader, waits: bool) -> Done {
        let (fh, owner, lock, flags) = Self::lock(b)?;
        let handle = self.file(fh)?;
        let file = handle.file.as_ref().unwrap();
        if flags & wire::LK_FLOCK == 0 {
            let mut owners = handle.locks.lock().unwrap();
            if !owners.contains(&owner) {
                owners.push(owner);
            }
        }
        self.locks.set(file, handle.node, owner, lock, flags, waits)
    }
}

fn error_of(error: std::io::Error) -> Errno {
    Errno::from_io_error(&error).unwrap_or(Errno::IO)
}

/// What of the flags counts for the file on the disk. The kernel has done the rest.
fn kept(how: OFlags) -> OFlags {
    let all = OFlags::RWMODE | OFlags::APPEND | OFlags::SYNC | OFlags::DSYNC;
    how & all
}

/// A mode without what would let others start a file with the owner's rights.
fn harmless(mode: u32, is_folder: bool) -> u32 {
    mode & if is_folder { 0o3777 } else { 0o1777 }
}

/// The same path without `.` and `..`, by its words alone.
fn tidied(path: &Path) -> std::path::PathBuf {
    let mut all = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                all.pop();
            }
            std::path::Component::CurDir => {}
            part => all.push(part),
        }
    }
    all
}

#[cfg(test)]
mod tests;
