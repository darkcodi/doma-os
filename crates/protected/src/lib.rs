//! Lets only some programs open some files. Every other program is refused by the kernel itself.
//!
//! The kernel takes small programs that decide with it (BPF LSM), and checks each one before it runs, so that none of them can
//! crash it or go on for ever. [`Protection::start`] puts them there. They look at an opening, at a new link, at a new name and
//! so on. If the file or one of the folders above it is protected, only an allowed program goes on. Nobody is asked and nothing
//! waits: if the service that uses this hangs or is gone, everything goes on as it was told.
//!
//! # What is told to the kernel
//!
//! - **A thing** has a number and one or more files and folders ([`Protection::protect`]), and everything below them belongs
//!   to it: also what comes later, and whatever way somebody takes to it.
//! - **An allowed program** is a file that belongs to root ([`Protection::allow`]), and an allowed process can be anything
//!   ([`Protection::allow_process`]). For root itself, nothing is refused.
//! - **A refusal** comes back with the program and those that started it ([`Refusals`]).
//! - **Allowed operations** have a ring of their own ([`Accesses`]). Protection works without it, too.
//!
//! # How long it lasts
//!
//! As long as somebody has the descriptors of [`Protection::descriptors`]. When the last one is gone, nothing is protected.
//! A service gives them to systemd, so that they outlive it. When it comes back it starts anew beside the old protection, tells
//! everything, and only then lets go of the old one. So nothing is open in between, and nothing has to be read back.
//!
//! # Files are known by where they are in the kernel's memory
//!
//! That has no second name, on Btrfs either, where the usual numbers of a file are used twice. A file keeps its place while
//! somebody watches it, so this watches all of them. A watch doesn't keep a drive from being taken out. When a file is gone, its
//! place goes to another one, so a program in the kernel takes it out of all tables in that moment.

mod code;
mod load;
mod programs;
#[cfg(feature = "projects")]
pub mod projects;
mod refusals;
mod types;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use load::{Table, attach, load};
use programs::{AT_THE_END, Into, LAST, NAME, Tables, Told};
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, inotify, open, openat, openat2, statat,
};
use types::Types;

pub use programs::{DEEP, Doubt, EVERYTHING, Hook, Reach, Silent};
pub use refusals::{Access, Accesses, AllowedBy, Process, Refusal, Refusals};

/// Number of a thing. What it means is up to whoever uses this. From 1 on, and below [`EVERYTHING`].
pub type Thing = u32;

/// The entry of [`Tables::open`] for a thing: how many bits of the rest count, the thing, and a name.
type Name = [u8; 8 + NAME];

fn name(thing: Thing, text: &[u8], bytes: usize) -> Name {
    let mut key = [0; 8 + NAME];
    key[..4].copy_from_slice(&((4 + bytes) as u32 * 8).to_ne_bytes());
    key[4..8].copy_from_slice(&thing.to_ne_bytes());
    key[8..8 + text.len()].copy_from_slice(text);
    key
}

#[derive(Debug)]
pub struct Protection {
    tables: Tables,
    /// The programs in the kernel, which are gone with these.
    hooks: Vec<OwnedFd>,
    watch: OwnedFd,
    /// The number of each allowed program, and whether it runs only known code. No number is given twice, so what was allowed for a
    /// file that is gone means nobody.
    programs: HashMap<PathBuf, (u32, bool)>,
    last: u32,
    /// On a kernel that lacks the checks for a room, keep the ordinary protection in force.
    cannot_supervise: Option<String>,
}

impl Protection {
    /// Nothing is protected yet. Only root may do this, and the kernel needs `bpf` in `/sys/kernel/security/lsm`.
    ///
    /// The error says what the kernel didn't like. A new kernel may have other names for something, and then nothing here works.
    pub fn start() -> io::Result<Protection> {
        let types = Types::read(Path::new("/sys/kernel/btf/vmlinux"))?;
        let mut tables = Tables::new()?;
        let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        let (hooks, cannot_supervise) = match Self::install(&types, &tables) {
            Err(error) if tables.audit.is_ok() => {
                // An older kernel may reject a program that records accesses. Keep the original protection in that case.
                tables.audit = Err(error);
                Self::install(&types, &tables)?
            }
            result => result?,
        };
        Ok(Protection {
            hooks,
            tables,
            watch,
            programs: HashMap::new(),
            last: 0,
            cannot_supervise,
        })
    }

