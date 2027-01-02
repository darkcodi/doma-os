//! Temporary cgroup socket marks. The links, groups and worker last only for
//! this check. Nothing is attached to an existing cgroup.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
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
            _link: attach(&dir, mark)?,
            group,
        })
    }

    /// This fixed Rust fixture is the only program the probe can start. Join the
    /// cgroup before exec and drop root, including CAP_NET_RAW and CAP_NET_ADMIN.
    pub fn worker(&self, allowed: bool, port: u16) -> io::Result<Child> {
        let procs = OpenOptions::new()
            .write(true)
            .open(self.group.0.join("cgroup.procs"))?;
        let program = File::open(std::env::current_exe()?)?;
        let mut command = Command::new(format!("/proc/self/fd/{}", program.as_raw_fd()));
        command
            .env_clear()
            .arg(if allowed { "allow" } else { "deny" })
            .arg(port.to_string())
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

fn bpf(command: u32, words: &[u64]) -> io::Result<OwnedFd> {
    // SAFETY: The only two commands here return new fds. The instructions
    // and licence in the load request live through this synchronous syscall.
    let fd = unsafe { libc::syscall(libc::SYS_bpf, command, words.as_ptr(), size_of_val(words)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: bpf just returned this descriptor and its only owner is here.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn attach(dir: &File, mark: u32) -> io::Result<OwnedFd> {
    // As in doma-protected, Linux's little-endian 8-byte bpf_insn.
    let program = [
        0x02b7_u64 | (u64::from(mark) << 32), // r2 = mark
        0x0010_2163,                          // *(u32 *)(r1 + offsetof(bpf_sock, mark)) = r2
        0x0000_0001_0000_00b7,                // r0 = 1
        0x95,                                 // exit
    ];
    const SOCK_CREATE: u64 = 2; // BPF_CGROUP_INET_SOCK_CREATE
    let mut load = [0_u64; 18];
    load[0] = 9 | ((program.len() as u64) << 32); // BPF_PROG_TYPE_CGROUP_SOCK
    load[1] = program.as_ptr() as u64;
    load[2] = c"GPL".as_ptr() as u64;
    load[8] = SOCK_CREATE << 32;
    let program = bpf(5, &load)?; // BPF_PROG_LOAD
    let fds = program.as_raw_fd() as u64 | ((dir.as_raw_fd() as u64) << 32);
    bpf(28, &[fds, SOCK_CREATE]) // BPF_LINK_CREATE
}
