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
//! - **An allowed program** is a file that belongs to root ([`Protection::allow`]). For root itself, nothing is refused.
//! - **A refusal** comes back with the program and those that started it ([`Refusals`]).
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
//! somebody holds it, so this holds all of them: programs with a descriptor, and protected files with a watch, which doesn't
//! keep a drive from being taken out.

mod code;
mod load;
mod programs;
mod refusals;
mod types;

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use load::{Table, attach, load};
use programs::{Tables, Told};
use rustix::fs::inotify;
use types::Types;

pub use programs::{DEEP, Hook};
pub use refusals::{Process, Refusal, Refusals};

/// Number of a thing. What it means is up to whoever uses this.
pub type Thing = u32;

#[derive(Debug)]
pub struct Protection {
    tables: Tables,
    /// The programs in the kernel, which are gone with these.
    hooks: Vec<OwnedFd>,
    watch: OwnedFd,
    /// Each allowed program, and whether it runs only known code.
    allowed: HashMap<PathBuf, (OwnedFd, bool)>,
}

impl Protection {
    /// Nothing is protected yet. Only root may do this, and the kernel needs `bpf` in `/sys/kernel/security/lsm`.
    ///
    /// The error says what the kernel didn't like. A new kernel may have other names for something, and then nothing here works.
    pub fn start() -> io::Result<Protection> {
        let types = Types::read(Path::new("/sys/kernel/btf/vmlinux"))?;
        let tables = Tables::new()?;
        let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        let mut ready = Vec::new();
        for hook in Hook::ALL {
            let code = programs::code(hook, &types, &tables)?;
            let function = types.function(&format!("bpf_lsm_{}", hook.name()))?;
            ready.push(load(hook.name(), &code, function)?);
        }
        Ok(Protection {
            hooks: ready.iter().map(attach).collect::<io::Result<_>>()?,
            tables,
            watch,
            allowed: HashMap::new(),
        })
    }

    /// Protects a file, or a folder with everything in it. With `sockets`, nobody else may talk to a program that listens
    /// there either.
    ///
    /// A file with a second name outside of the folder can be opened by that name, unless it is protected itself, see
    /// [`with_other_names`]. Somebody who has a file open already keeps it.
    pub fn protect(&mut self, file: &Path, thing: Thing, sockets: bool) -> io::Result<()> {
        let flags = inotify::WatchFlags::DELETE_SELF | inotify::WatchFlags::MOVE_SELF;
        inotify::add_watch(&self.watch, file, flags)?;
        let told = Told::Protect { thing, sockets };
        self.tell(told, file).map(drop)
    }

    pub fn unprotect(&mut self, file: &Path) -> io::Result<()> {
        // The watch stays, because nobody else knows whether it has another reason.
        self.tell(Told::Unprotect, file).map(drop)
    }

    /// Lets a program open everything of a thing, for ever or until the computer has run for so long, see [`running_for`].
    ///
    /// Nobody but root may control such a program from now on, as a debugger does, or whoever starts it could make it do
    /// anything. With `alone`, it also runs only code from the folders of [`Protection::know_code`], and so nothing from
    /// `LD_PRELOAD`. That stays, also if it is allowed something else without. Browsers load some of their parts from the
    /// owner's files, though in rooms of their own, which this leaves alone.
    pub fn allow(
        &mut self,
        program: &Path,
        thing: Thing,
        until: Option<Duration>,
        alone: bool,
    ) -> io::Result<()> {
        let about = std::fs::metadata(program)?;
        if about.uid() != 0 || about.mode() & 0o022 != 0 || !about.is_file() {
            let why = "somebody other than root could change this program";
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
        }
        let alone = alone || self.allowed.get(program).is_some_and(|(_, alone)| *alone);
        let until = until.map_or(u64::MAX, |until| until.as_nanos() as u64);
        let file = self.tell(
            Told::Allow {
                thing,
                until,
                alone,
            },
            program,
        )?;
        self.allowed.insert(program.into(), (file, alone));
        Ok(())
    }

    /// The opposite of [`Protection::allow`]. What is open already stays open.
    pub fn take_back(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        self.tell(Told::TakeBack { thing }, program).map(drop)
    }

    /// Lets a process and everything that it starts open a thing until the computer has run for so long. This is for programs
    /// that have another file each time, such as those of a build. A process from a [`Refusal`] is the right one also if its
    /// number belongs to somebody else by now.
    ///
    /// A program whose starter has ended counts as started by nobody, and so does one that is more than 16 steps away.
    pub fn allow_family(&self, process: &Process, thing: Thing, until: Duration) -> io::Result<()> {
        let until = until.as_nanos() as u64;
        self.tables.allowed.put(&process.key(thing), &[until])
    }

    pub fn take_back_family(&self, process: &Process, thing: Thing) -> io::Result<()> {
        self.tables.allowed.remove(&process.key(thing))
    }

    /// A folder with code that programs which run `alone` may load. Being in the Nix store is no reason to trust something,
    /// because everybody can have it build what they like. So this wants the folders that belong to the program, as
    /// `nix-store --query --requisites` lists them.
    pub fn know_code(&mut self, folder: &Path) -> io::Result<()> {
        inotify::add_watch(&self.watch, folder, inotify::WatchFlags::DELETE_SELF)?;
        self.tell(Told::Code, folder).map(drop)
    }

    /// Whoever tells the kernel opens the file, and the program in there notes which one it was. Only it knows its place.
    fn tell(&self, told: Told, file: &Path) -> io::Result<OwnedFd> {
        self.tables.tell(Some(told))?;
        let opened = File::open(file);
        let heard = self.tables.heard();
        self.tables.tell(None)?;
        let opened = opened?;
        heard?;
        Ok(opened.into())
    }

    pub fn refusals(&self) -> io::Result<Refusals> {
        Refusals::new(self.tables.refused.as_fd())
    }

    /// Something to read means that a protected file or folder has gone or has another name now. If a new one has taken its
    /// place, it has to be protected, too.
    pub fn changes(&self) -> BorrowedFd<'_> {
        self.watch.as_fd()
    }

    /// Everything that has to stay open, for systemd to keep. The names stay the same, and there may be several of each.
    pub fn descriptors(&self) -> impl Iterator<Item = (&'static str, BorrowedFd<'_>)> {
        let hooks = self.hooks.iter().map(|hook| ("hook", hook.as_fd()));
        let programs = self
            .allowed
            .values()
            .map(|(file, _)| ("program", file.as_fd()));
        hooks.chain(programs).chain([("watch", self.watch.as_fd())])
    }
}

/// How long this computer has been running, for [`Protection::allow`].
pub fn running_for() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// Files below a folder that have a second name, which may be somewhere else. Each of them has to be protected by itself.
pub fn with_other_names(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            // What is gone meanwhile has no other name that matters.
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if about.is_dir() {
                open.push(entry.path());
            } else if about.nlink() > 1 {
                found.push(entry.path());
            }
        }
    }
    Ok(found)
}

impl Tables {
    fn new() -> io::Result<Tables> {
        Ok(Tables {
            told: Table::list(1, 40)?,
            protected: Table::hash(8, 16, 65_536)?,
            allowed: Table::hash(16, 8, 4096)?,
            programs: Table::hash(8, 8, 4096)?,
            code: Table::hash(8, 8, 65_536)?,
            refused: Table::ring(refusals::ROOM)?,
        })
    }
}
