//! The disposable guest's namespace probe writes its own maps without a
//! privileged helper. Both the signed and synthetic probes must drop all
//! capabilities before the kernel can admit the last step.
use super::*;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::unix::fs::MetadataExt;

pub(super) const MAP: i32 = 128;
pub(super) const PROC: i32 = 256;
pub(super) const INPUT: i32 = 512;
const FILES: [&str; 3] = ["setgroups", "uid_map", "gid_map"];
pub const ZYGOTE_FLAGS: i32 =
    libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNET | libc::SIGCHLD;

fn task_key(pid: u32) -> u64 {
    (u64::from(pid) << 32) | u64::from(pid)
}

/// Only a completed signed probe can produce this one-use token.
pub struct Zygote<'a> {
    parent: BorrowedFd<'a>,
    pid: u32,
    group: u64,
    permit: Table,
    armed: bool,
}

impl Zygote<'_> {
    /// Only at a live notification from the original thread.
    pub fn arm(&mut self, caller: u32) -> io::Result<()> {
        if self.armed || self.pid != caller || pid(self.parent)? != caller {
            return Err(denied());
        }
        self.permit
            .put(&task_key(caller), &[libc::SYS_clone as u64])?;
        self.armed = true;
        Ok(())
    }
}

impl Drop for Zygote<'_> {
    fn drop(&mut self) {
        let _ = self.permit.remove(&task_key(self.pid));
    }
}

pub struct MapProbe<'a> {
    member: BorrowedFd<'a>,
    pid: u32,
    owner: u32,
    namespace: File,
    rules: Table,
    held: Vec<(u64, OwnedFd)>,
    proc_root: Option<(u64, OwnedFd)>,
    group: u64,
    permit: Option<Table>,
    signed_probe: bool,
}

fn pid(member: BorrowedFd<'_>) -> io::Result<u32> {
    let mut exit = [PollFd::from_borrowed_fd(member, PollFlags::IN)];
    if poll(&mut exit, Some(&Timespec::default()))? != 0 {
        return Err(denied());
    }
    fs::read_to_string(format!("/proc/self/fdinfo/{}", member.as_raw_fd()))?
        .lines()
        .find_map(|line| line.strip_prefix("Pid:"))
        .and_then(|n| n.trim().parse().ok())
        .filter(|&n| n > 1)
        .ok_or_else(denied)
}

