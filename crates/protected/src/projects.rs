//! Experimental real-file permissions for one verified cgroup. Independent of the
//! guard's existing protected files. See docs/PROOF_FILES.md before using this.

mod kernel;
mod listener;
#[cfg(feature = "nested-proof")]
mod mapping;
mod media;
#[cfg(feature = "nested-proof")]
pub use mapping::{MapProbe, ZYGOTE_FLAGS, Zygote};
#[cfg(test)]
mod tests;

pub use listener::{Listener, ReadFolder};

use crate::load::{self, Table};
use crate::types::Types;
use doma_permissions::{Everywhere, FileRule, Gate, May, Request, Verdict, written};
use rustix::fs::{Mode, OFlags, ResolveFlags, fstat, fstatfs, openat2};
use std::collections::HashMap;
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const READ: i32 = 1;
const CHANGE: i32 = 2;
const ASK: i32 = 4;
const EXECUTE: i32 = 8;
const STORE: i32 = 16;
const EXECUTE_ONCE: i32 = 32;
#[cfg(feature = "push-proof")]
const NULL: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Change,
}

struct Maps {
    groups: Table,
    inspect: Table,
    compositor: Table,
    pixels: Table,
    keymap_dir: Table,
    media: Table,
    daemon: Table,
    channels: Table,
    #[cfg(feature = "nested-proof")]
    pairs: Table,
    #[cfg(feature = "push-proof")]
    sockfs: Table,
    rules: Table,
    pending: Table,
    answers: Table,
    once: Table,
}

impl Maps {
    fn new() -> io::Result<Self> {
        Ok(Self {
            groups: Table::hash(8, 8, 1)?,
            inspect: Table::hash(8, 16, 64)?,
            compositor: Table::hash(8, 8, 1)?,
            // Kernel shmem and this display launch's private tmpfs.
            pixels: Table::hash(8, 16, 1)?,
            // The compositor's pinned runtime directory inode and its tmpfs.
            keymap_dir: Table::hash(8, 8, 1)?,
            // Native cookie, shmem mount, event operations and both child fd numbers.
            media: Table::hash(8, 40, 1)?,
            daemon: Table::hash(8, 8, 1)?,
            // Build listener, Wayland client, signed package, SSH agent, capture relay.
            channels: Table::hash(8, 40, 1)?,
            #[cfg(feature = "nested-proof")]
            pairs: Table::hash(8, 8, 1024)?,
            #[cfg(feature = "push-proof")]
            sockfs: Table::hash(8, 8, 1)?,
            rules: Table::hash(8, 8, 4096)?,
            pending: Table::hash(8, 24, 4096)?,
            answers: Table::hash(8, 8, 4096)?,
            once: Table::hash(8, 8, 16384)?,
        })
    }

