//! Experimental real-file permissions for one verified cgroup. Independent of the
//! guard's existing protected files. See docs/PROOF_FILES.md before using this.

mod kernel;
mod listener;
#[cfg(test)]
mod tests;

pub use listener::Listener;

use crate::load::{self, Table};
use crate::types::Types;
use doma_permissions::{Everywhere, Gate, Request, Verdict, written};
use rustix::fs::{Mode, OFlags, ResolveFlags, fstat, fstatfs, openat2};
use std::collections::HashMap;
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

const READ: i32 = 1;
const CHANGE: i32 = 2;
const ASK: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Change,
}

struct Maps {
    groups: Table,
    inspect: Table,
    rules: Table,
    pending: Table,
    answers: Table,
    once: Table,
}

impl Maps {
    fn new() -> io::Result<Self> {
        Ok(Self {
            groups: Table::hash(8, 8, 1)?,
            inspect: Table::hash(8, 8, 64)?,
            rules: Table::hash(8, 8, 4096)?,
            pending: Table::hash(8, 24, 4096)?,
            answers: Table::hash(8, 8, 4096)?,
            once: Table::hash(8, 8, 16384)?,
        })
    }

    fn inode(&self, fd: BorrowedFd<'_>) -> io::Result<u64> {
        let id = |n: rustix::process::Pid| n.as_raw_nonzero().get() as u64;
        let thread = id(rustix::process::getpid()) << 32 | id(rustix::thread::gettid());
        self.inspect.put(&thread, &[0])?;
        let stat = fstat(fd);
        let heard = self.inspect.get(&thread);
        self.inspect.remove(&thread)?;
        stat?;
        match heard? {
            [0] => Err(io::Error::other("inode_getattr did not run")),
            [inode] => Ok(inode),
        }
    }
}

pub struct Projects {
    group: u64,
    pins: PathBuf,
    maps: Maps,
    held: HashMap<u64, OwnedFd>,
}

fn denied() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

/// Never turn an alias into a grant. A move after this lookup cannot give the
/// replacement the grant, since the kernel is told about the descriptor.
fn hold(path: &Path) -> io::Result<OwnedFd> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(denied());
    }
    Ok(openat2(
        rustix::fs::CWD,
        path,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?)
}

fn name(fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

fn request(path: &Path, home: &Path, folder: bool, access: Access) -> io::Result<Request> {
    let path = written(path, home).ok_or_else(denied)?;
    // This proof never exports a whole home or an ancestor of Doma's own
    // settings. A project with nested exceptions still needs its room.
    if Everywhere::default().closes(&path)
        || matches!(
            path.as_str(),
            "/" | "~"
                | "~/.config"
                | "~/.local"
                | "~/.local/state"
                | "~/.local/share"
                | "~/.local/state/doma"
                | "~/.local/share/doma"
        )
    {
        return Err(denied());
    }
    Ok(Request::File {
        path,
        is_folder: folder,
        change: access == Access::Change,
    })
}

fn picker_rule(gate: &dyn Gate, request: &Request) -> io::Result<u64> {
    let Request::File {
        path,
        is_folder,
        change,
    } = request
    else {
        return Err(denied());
    };
    if gate.look(request) != Verdict::Yes || (*is_folder && gate.closed_inside(path) != Some(false))
    {
        return Err(denied());
    }
    Ok(if *change { READ | CHANGE } else { READ } as u64)
}

impl Projects {
    /// Only the trusted launcher calls this, before admitting the first process.
    /// The ID is the kernel's cgroup v2 ID. No fallback on an unsupported kernel.
    pub fn start(cgroup: u64) -> io::Result<Self> {
        if cgroup == 0 {
            return Err(denied());
        }
        let types = Types::read(Path::new("/sys/kernel/btf/vmlinux"))?;
        let maps = Maps::new()?;
        let mut links = Vec::new();
        for (name, code) in kernel::programs(&types, &maps) {
            let function = types.function(&format!("bpf_lsm_{name}"))?;
            let program = load::load(name, &code?, function)?;
            links.push((name, load::attach(&program)?));
        }
        // A successful BPF load alone does not mean the LSM is enabled.
        maps.inode(File::open("/")?.as_fd())?;
        let pins = PathBuf::from(format!("/sys/fs/bpf/doma-projects-{cgroup}"));
        DirBuilder::new().mode(0o700).create(&pins)?;
        let install = || -> io::Result<()> {
            for (name, link) in &links {
                load::pin(link, &pins.join(name))?;
            }
            maps.groups.put(&cgroup, &[1])
        };
        if let Err(error) = install() {
            // No group was admitted. Undo only this attempt's pins.
            for (name, _) in &links {
                let _ = fs::remove_file(pins.join(name));
            }
            let _ = fs::remove_dir(pins);
            return Err(error);
        }
        Ok(Self {
            group: cgroup,
            pins,
            maps,
            held: HashMap::new(),
        })
    }

    /// After the permission service has accepted Chosen, the picker must wait for
    /// this result. Never return a path on an error or a stale service snapshot.
    pub fn pick(
        &mut self,
        gate: &dyn Gate,
        home: &Path,
        selected: &Path,
        access: Access,
    ) -> io::Result<PathBuf> {
        let file = hold(selected)?;
        let about = fstat(&file)?;
        let folder = match about.st_mode & libc::S_IFMT {
            libc::S_IFDIR => true,
            libc::S_IFREG if about.st_nlink == 1 => false,
            _ => return Err(denied()),
        };
        if name(file.as_fd())? != selected || home.starts_with(selected) {
            return Err(denied());
        }
        let rule = picker_rule(gate, &request(selected, home, folder, access)?)?;
        let inode = self.maps.inode(file.as_fd())?;
        self.maps.rules.put(&inode, &[rule])?;
        self.held.insert(inode, file);
        Ok(selected.to_owned())
    }

    /// Remove a project while keeping enforcement active.
    pub fn revoke(&mut self, selected: &Path) -> io::Result<()> {
        let inode = self.maps.inode(hold(selected)?.as_fd())?;
        self.maps.rules.remove(&inode)?;
        self.held.remove(&inode);
        Ok(())
    }

    /// Only after the launcher has closed admission. Dropping the object or a
    /// crash leaves the pinned policy in force, including the post-open check.
    pub fn finish(self, empty_group: &Path) -> io::Result<()> {
        let group = hold(empty_group)?;
        let stat = fstat(&group)?;
        if stat.st_uid != 0
            || stat.st_ino != self.group
            || fstatfs(&group)?.f_type as u64 != libc::CGROUP2_SUPER_MAGIC as u64
        {
            return Err(denied());
        }
        let events = format!("/proc/self/fd/{}/cgroup.events", group.as_raw_fd());
        if !fs::read_to_string(events)?
            .lines()
            .any(|s| s == "populated 0")
        {
            return Err(denied());
        }
        for entry in fs::read_dir(&self.pins)? {
            fs::remove_file(entry?.path())?;
        }
        fs::remove_dir(self.pins)
    }
}
