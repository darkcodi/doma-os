//! The disposable guest's namespace probe writes its own maps without a
//! privileged helper. Both the signed and synthetic probes must drop all
//! capabilities before the kernel can admit the last step.
use super::*;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::unix::fs::MetadataExt;

pub(super) const MAP: i32 = 128;
pub(super) const PROC: i32 = 256;
const FILES: [&str; 3] = ["setgroups", "uid_map", "gid_map"];

pub struct MapProbe<'a> {
    member: BorrowedFd<'a>,
    pid: u32,
    owner: u32,
    namespace: File,
    rules: Table,
    held: Vec<(u64, OwnedFd)>,
    permit: Table,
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
            permit: self.probe.take().ok_or_else(denied)?,
            rules: self.maps.rules.try_clone()?,
            held: Vec::new(),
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
        // Chromium counts the links on self/task with fstatat relative to
        // this directory. The kernel still refuses getdents and all reads.
        if self.maps.channels.get::<_, 5>(&self.group)?[2] == kernel::PRIVATE_MESSAGES as u64 {
            let fd = hold(Path::new("/proc"))?;
            if fstatfs(&fd)?.f_type as u64 != libc::PROC_SUPER_MAGIC as u64 {
                return Err(denied());
            }
            let inode = self.maps.inode(fd.as_fd())?;
            probe.held.push((inode, fd));
            probe
                .rules
                .put(&inode, &[(u64::from(task) << 32) | PROC as u64])?;
        }
        probe.check_task()?;
        Ok(probe)
    }
}

impl MapProbe<'_> {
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
            || ["CapEff:", "CapPrm:", "CapInh:", "CapAmb:"]
                .iter()
                .any(|name| field(name) != Some("0000000000000000"))
        {
            return Err(denied());
        }
        self.check_task()?;
        let task = u64::from(self.pid);
        self.permit.put(&((task << 32) | task), &[1])?;
        Ok(())
    }
}

impl Drop for MapProbe<'_> {
    fn drop(&mut self) {
        let task = u64::from(self.pid);
        let _ = self.permit.remove(&((task << 32) | task));
        for (inode, _) in &self.held {
            let _ = self.rules.remove(inode);
        }
    }
}
