//! Temporary cgroup socket marks. The links, groups and worker last only for
//! this check. Nothing is attached to an existing cgroup.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::{Child, Command};

struct Group(PathBuf);

impl Drop for Group {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir(&self.0) {
            eprintln!("{}: {e}", self.0.display());
        }
    }
}

pub struct App {
    pub id: u64,
    pub mark: u32,
    _link: OwnedFd,
    group: Group,
}

impl App {
    pub fn new(mark: u32) -> io::Result<Self> {
        let path = PathBuf::from(format!(
            "/sys/fs/cgroup/doma-net-{}-{mark}",
            std::process::id()
        ));
        std::fs::create_dir(&path)?;
        let group = Group(path);
        let dir = File::open(&group.0)?;
        let id = dir.metadata()?.ino();
        Ok(Self {
            id,
            mark,
            _link: doma_room_net::shared::mark::attach(&dir, mark)?,
            group,
        })
    }

    /// This fixed Rust fixture is the only program the probe can start. Join the
    /// cgroup before exec and drop root, including CAP_NET_RAW and CAP_NET_ADMIN.
    pub fn worker(&self, callback_port: Option<u16>) -> io::Result<Child> {
        let procs = OpenOptions::new()
            .write(true)
            .open(self.group.0.join("cgroup.procs"))?;
        let program = File::open(std::env::current_exe()?)?;
        let mut command = Command::new(format!("/proc/self/fd/{}", program.as_raw_fd()));
        match callback_port {
            Some(port) => command.arg("allow").arg(port.to_string()),
            None => command.arg("deny"),
        };
        command
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        let parent = std::process::id();
        // SAFETY: only async-signal-safe syscalls in the child. The fd stays
        // live until exec. No allocator or lock is used after fork.
        unsafe {
            command.pre_exec(move || {
                if libc::write(procs.as_raw_fd(), c"0".as_ptr().cast(), 1) != 1
                    || libc::setgroups(0, std::ptr::null()) != 0
                    || libc::setgid(65534) != 0
                    || libc::setuid(65534) != 0
                    || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    || libc::getppid() as u32 != parent
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn()
    }
}