impl Projects {
    /// The trusted launcher checks the child's live registration.
    /// No process ID or path comes from the application.
    pub fn guest_maps<'a>(
        &mut self,
        member: BorrowedFd<'a>,
        owner: u32,
    ) -> io::Result<MapProbe<'a>> {
        let permit = self.probe.take().ok_or_else(denied)?;
        self.pin_maps(member, owner, Some(permit))
    }

    /// Require the kernel to have consumed this exact parent's grant and
    /// the new process to be PID 1 in its own nested namespaces.
    pub fn zygote_maps<'a>(
        &mut self,
        child: BorrowedFd<'a>,
        owner: u32,
        token: Zygote<'_>,
    ) -> io::Result<MapProbe<'a>> {
        let task = pid(child)?;
        if !token.armed
            || token.group != self.group
            || pid(token.parent)? != token.pid
            || !matches!(token.permit.get::<_, 1>(&task_key(token.pid)), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        let parent = PathBuf::from(format!("/proc/{}", token.pid));
        let dir = PathBuf::from(format!("/proc/{task}"));
        for name in ["user", "pid", "net", "mnt", "cgroup"] {
            let path = format!("ns/{name}");
            let changed =
                fs::metadata(dir.join(&path))?.ino() != fs::metadata(parent.join(&path))?.ino();
            if changed != matches!(name, "user" | "pid" | "net") {
                return Err(denied());
            }
        }
        let status = fs::read_to_string(dir.join("status"))?;
        if !isolated_child(&status, task, token.pid, owner) || pid(token.parent)? != token.pid {
            return Err(denied());
        }
        let mut maps = self.pin_maps(child, owner, None)?;
        // No device path from the child. Only this task can open the
        // pinned null device and only for reading during child setup.
        let null = null_device()?;
        let inode = self.maps.inode(null.as_fd())?;
        maps.held.push((inode, null));
        maps.rules
            .put(&inode, &[(u64::from(task) << 32) | INPUT as u64])?;
        maps.check_task()?;
        Ok(maps)
    }

    fn pin_maps<'a>(
        &mut self,
        member: BorrowedFd<'a>,
        owner: u32,
        permit: Option<Table>,
    ) -> io::Result<MapProbe<'a>> {
        let task = pid(member)?;
        let dir = PathBuf::from(format!("/proc/{task}"));
        let namespace = File::open(dir.join("ns/user"))?;
        if owner == 0
            || namespace.metadata()?.ino() == fs::metadata("/proc/self/ns/user")?.ino()
            || !fs::read(dir.join("uid_map"))?.is_empty()
            || !fs::read(dir.join("gid_map"))?.is_empty()
        {
            return Err(denied());
        }
        let mut probe = MapProbe {
            member,
            pid: task,
            owner,
            namespace,
            group: self.group,
            signed_probe: permit.is_some()
                && self.maps.channels.get::<_, 5>(&self.group)?[2]
                    == kernel::PRIVATE_MESSAGES as u64,
            permit,
            rules: self.maps.rules.try_clone()?,
            held: Vec::new(),
            proc_root: None,
        };
        for file in FILES {
            let fd = hold(&dir.join(file))?;
            if fstatfs(&fd)?.f_type as u64 != libc::PROC_SUPER_MAGIC as u64 {
                return Err(denied());
            }
            probe.held.push((self.maps.inode(fd.as_fd())?, fd));
        }
        probe.check_task()?;
        for (inode, _) in &probe.held {
            probe
                .rules
                .put(inode, &[(u64::from(task) << 32) | MAP as u64])?;
        }
        // Pin the real procfs root before replying to the child. The
        // zygote can open it only after the map grants are withdrawn.
        if probe.signed_probe || probe.permit.is_none() {
            let fd = hold(Path::new("/proc"))?;
            if fstatfs(&fd)?.f_type as u64 != libc::PROC_SUPER_MAGIC as u64 {
                return Err(denied());
            }
            probe.proc_root = Some((self.maps.inode(fd.as_fd())?, fd));
        }
        if probe.signed_probe {
            probe.allow_proc_anchor()?;
        }
        probe.check_task()?;
        Ok(probe)
    }
}

fn isolated_child(status: &str, child: u32, parent: u32, owner: u32) -> bool {
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
    };
    let child = child.to_string();
    let owner = owner.to_string();
    field("PPid:") == Some(parent.to_string().as_str())
        && field("Tgid:") == Some(&child)
        && field("NSpid:").is_some_and(|line| line.split_whitespace().eq([child.as_str(), "1"]))
        && ["Uid:", "Gid:"]
            .iter()
            .all(|name| field(name).is_some_and(|v| v.split_whitespace().eq([owner.as_str(); 4])))
        && field("Groups:") == Some("")
        && field("Threads:") == Some("1")
        && field("NoNewPrivs:") == Some("1")
        && field("Seccomp:") == Some("2")
}

#[test]
fn only_namespace_init_with_the_original_owner_and_filters_can_set_maps() {
    let status = "PPid: 22\nTgid: 55\nNSpid: 55 1\nUid: 77 77 77 77\nGid: 77 77 77 77\nGroups:\nThreads: 1\nNoNewPrivs: 1\nSeccomp: 2";
    assert!(isolated_child(status, 55, 22, 77));
    for (was, now) in [
        ("55 1", "55 2"),
        ("55 1", "55"),
        ("PPid: 22", "PPid: 9"),
        ("Gid: 77", "Gid: 0"),
        ("Uid: 77", "Uid: 1"),
        ("Groups:", "Groups: 3"),
        ("Threads: 1", "Threads: 2"),
        ("Seccomp: 2", "Seccomp: 0"),
        ("NoNewPrivs: 1", "NoNewPrivs: 0"),
    ] {
        assert!(!isolated_child(&status.replace(was, now), 55, 22, 77));
    }
}

impl<'a> MapProbe<'a> {
    // Chromium counts the links on self/task with fstatat relative to
    // this directory. The kernel still refuses getdents and all reads.
    fn allow_proc_anchor(&mut self) -> io::Result<()> {
        let (inode, fd) = self.proc_root.take().ok_or_else(denied)?;
        self.held.push((inode, fd));
        self.rules
            .put(&inode, &[(u64::from(self.pid) << 32) | PROC as u64])
    }