    fn install(types: &Types, tables: &Tables) -> io::Result<(Vec<OwnedFd>, Option<String>)> {
        let mut ready = Vec::new();
        let add = |name: &str, code: io::Result<Vec<u8>>| {
            let function = types.function(&format!("bpf_lsm_{name}"))?;
            load(name, &code?, function)
        };
        // Before the others: whatever is written down has to be forgotten in time.
        for hook in Silent::ALL {
            ready.push(add(hook.name(), programs::silent(hook, types, tables))?);
        }
        let mut cannot_supervise = None;
        for hook in Hook::ALL {
            let program = |says, supervise| {
                add(
                    hook.name(),
                    programs::code(hook, says, supervise, types, tables),
                )
            };
            ready.push(if hook == Hook::Control {
                program(false, true).or_else(|error| {
                    cannot_supervise = Some(error.to_string());
                    program(false, false)
                })?
            } else if hook.may_say_program() {
                program(true, false).or_else(|_| program(false, false))?
            } else {
                program(false, false)?
            });
        }
        let hooks = ready.iter().map(attach).collect::<io::Result<_>>()?;
        Ok((hooks, cannot_supervise))
    }

    /// Protects a file, or a folder with everything in it. With `sockets`, nobody else may talk to a program that listens
    /// there either.
    ///
    /// A file with a second name outside of the folder can be opened by that name, unless it is protected itself, see
    /// [`with_other_names`]. Somebody who has a file open already keeps it.
    ///
    /// Everybody can see which files are in a folder.
    pub fn protect(&mut self, file: &Path, thing: Thing, sockets: bool) -> io::Result<()> {
        self.protect_held(held(file)?.as_fd(), thing, sockets)
    }

    /// The same for something that is open already, also only as a place (`O_PATH`). So nobody can put a link there meanwhile.
    pub fn protect_held(
        &mut self,
        file: BorrowedFd,
        thing: Thing,
        sockets: bool,
    ) -> io::Result<()> {
        self.watch(
            file,
            inotify::WatchFlags::DELETE_SELF | inotify::WatchFlags::MOVE_SELF,
        )?;
        let what = [thing.into(), sockets.into()];
        self.tell(Into::Protected, Some(what), file)
    }

    pub fn unprotect(&mut self, file: &Path) -> io::Result<()> {
        // The watch stays, because nobody else knows whether it has another reason.
        self.tell(Into::Protected, None, held(file)?.as_fd())
    }