    // Arm only the broker thread, for exactly one call. The second word is
    // the filesystem containing the inode, or the one required of a keymap.
    fn inspect(
        &self,
        arm: [u64; 2],
        call: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<[u64; 2]> {
        let id = |n: rustix::process::Pid| n.as_raw_nonzero().get() as u64;
        let thread = id(rustix::process::getpid()) << 32 | id(rustix::thread::gettid());
        self.inspect.put(&thread, &arm)?;
        let result = call();
        let heard = self.inspect.get(&thread);
        self.inspect.remove(&thread)?;
        result?;
        match heard? {
            [0..=3, _] | [_, 0] => Err(io::Error::other("the inspection hook did not run")),
            pair => Ok(pair),
        }
    }

    fn object(&self, fd: BorrowedFd<'_>) -> io::Result<[u64; 2]> {
        self.inspect([0, 0], || Ok(fstat(fd).map(drop)?))
    }

    fn inode(&self, fd: BorrowedFd<'_>) -> io::Result<u64> {
        Ok(self.object(fd)?[0])
    }
}

pub struct Projects {
    #[cfg(feature = "nested-proof")]
    probe: Option<Table>,
    group: u64,
    pins: PathBuf,
    maps: Arc<Maps>,
    held: HashMap<u64, OwnedFd>,
    keymap_dir: Option<OwnedFd>,
    listeners: [Option<OwnedFd>; 3],
}

fn denied() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

#[cfg(any(feature = "push-proof", feature = "nested-proof"))]
fn null_device() -> io::Result<OwnedFd> {
    let null = hold(Path::new("/dev/null"))?;
    let info = fstat(&null)?;
    if info.st_mode & libc::S_IFMT != libc::S_IFCHR
        || info.st_rdev != libc::makedev(1, 3)
        || info.st_uid != 0
    {
        return Err(denied());
    }
    Ok(null)
}

// SO_COOKIE forces allocation of the nonzero skc_cookie that the hooks
// compare. The name only tells a client where to try connecting.
fn stream(fd: BorrowedFd<'_>, listening: bool) -> io::Result<u64> {
    use rustix::net::{SocketAddrUnix, SocketType, getsockname, sockopt};
    SocketAddrUnix::try_from(getsockname(fd)?)?;
    let cookie = sockopt::socket_cookie(fd)?;
    if cookie == 0
        || sockopt::socket_type(fd)? != SocketType::STREAM
        || sockopt::socket_acceptconn(fd)? != listening
    {
        return Err(denied());
    }
    Ok(cookie)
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
    project_rule(gate, request, gate.look(request))
}

fn project_rule(gate: &dyn Gate, request: &Request, verdict: Verdict) -> io::Result<u64> {
    let Request::File {
        path,
        is_folder,
        change,
    } = request
    else {
        return Err(denied());
    };
    if verdict != Verdict::Yes || (*is_folder && gate.closed_inside(path) != Some(false)) {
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
            // Zero means no display or incoming descriptors.
            maps.groups.put(&cgroup, &[0])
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
            #[cfg(feature = "nested-proof")]
            probe: None,
            group: cgroup,
            pins,
            maps: Arc::new(maps),
            held: HashMap::new(),
            keymap_dir: None,
            listeners: [None, None, None],
        })
    }

    /// Only before launch with a verified Display, whose supervised Wayland
    /// stream is the sole route for clipboard pipes and keymaps. Supply the
    /// compositor's pidfd, even when a session manager owns the listener.
    pub fn display(&mut self, group: u64, compositor: BorrowedFd<'_>) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        use rustix::fs::{MemfdFlags, memfd_create};
        if group != self.group || self.maps.groups.get(&group)? != [0] {
            return Err(denied());
        }
        let peer = || {
            let mut exit = [PollFd::from_borrowed_fd(compositor, PollFlags::IN)];
            if poll(&mut exit, Some(&Timespec::default()))? != 0 {
                return Err(denied());
            }
            let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", compositor.as_raw_fd()))?;
            info.lines()
                .find_map(|s| s.strip_prefix("Pid:"))
                .and_then(|s| s.trim().parse().ok())
                .filter(|&pid| pid > 0)
                .ok_or_else(denied)
        };
        // Both are private kernel mounts. A tmpfs file or named FIFO on
        // another mount cannot substitute for either, even after unlink.
        let memory = memfd_create("reference", MemfdFlags::CLOEXEC)?;
        let (pipe, _) = rustix::pipe::pipe()?;
        let shmem = self.maps.object(memory.as_fd())?[1];
        let pipefs = self.maps.object(pipe.as_fd())?[1];
        let pid = peer()?;
        self.maps.inspect([1, shmem], || {
            // SAFETY: No pointers. The result can be zero in the init process
            // group, and only the hook matters here.
            if unsafe { libc::getpgid(pid) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })?;
        if peer()? != pid {
            return Err(denied());
        }
        self.maps.groups.put(&group, &[pipefs])
    }

    /// Once, before admission. The trusted launcher holds the private build
    /// listener and (only with a display) its own empty Wayland client.
    /// Neither the listening process nor its incoming callers are authorized
    /// by this grant. The service still checks each caller and request.
    pub fn build_channel(
        &mut self,
        group: u64,
        listener: BorrowedFd<'_>,
        wayland: Option<BorrowedFd<'_>>,
    ) -> io::Result<()> {
        self.channels(group, Some(listener), None, None, wayland, None)
    }

    /// Only for the disposable nested checks. The pinned link owns its
    /// private grant map. There is no descriptor left to refill it and a
    /// second attachment cannot replace an existing pin.
    #[cfg(feature = "nested-proof")]
    pub fn nested_guest(
        &mut self,
        group: u64,
        wayland: BorrowedFd<'_>,
        package: Option<&File>,
    ) -> io::Result<()> {
        if group != self.group
            || self.maps.groups.get::<_, 1>(&group)? == [0]
            || !matches!(self.maps.channels.get::<_, 5>(&group), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        let cookie = stream(wayland, false)?;
        if let Some(folder) = package {
            self.package(folder)?;
        }
        let types = Types::read(Path::new("/sys/kernel/btf/vmlinux"))?;
        let function = types.function("bpf_lsm_userns_create")?;
        let permit = Table::hash(8, 8, 1)?;
        permit.put(&group, &[1])?;
        // The second grant remains empty until the broker sees both maps
        // and the capability drop. Never refill the original clone token.
        let next = Some(Table::hash(8, 8, 1)?);
        let code = kernel::user_namespace(&self.maps.groups, &permit, next.as_ref(), &types)?;
        let program = load::load("userns_create", &code, function)?;
        let link = load::attach(&program)?;
        load::pin(&link, &self.pins.join("userns_create"))?;
        self.probe = next;
        // Only the sealed image in this guest gets messages on its own
        // packet pairs. The separate namespace worker keeps its old filter.
        let pairs = if package.is_some() {
            let program = load::load(
                "capget",
                &kernel::own_capabilities(&self.maps.groups)?,
                types.function("bpf_lsm_capget")?,
            )?;
            let link = load::attach(&program)?;
            load::pin(&link, &self.pins.join("capget"))?;
            kernel::PRIVATE_MESSAGES as u64
        } else {
            1
        };
        self.maps.channels.put(&group, &[0, cookie, pairs, 0, 0])
    }

    /// Each listener comes from its trusted creator. Never look one up by
    /// name. Even a signed package without listeners needs the checks on
    /// control messages, since it can make connected packet pairs.
    pub fn channels(
        &mut self,
        group: u64,
        build: Option<BorrowedFd<'_>>,
        ssh: Option<BorrowedFd<'_>>,
        capture: Option<BorrowedFd<'_>>,
        wayland: Option<BorrowedFd<'_>>,
        package: Option<&File>,
    ) -> io::Result<()> {
        let [pipefs] = self.maps.groups.get(&group)?;
        if group != self.group
            || wayland.is_some() != (pipefs != 0)
            || build.is_none()
                && ssh.is_none()
                && capture.is_none()
                && package.is_none()
                && wayland.is_none()
            || !matches!(self.maps.channels.get::<_, 5>(&group), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        let [build_pin, ssh_pin, capture_pin] =
            [build, ssh, capture].map(|fd| fd.map(|fd| fd.try_clone_to_owned()).transpose());
        let pins = [build_pin?, ssh_pin?, capture_pin?];
        let listener = |fd: Option<BorrowedFd<'_>>| fd.map(|fd| stream(fd, true)).transpose();
        let build = listener(build)?.unwrap_or(0);
        let ssh = listener(ssh)?.unwrap_or(0);
        let capture = listener(capture)?.unwrap_or(0);
        if ssh != 0 && ssh == build || capture != 0 && (capture == ssh || capture == build) {
            return Err(denied());
        }
        let display = wayland
            .map(|fd| stream(fd, false))
            .transpose()?
            .unwrap_or(0);
        if let Some(folder) = package {
            self.package(folder)?;
        }
        self.maps.channels.put(
            &group,
            &[build, display, u64::from(package.is_some()), ssh, capture],
        )?;
        self.listeners = pins;
        Ok(())
    }

    /// The loader and shared libraries live here. A directory rule never
    /// authorizes exec. Only this read-only mount can contain store aliases.
    pub fn runtime(&mut self) -> io::Result<()> {
        if !self.held.is_empty() {
            return Err(denied());
        }
        let store = hold(Path::new("/nix/store"))?;
        let info = fstat(&store)?;
        if info.st_uid != 0
            || info.st_mode & libc::S_IFMT != libc::S_IFDIR
            || !rustix::fs::fstatvfs(&store)?
                .f_flag
                .contains(rustix::fs::StatVfsMountFlags::RDONLY)
        {
            return Err(denied());
        }
        self.grant(store, (READ | STORE) as u64)
    }

    /// The trusted launcher keeps this freshly verified, root-owned tree
    /// private until every entry is read-only. No child gains execution.
    fn package(&mut self, folder: &File) -> io::Result<()> {
        let info = fstat(folder)?;
        if info.st_uid != 0
            || info.st_mode & libc::S_IFMT != libc::S_IFDIR
            || info.st_mode & 0o6222 != 0
        {
            return Err(denied());
        }
        self.grant(folder.as_fd().try_clone_to_owned()?, READ as u64)
    }

    /// OpenSSH asks libc who it runs as. Only the disposable guest's three
    /// invented accounts can be read, never the installed system's list.
    #[cfg(feature = "push-proof")]
    pub fn guest_ssh_files(&mut self) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        const ACCOUNTS: &[u8] = include_bytes!("projects/guest-passwd");
        let file = File::from(openat2(
            rustix::fs::CWD,
            "/etc/passwd",
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )?);
        let info = fstat(&file)?;
        let mut contents = [0; ACCOUNTS.len()];
        if self.listeners[1].is_none()
            || info.st_uid != 0
            || info.st_mode & libc::S_IFMT != libc::S_IFREG
            || info.st_mode & 0o022 != 0
            || info.st_nlink != 1
            || info.st_size != ACCOUNTS.len() as i64
        {
            return Err(denied());
        }
        file.read_exact_at(&mut contents, 0)?;
        if contents != ACCOUNTS {
            return Err(denied());
        }
        self.grant(file.into(), READ as u64)?;
        // Git needs a sink for its helper processes. Pin the kernel's null
        // device, never a device selected by an app or a parent directory.
        self.grant(null_device()?, NULL as u64)?;
        let listener = self.listeners[1].as_ref().ok_or_else(denied)?;
        let sockfs = self.maps.object(listener.as_fd())?[1];
        self.maps.sockfs.put(&self.group, &[sockfs])
    }

    /// Only the trusted launcher, after verifying the app or asking about
    /// this exact installed tool. Keep the inode alive for the whole run.
    pub fn executable(&mut self, image: &File, once: bool) -> io::Result<()> {
        let info = fstat(image)?;
        if info.st_uid != 0
            || info.st_mode & libc::S_IFMT != libc::S_IFREG
            || info.st_mode & 0o6022 != 0
            || info.st_mode & 0o111 == 0
        {
            return Err(denied());
        }
        let execute = if once { EXECUTE_ONCE } else { EXECUTE };
        self.grant(
            image.as_fd().try_clone_to_owned()?,
            (READ | STORE | execute) as u64,
        )
    }

    /// The launcher has inspected this app's four private XDG trees under
    /// the owner's credentials. No picker answer can name a room. These
    /// grants cannot authorize execution or follow a renamed replacement.
    pub fn profile(
        &mut self,
        group: u64,
        owner: u32,
        roots: &[OwnedFd; 4],
        machine: BorrowedFd<'_>,
    ) -> io::Result<()> {
        if group != self.group || owner == 0 {
            return Err(denied());
        }
        let id = fstat(machine)?;
        if id.st_uid != owner
            || id.st_mode & libc::S_IFMT != libc::S_IFREG
            || id.st_nlink != 1
            || id.st_mode & 0o6022 != 0
            || !matches!(id.st_size, 32 | 33)
        {
            return Err(denied());
        }
        for root in roots {
            let info = fstat(root)?;
            if info.st_uid != owner
                || info.st_mode & libc::S_IFMT != libc::S_IFDIR
                || info.st_mode & 0o6022 != 0
            {
                return Err(denied());
            }
        }
        self.grant(machine.try_clone_to_owned()?, READ as u64)?;
        for root in roots {
            self.grant(root.try_clone()?, (READ | CHANGE) as u64)?;
        }
        Ok(())
    }

    fn grant(&mut self, file: OwnedFd, rule: u64) -> io::Result<()> {
        let inode = self.maps.inode(file.as_fd())?;
        self.maps.rules.put(&inode, &[rule])?;
        self.held.insert(inode, file);
        Ok(())
    }

    /// Before admission only. The launcher has walked from the owner's
    /// pinned Home without links or mount crossings. Never reopen by name
    /// or replace another rule, including the listener's ASK mark.
    pub fn restore(
        &mut self,
        gate: &dyn Gate,
        home: &Path,
        line: &FileRule,
        file: OwnedFd,
    ) -> io::Result<()> {
        let access = match line.may {
            May::Read => Access::Read,
            May::ReadAndChange => Access::Change,
            _ => return Err(denied()),
        };
        let selected = name(file.as_fd())?;
        let query = request(&selected, home, line.is_folder, access)?;
        if line.until_closed
            || !gate.has_line(&line.path)
            || !matches!(&query, Request::File { path, .. } if path == &line.path)
        {
            return Err(denied());
        }
        // Installing a saved grant is not a new use by the app.
        let rule = project_rule(gate, &query, gate.peek(&query))?;
        let inode = self.maps.inode(file.as_fd())?;
        if !matches!(self.maps.rules.get::<_, 1>(&inode), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        self.maps.rules.put(&inode, &[rule])?;
        self.held.insert(inode, file);
        Ok(())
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
        self.grant(file, rule)?;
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
