//! Private test network. The only worker is the fixed code below. It never
//! executes a file, takes commands or has access to a real session.
use super::*;
use doma_launch_proof::{group::Group, picker};
use doma_room::managed::Broker;
use doma_room_net::{netlink, shared::Queue};
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::{fs::chown, net::UnixDatagram};
use std::path::Path;
use std::process::{Command, Stdio};

const OWNER: u32 = 65534;
const QUEUE: u16 = 1043;

fn install() -> Result<()> {
    netlink::Netlink::open()?.change(netlink::turn_on(1, 0))?;
    let mut nft = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    writeln!(
        nft.stdin.take().unwrap(),
        "table inet managed {{
        chain check {{
            type filter hook output priority filter; policy accept;
            meta skuid {OWNER} meta l4proto {{ tcp, udp }} queue num {QUEUE}
            meta skuid {OWNER} drop
        }}
    }}"
    )?;
    ensure!(nft.wait()?.success(), "nft refused the private test rules.");
    Ok(())
}

// No allocator, library locks or runtime in the clone. Only the status
// socket survives. Neither the project nor a network socket is inherited.
fn worker(home: i32, channel: i32, parent: i32) -> bool {
    let mut byte = 0u8;
    let mut reply = [0u8; 512];
    let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04site\x07example\0\0\x01\0\x01";
    let address = libc::sockaddr_in {
        sin_family: libc::AF_INET as _,
        sin_port: 53u16.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes([127, 0, 0, 1]),
        },
        sin_zero: [0; 8],
    };
    // SAFETY: all byte ranges are local or static, only this child changes
    // its descriptors, working directory, privilege and parent-death signal.
    unsafe {
        if libc::fchdir(home) != 0
            || libc::dup2(channel, 0) != 0
            || libc::syscall(libc::SYS_close_range, 1u32, u32::MAX, 0u32) != 0
            || libc::setgroups(0, std::ptr::null()) != 0
            || libc::setresgid(OWNER, OWNER, OWNER) != 0
            || libc::setresuid(OWNER, OWNER, OWNER) != 0
            || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
            || libc::getppid() != parent
            || libc::open(c"work/note".as_ptr(), libc::O_RDONLY) != -1
            || *libc::__errno_location() != libc::EACCES
            || libc::send(0, b"r".as_ptr().cast(), 1, 0) != 1
            || libc::recv(0, (&raw mut byte).cast(), 1, 0) != 1
            || byte != b'g'
        {
            return false;
        }
        let note = libc::open(c"work/note".as_ptr(), libc::O_WRONLY);
        if note < 0
            || libc::write(note, b"y".as_ptr().cast(), 1) != 1
            || libc::open(c"other/note".as_ptr(), libc::O_RDONLY) != -1
            || *libc::__errno_location() != libc::EACCES
        {
            return false;
        }
        let sock = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if sock < 0
            || libc::connect(
                sock,
                (&raw const address).cast(),
                size_of_val(&address) as _,
            ) != 0
            || libc::send(sock, query.as_ptr().cast(), query.len(), 0) != query.len() as isize
        {
            return false;
        }
        let n = libc::recv(sock, reply.as_mut_ptr().cast(), reply.len(), 0);
        if n < 4
            || n > reply.len() as isize
            || !reply[..n as usize].ends_with(&[203, 0, 113, 6])
            || libc::send(0, b"y".as_ptr().cast(), 1, 0) != 1
        {
            return false;
        }
        // Only a kill on revocation counts, never a normal return.
        libc::recv(0, (&raw mut byte).cast(), 1, 0);
    }
    false
}

fn spawn(group: &Group, home: &Path) -> Result<(OwnedFd, tokio::net::UnixDatagram)> {
    let home = File::open(home)?;
    let folder = File::open(group.folder())?;
    let (server, child) = UnixDatagram::pair()?;
    server.set_nonblocking(true)?;
    let server = tokio::net::UnixDatagram::from_std(server)?;
    let mut pidfd = -1i32;
    let parent = std::process::id() as i32;
    // SAFETY: fork-like clone with separate memory and descriptors, a
    // synchronous pidfd result and only async-signal-safe code in the child.
    unsafe {
        let mut args: libc::clone_args = std::mem::zeroed();
        args.flags = libc::CLONE_INTO_CGROUP | libc::CLONE_PIDFD as u64;
        args.cgroup = folder.as_raw_fd() as u64;
        args.exit_signal = libc::SIGCHLD as u64;
        args.pidfd = (&raw mut pidfd) as u64;
        match libc::syscall(libc::SYS_clone3, &args, size_of_val(&args)) {
            -1 => Err(io::Error::last_os_error().into()),
            0 => libc::_exit(i32::from(!worker(
                home.as_raw_fd(),
                child.as_raw_fd(),
                parent,
            ))),
            _ => Ok((OwnedFd::from_raw_fd(pidfd), server)),
        }
    }
}

pub async fn prove() -> Result<()> {
    install()?;
    let queue = Queue::bind(QUEUE).await?;
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new(root.path()).await?;
    let home = root.path().join("home");
    for folder in ["work", "other"] {
        fs::create_dir_all(home.join(folder))?;
        let path = home.join(folder).join("note");
        fs::write(&path, b"n")?;
        chown(path, Some(OWNER), None)?;
    }
    let start = fixture.start("proof", Level::Yes).await?;
    let run = start.run.clone();
    let group = Group::create(1, &start.app, OWNER)?;
    let who = group.identity().clone();
    let live = fixture.live(&who, start).await?;
    // This process is also the fixture's trusted picker. Pin it before
    // starting the worker. No PID from the wire is ever trusted.
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let broker = Broker::install(group, portal, home.clone())?;
    let (exit, line) = spawn(broker.group(), &home)?;
    let exercise = async {
        let mut byte = [0];
        ensure!(line.recv(&mut byte).await? == 1 && byte == *b"r");
        fixture.choose(&run).await?;
        let project = home.join("work");
        tokio::task::spawn_blocking(move || {
            picker::confirm(&who, vec![project], picker::Access::Change)
        })
        .await??;
        line.send(b"g").await?;
        ensure!(line.recv(&mut byte).await? == 1 && byte == *b"y");
        ensure!(fs::read(home.join("work/note"))? == b"y");
        fixture.revoke("proof")?;
        std::future::pending().await
    };
    let lookup = |name: String| async move {
        if name != "site.example" {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(vec![[203, 0, 113, 6].into()])
    };
    let result = broker.run(&live, queue, lookup, exercise).await;
    // SAFETY: AsyncFd takes ownership and keeps the pidfd stable.
    let exit = unsafe { tokio::io::unix::AsyncFd::register(exit)? };
    exit.readable().await?.retain_ready();
    let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
    broker.finish()?;
    ensure!(
        result? == End::Revoked
            && status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL)
    );
    Ok(())
}