    /// A name right in one of the folders of a thing stays open to everybody, with all that is in it. `config` is that name,
    /// `config*` everything that begins with it, and `*.pub` what ends with these four letters.
    pub fn leave_open(&mut self, thing: Thing, pattern: &str) -> io::Result<()> {
        let odd = || io::Error::new(io::ErrorKind::InvalidInput, "this name can't stay open");
        if pattern.trim_matches('*').contains('*') {
            return Err(odd());
        }
        let key = match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
            (Some(end), None) if end.len() == LAST => {
                name(thing | AT_THE_END, end.as_bytes(), LAST)
            }
            (None, Some(start)) if !start.is_empty() && start.len() < NAME => {
                name(thing, start.as_bytes(), start.len())
            }
            // With the 0 at its end.
            (None, None) if !pattern.is_empty() && pattern.len() + 1 < NAME => {
                name(thing, pattern.as_bytes(), pattern.len() + 1)
            }
            _ => return Err(odd()),
        };
        self.tables.open.put(&key, &[1])
    }

    /// A folder that something of this thing is in keeps its name, or nobody would find that again. Whoever may open the thing
    /// may change it all the same. With `only_root`, nobody may.
    pub fn keep_name(
        &mut self,
        folder: BorrowedFd,
        thing: Thing,
        only_root: bool,
    ) -> io::Result<()> {
        // It has to stay in memory, too.
        self.watch(folder, inotify::WatchFlags::DELETE_SELF)?;
        let what = [thing.into(), only_root.into()];
        self.tell(Into::Above, Some(what), folder)
    }

    /// Nothing of this thing is protected any more, wherever its files are by now, and nobody has anything of it.
    pub fn forget(&mut self, thing: Thing) -> io::Result<()> {
        for table in [&self.tables.protected, &self.tables.above] {
            for key in table.keys::<u64>() {
                if table
                    .get::<_, 2>(&key)
                    .is_ok_and(|[of, _]| of == u64::from(thing))
                {
                    table.remove(&key)?;
                }
            }
        }
        for key in self.tables.allowed.keys::<[u64; 2]>() {
            if key[1] as u32 == thing {
                self.tables.allowed.remove(&key)?;
            }
        }
        for key in self.tables.open.keys::<OpenKey>() {
            let bytes = key.0;
            let of = u32::from_ne_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            if of & !AT_THE_END == thing {
                self.tables.open.remove(&bytes)?;
            }
        }
        Ok(())
    }

    /// Lets a program open everything of a thing, for ever or until the computer has run for so long, see [`running_for`].
    ///
    /// Nobody but root may control such a program from now on, as a debugger does, or whoever starts it could make it do
    /// anything. If something controls it from the start, it is an ordinary program. With `alone`, it is one as well as soon as it
    /// runs code from elsewhere than the folders of [`Protection::know_code`], such as from `LD_PRELOAD`. That stays, also if it
    /// is allowed something else without. What it keeps itself among the files that it may open is no code from elsewhere.
    pub fn allow(
        &mut self,
        program: &Path,
        thing: Thing,
        until: Option<Duration>,
        alone: bool,
    ) -> io::Result<()> {
        let number = self.guard(program, alone)?;
        self.tables.allowed.put(
            &[u64::from(number), thing.into()],
            &[time(until, Reach::Family)],
        )
    }

    /// Nobody but root may control this program, although it isn't allowed anything by its file: for those that are, by
    /// [`Protection::allow_process`]. Returns its number.
    pub fn guard(&mut self, program: &Path, alone: bool) -> io::Result<u32> {
        let file = held(program)?;
        let about = std::fs::metadata(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        if about.uid() != 0 || about.mode() & 0o022 != 0 || !about.is_file() {
            let why = "somebody other than root could change this program";
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
        }
        let known = self.programs.get(program).copied();
        let alone = alone || known.is_some_and(|(_, alone)| alone);
        let number = known.map_or(self.last + 1, |(number, _)| number);
        // Its place in memory stays its own while somebody watches it.
        self.watch(file.as_fd(), inotify::WatchFlags::DELETE_SELF)?;
        let what = [number.into(), alone.into()];
        self.tell(Into::Programs, Some(what), file.as_fd())?;
        self.last = self.last.max(number);
        self.programs.insert(program.into(), (number, alone));
        Ok(number)
    }

    /// The opposite of [`Protection::allow`]. What is open already stays open.
    pub fn take_back(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        match self.programs.get(program) {
            Some((number, _)) => {
                let key = [u64::from(*number), thing.into()];
                self.tables.allowed.remove(&key)
            }
            None => Ok(()),
        }
    }

    /// Lets a process open a thing, or [`EVERYTHING`], until the computer has run for so long. With [`Reach::Family`], this goes
    /// for all that it starts, too. That is for programs that have another file each time, such as those of a build.
    ///
    /// A process from a [`Refusal`] is the right one also if its number belongs to somebody else by now. A program whose starter
    /// has ended counts as started by nobody, and so does one that is more than 16 steps away.
    pub fn allow_process(
        &self,
        process: &Process,
        thing: Thing,
        until: Option<Duration>,
        reach: Reach,
    ) -> io::Result<()> {
        self.tables
            .allowed
            .put(&process.key(thing), &[time(until, reach)])
    }

    pub fn take_back_process(&self, process: &Process, thing: Thing) -> io::Result<()> {
        self.tables.allowed.remove(&process.key(thing))
    }

    /// A verified room supervisor may read the start of a program in its room with `process_vm_readv`.
    /// This is separate from the files of the app. No child of the supervisor inherits it, and starting
    /// another program in the same process ends it, even another copy of the supervisor.
    pub fn supervise(&mut self, process: &Process, program: &Path) -> io::Result<()> {
        if let Some(why) = &self.cannot_supervise {
            return Err(io::Error::new(io::ErrorKind::Unsupported, why.clone()));
        }
        let number = self.guard(program, true)?;
        self.tables
            .supervisors
            .put(&process.by_itself(), &[number.into()])
    }

    pub fn stop_supervising(&self, process: &Process) -> io::Result<()> {
        self.tables.supervisors.remove(&process.by_itself())
    }

    /// A process that has loaded code from elsewhere is what its file says again. For whoever has looked at that code meanwhile.
    pub fn trust_again(&self, process: &Process) -> io::Result<()> {
        self.tables.lost.remove(&process.by_itself())
    }

    /// A folder with code that programs which run `alone` may load. Being in the Nix store is no reason to trust something,
    /// because everybody can have it build what they like. So this wants the folders that belong to the program, as
    /// `nix-store --query --requisites` lists them.
    pub fn know_code(&mut self, folder: &Path) -> io::Result<()> {
        let folder = held(folder)?;
        self.watch(folder.as_fd(), inotify::WatchFlags::DELETE_SELF)?;
        self.tell(Into::Code, Some([1, 0]), folder.as_fd())
    }

    /// A watch keeps the file in memory, but no drive from being taken out.
    fn watch(&self, file: BorrowedFd, for_what: inotify::WatchFlags) -> io::Result<()> {
        let place = format!("/proc/self/fd/{}", file.as_raw_fd());
        // The same file can be a folder with code and something protected.
        let flags = for_what | inotify::WatchFlags::MASK_ADD;
        inotify::add_watch(&self.watch, place, flags)?;
        Ok(())
    }

    /// Whoever tells the kernel opens the file, and the program in there notes which one it was. Only it knows its place.
    fn tell(&self, into: Into, what: Option<[u64; 2]>, file: BorrowedFd) -> io::Result<()> {
        let place = format!("/proc/self/fd/{}", file.as_raw_fd());
        self.tables.tell(Some(Told { into, what }))?;
        // Without waiting for somebody at the other end of a pipe.
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let opened = open(place, flags, Mode::empty());
        let heard = self.tables.heard();
        self.tables.tell(None)?;
        match heard {
            // It never got to the program in the kernel.
            Err(_) if opened.is_err() => Err(opened.unwrap_err().into()),
            // It wasn't in there.
            Err(e) if what.is_none() && e.kind() == io::ErrorKind::NotFound => Ok(()),
            heard => heard,
        }
    }

    pub fn refusals(&self) -> io::Result<Refusals> {
        Refusals::new(self.tables.refused.as_fd())
    }

    /// A separate reader for allowed operations. An error here never disables protection.
    pub fn accesses(&self) -> io::Result<Accesses> {
        match &self.tables.audit {
            Ok(audit) => audit.reader(),
            Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
        }
    }

    /// Something to read means that a protected file or folder has gone or has another name now. If a new one has taken its
    /// place, it has to be protected, too. Read it with [`Protection::changed`].
    pub fn changes(&self) -> BorrowedFd<'_> {
        self.watch.as_fd()
    }

    /// What was there to read in [`Protection::changes`]. It is gone afterwards.
    pub fn changed(&self) -> Changed {
        let mut changed = Changed::default();
        let mut words = [std::mem::MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.watch, &mut words);
        while let Ok(event) = events.next() {
            changed.some = true;
            changed.drive |= event.events().contains(inotify::ReadFlags::UNMOUNT);
        }
        changed
    }

    /// How many files, folders above them, programs and folders with code the kernel knows, for tests.
    pub fn counts(&self) -> [usize; 4] {
        let tables = &self.tables;
        let tables = [
            &tables.protected,
            &tables.above,
            &tables.programs,
            &tables.code,
        ];
        tables.map(|table| table.keys::<u64>().len())
    }

    /// Everything that has to stay open, for systemd to keep. The names stay the same, and there may be several of each. Later ones
    /// never join.
    pub fn descriptors(&self) -> impl Iterator<Item = (&'static str, BorrowedFd<'_>)> {
        let hooks = self.hooks.iter().map(|hook| ("hook", hook.as_fd()));
        hooks.chain([("watch", self.watch.as_fd())])
    }
}