    /// The stopped child is about to duplicate this descriptor onto stdin.
    /// Check the actual open description against our pinned device.
    pub fn is_null_input(&self, source: BorrowedFd<'_>) -> io::Result<bool> {
        self.check_task()?;
        if self.permit.is_some() || self.signed_probe || self.held.len() != FILES.len() + 1 {
            return Ok(false);
        }
        let device = fstat(&self.held[FILES.len()].1)?;
        let file = fstat(source)?;
        let flags = rustix::fs::fcntl_getfl(source)?;
        Ok((file.st_dev, file.st_ino) == (device.st_dev, device.st_ino)
            && !flags.intersects(OFlags::PATH | OFlags::WRONLY | OFlags::RDWR))
    }

    fn check_task(&self) -> io::Result<()> {
        if self.namespace.metadata()?.ino()
            != fs::metadata(format!("/proc/{}/ns/user", self.pid))?.ino()
            || pid(self.member)? != self.pid
        {
            return Err(denied());
        }
        Ok(())
    }

    /// Even an open map descriptor must lose its grant before the task
    /// can create its next namespace. Never replenish the clone grant.
    pub fn after_drop(&mut self) -> io::Result<()> {
        self.finish_maps(true)?;
        self.permit
            .as_ref()
            .ok_or_else(denied)?
            .put(&task_key(self.pid), &[libc::SYS_unshare as u64])
    }

    /// The probe is stopped in a successful exit. Check the kernel really
    /// put it in another user namespace before trusting the parent again.
    pub fn completed<'p>(&mut self, parent: BorrowedFd<'p>) -> io::Result<Zygote<'p>> {
        let dir = PathBuf::from(format!("/proc/{}", self.pid));
        let user = fs::metadata(dir.join("ns/user"))?.ino();
        if !self.signed_probe
            || !self.held.is_empty()
            || user == self.namespace.metadata()?.ino()
            || user == fs::metadata("/proc/self/ns/user")?.ino()
            || !fs::read(dir.join("uid_map"))?.is_empty()
            || !fs::read(dir.join("gid_map"))?.is_empty()
            || pid(self.member)? != self.pid
        {
            return Err(denied());
        }
        let permit = self.permit.take().ok_or_else(denied)?;
        if !matches!(permit.get::<_, 1>(&task_key(self.pid)), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        Ok(Zygote {
            parent,
            pid: pid(parent)?,
            group: self.group,
            permit,
            armed: false,
        })
    }

    /// Withdraw every map and null-device grant before exec. Only the
    /// zygote's own read-only directory anchor survives until guard drop.
    pub fn before_exec(mut self) -> io::Result<impl Drop + 'a> {
        if self.permit.is_some() || self.signed_probe {
            return Err(denied());
        }
        self.finish_maps(false)?;
        self.allow_proc_anchor()?;
        self.check_task()?;
        Ok(self)
    }

    fn finish_maps(&mut self, dropped: bool) -> io::Result<()> {
        if self.held.len() < FILES.len() {
            return Err(denied());
        }
        for (inode, _) in &self.held {
            self.rules.remove(inode)?;
        }
        self.held.clear();
        let read = |name: &str| fs::read_to_string(format!("/proc/{}/{name}", self.pid));
        let owner = self.owner.to_string();
        let status = read("status")?;
        let field = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .map(str::trim)
        };
        for map in ["uid_map", "gid_map"] {
            if !read(map)?
                .split_whitespace()
                .eq([owner.as_str(), owner.as_str(), "1"])
            {
                return Err(denied());
            }
        }
        if read("setgroups")?.trim() != "deny"
            || field("Threads:") != Some("1")
            || field("Groups:") != Some("")
            || dropped
                && ["CapEff:", "CapPrm:", "CapInh:", "CapAmb:"]
                    .iter()
                    .any(|name| field(name) != Some("0000000000000000"))
        {
            return Err(denied());
        }
        self.check_task()
    }
}

impl Drop for MapProbe<'_> {
    fn drop(&mut self) {
        if let Some(permit) = &self.permit {
            let _ = permit.remove(&task_key(self.pid));
        }
        for (inode, _) in &self.held {
            let _ = self.rules.remove(inode);
        }
    }
}