/// What has happened to files and folders that the kernel was told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changed {
    /// One of them is gone or has another name.
    pub some: bool,
    /// A drive with one of them was taken out. If it comes back, the same files are other ones for the kernel.
    pub drive: bool,
}

/// Only its place, without opening it. A pipe would wait for somebody, and a link leads elsewhere.
fn held(file: &Path) -> io::Result<OwnedFd> {
    Ok(open(file, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?)
}

/// As the kernel compares it: a time with [`Reach`] in its last two bits.
fn time(until: Option<Duration>, reach: Reach) -> u64 {
    let until = until.map_or(u64::MAX, |until| until.as_nanos() as u64);
    until & !3 | reach as u64
}

#[derive(Clone, Copy)]
struct OpenKey(Name);

impl Default for OpenKey {
    fn default() -> OpenKey {
        OpenKey([0; 8 + NAME])
    }
}

/// How long this computer has been running, for [`Protection::allow`].
pub fn running_for() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// Files below a folder that have a second name, which may be somewhere else. Each of them has to be protected by itself. Goes to
/// `found` with the way to it from the folder, and leaves out what `skips` says yes to, with everything in it.
///
/// No link leads out of the folder, whoever changes something in there meanwhile.
pub fn with_other_names(
    folder: BorrowedFd,
    mut skips: impl FnMut(&Path) -> bool,
    mut found: impl FnMut(&Path, BorrowedFd),
) -> io::Result<()> {
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut folders = vec![PathBuf::new()];
    let mut is_first = true;
    while let Some(folder_name) = folders.pop() {
        let place = match folder_name.as_os_str().is_empty() {
            true => Path::new("."),
            false => &folder_name,
        };
        // Below the folder, and without a link anywhere.
        let below = openat2(
            folder,
            place,
            flags,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
        );
        let below = match below {
            Ok(below) => below,
            Err(e) if is_first => return Err(e.into()),
            // What is gone meanwhile has no other name that matters.
            Err(_) => continue,
        };
        is_first = false;
        for entry in Dir::read_from(&below)?.flatten() {
            let bytes = entry.file_name().to_bytes();
            if matches!(bytes, b"." | b"..") {
                continue;
            }
            let way = folder_name.join(OsStr::from_bytes(bytes));
            if entry.file_type() == FileType::Directory {
                if !skips(&way) {
                    folders.push(way);
                }
                continue;
            }
            let Ok(about) = statat(&below, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let sort = FileType::from_raw_mode(about.st_mode);
            if sort == FileType::Directory && !skips(&way) {
                folders.push(way);
            } else if about.st_nlink > 1 && sort == FileType::RegularFile && !skips(&way) {
                let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
                if let Ok(file) = openat(&below, entry.file_name(), flags, Mode::empty()) {
                    found(&way, file.as_fd());
                }
            }
        }
    }
    Ok(())
}

impl Tables {
    fn new() -> io::Result<Tables> {
        Ok(Tables {
            told: Table::list(1, 32)?,
            protected: Table::hash(8, 16, 65_536)?,
            open: Table::beginnings(size_of::<Name>() as u64, 8, 4096)?,
            above: Table::hash(8, 16, 4096)?,
            allowed: Table::hash(16, 8, 65_536)?,
            programs: Table::hash(8, 16, 16_384)?,
            code: Table::hash(8, 16, 65_536)?,
            lost: Table::hash(16, 8, 65_536)?,
            supervisors: Table::hash(16, 8, 4096)?,
            refused: Table::ring(refusals::ROOM)?,
            audit: refusals::Audit::new(),
        })
    }
}
