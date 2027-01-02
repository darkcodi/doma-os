//! The installed ELF is started afresh, with a real HOME and no root
//! environment. It takes only the fixed fixture's test arguments.
use super::*;
use anyhow::Context;
use doma_launch_proof::launch::Tool;
use rustix::net::{RecvFlags, SendFlags, recv, send};
use std::{
    ffi::{CStr, CString},
    fs,
    io::{self, Read},
    net::{Ipv4Addr, UdpSocket},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixDatagram,
    },
    path::Path,
};

// A real fork and exec. Keep a denied exec distinct from a tool that ran
// and returned a failure status.
pub fn tool(path: &str, args: &[&str], env: &[CString], log: Option<&fs::File>) -> Result<i32> {
    let program = CString::new(path)?;
    let args = args
        .iter()
        .map(|&s| CString::new(s))
        .collect::<Result<Vec<_>, _>>()?;
    let mut argv = vec![program.as_ptr()];
    argv.extend(args.iter().map(|s| s.as_ptr()));
    argv.push(std::ptr::null());
    let mut envp: Vec<_> = env.iter().map(|s| s.as_ptr()).collect();
    envp.push(std::ptr::null());
    let log = log.map(AsRawFd::as_raw_fd);
    let mut status = 0;
    // SAFETY: no shared state, all arguments remain valid through exec.
    unsafe {
        let pid = libc::syscall(
            libc::SYS_clone,
            libc::SIGCHLD,
            0usize,
            0usize,
            0usize,
            0usize,
        ) as i32;
        if pid == 0 {
            // Replace the worker's private control socket with its null input.
            if libc::close(0) != 0 || libc::fcntl(1, libc::F_DUPFD, 0) != 0 {
                libc::_exit(125);
            }
            if let Some(log) = log {
                for fd in [1, 2] {
                    if libc::close(fd) != 0 || libc::fcntl(log, libc::F_DUPFD, fd) != fd {
                        libc::_exit(125);
                    }
                }
            }
            libc::execve(program.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(if *libc::__errno_location() == libc::EACCES {
                126
            } else {
                127
            });
        }
        ensure!(pid > 0 && libc::waitpid(pid, &mut status, 0) == pid);
    }
    ensure!(libc::WIFEXITED(status));
    Ok(libc::WEXITSTATUS(status))
}

pub fn run(grep: &str, denied: &str, registration: &str, profile: &str, cargo: bool) -> Result<()> {
    // SAFETY: FD 0 is the inherited private status socket.
    let line = unsafe { UnixDatagram::from_raw_fd(0) };
    let result = exercise(&line, grep, denied, registration, profile, cargo);
    if let Err(error) = &result {
        let _ = send(
            &line,
            format!("worker: {error:#}").as_bytes(),
            SendFlags::empty(),
        );
    }
    result
}

fn exercise(
    line: &UnixDatagram,
    grep: &str,
    denied: &str,
    registration: &str,
    profile: &str,
    cargo: bool,
) -> Result<()> {
    let home = std::env::current_dir().context("working directory")?;
    ensure!(home == Path::new(&std::env::var_os("HOME").unwrap_or_default()));
    ensure!(rustix::process::geteuid().as_raw() == kernel::OWNER);
    ensure!(rustix::process::getegid().as_raw() == kernel::OWNER);
    ensure!(rustix::process::getgroups()?.is_empty());
    profile::worker(&home, profile)?;
    // SAFETY: signal zero only probes the right to send a signal.
    ensure!(
        unsafe { libc::kill(libc::getppid(), 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    );
    for path in [registration, "/sys/fs/cgroup/cgroup.procs"] {
        ensure!(fs::OpenOptions::new().write(true).open(path).is_err());
    }
    let note = home.join("work/note");
    ensure!(fs::read(&note).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    if !cargo {
        ensure!(fs::read("saved/note").context("saved project")? == b"remembered");
        ensure!(
            fs::write("saved/note", "changed").unwrap_err().kind()
                == io::ErrorKind::PermissionDenied
        );
        ensure!(fs::read("other/note").unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    }
    let mut byte = [0];
    let mut window = display::restricted(&home.parent().unwrap().join("display"))
        .context("private Wayland connection")?;
    if !cargo || profile.is_empty() {
        builds::request(false)?;
        if cargo {
            ensure!(tool(Tool::GUEST_CARGO, &["--doma-help"], &[], None)? == 126);
        }
    }
    window.paste(false)?;
    send(line, b"r", SendFlags::empty())?;
    if profile.is_empty() {
        ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"v");
        window.paste_after_key().context("paste after Ctrl+V")?;
        send(line, b"v", SendFlags::empty())?;
        ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"n");
        window
            .paste(false)
            .context("paste after the gesture expired")?;
        send(line, b"r", SendFlags::empty())?;
    }
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"p");
    let mut build = builds::request(true)?;
    window.paste(true)?;
    window.copy(|| {
        send(line, b"c", SendFlags::empty())
            .map(|_| ())
            .map_err(Into::into)
    })?;
    if !cargo && profile.is_empty() {
        ensure!(fs::read("Inbox/poem").context("unexpected read")? == b"poem");
        for file in ["Inbox/letter", "Inbox/.hidden"] {
            ensure!(fs::read(file).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
        }
        send(line, b"q", SendFlags::empty())?;
    }
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"g");
    fs::write(&note, b"y")?;
    ensure!(fs::read("other/note").unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    send(line, b"e", SendFlags::empty())?;
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1);
    ensure!(fs::read(&note)? == b"outside\n");
    match byte[0] {
        b'x' => {}
        #[cfg(feature = "cargo-proof")]
        b'B' if cargo && !profile.is_empty() => cargo::build()?,
        _ => anyhow::bail!("Unexpected edit notification."),
    }
    send(line, b"b", SendFlags::empty())?;
    #[cfg(feature = "push-proof")]
    if std::env::var_os("SSH_AUTH_SOCK").is_some() {
        push::pushes(line)?;
    }
    // Stopping the service must end the backend and its open connection.
    ensure!(build.read(&mut byte)? == 0);
    for (path, file, expected) in [
        (grep, "work/note", 0),
        (grep, "other/note", 2),
        (denied, "work/note", 126),
    ] {
        let status = tool(path, &["-qx", "outside", file], &[], None)?;
        ensure!(
            status == expected,
            "{path} on {file} returned {status}, expected {expected}"
        );
    }

    ensure!(lookup(c"libc.example.")? == Some(Ipv4Addr::new(203, 0, 113, 6)));
    ensure!(lookup(c"deny.example.")?.is_none());
    let sock = UdpSocket::bind("127.0.0.1:0")?;
    sock.connect("127.0.0.1:53")?;
    let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04site\x07example\0\0\x01\0\x01";
    ensure!(send(&sock, query, SendFlags::empty())? == query.len());
    let mut reply = [0; 512];
    let (n, _) = recv(&sock, &mut reply, RecvFlags::empty())?;
    ensure!(reply[..n].ends_with(&[203, 0, 113, 6]));
    #[cfg(feature = "push-proof")]
    if std::env::var_os("SSH_AUTH_SOCK").is_some() {
        let launcher = rustix::process::getppid();
        send(line, b"f", SendFlags::empty())?;
        ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"f");
        // SAFETY: the worker is single-threaded. The same fork-like clone
        // used for its tools shares neither memory nor a descriptor table.
        match unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) } {
            -1 => return Err(io::Error::last_os_error().into()),
            0 => {}
            _ => return Ok(()),
        }
        ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"s");
        ensure!(launcher.is_some() && rustix::process::getppid() == launcher);
        ensure!(fs::read(&note)? == b"outside\n");
        fs::write(&note, b"child")?;
        for access in [
            fs::read("other/note").map(drop),
            fs::write("other/note", b"child"),
        ] {
            ensure!(access.is_err_and(|e| e.raw_os_error() == Some(libc::EACCES)));
        }
        ensure!(lookup(c"libc.example.")? == Some(Ipv4Addr::new(203, 0, 113, 6)));
        ensure!(lookup(c"deny.example.")?.is_none());
        capture::no_sources()?;
    }
    send(line, b"y", SendFlags::empty())?;
    recv(line, &mut byte, RecvFlags::empty())?;
    anyhow::bail!("Only a kill on revocation counts")
}

// Ask libc for one family. Paired A and AAAA queries can require sendmmsg,
// which the worker cannot use. A timeout must never count as a refusal.
fn lookup(name: &CStr) -> Result<Option<Ipv4Addr>> {
    // SAFETY: zero is valid for every unused field in the hints.
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_family = libc::AF_INET;
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut head = std::ptr::null_mut();
    // SAFETY: the name and hints outlive the call and head is writable.
    let code = unsafe { libc::getaddrinfo(name.as_ptr(), std::ptr::null(), &hints, &mut head) };
    if code == libc::EAI_NONAME {
        return Ok(None);
    }
    ensure!(code == 0, "getaddrinfo({name:?}) returned {code}");
    // SAFETY: success with AF_INET returns a nonempty list of IPv4
    // addresses. Copy the first one before freeing the list exactly once.
    let ip = unsafe {
        let address = (*(*head).ai_addr.cast::<libc::sockaddr_in>()).sin_addr;
        libc::freeaddrinfo(head);
        Ipv4Addr::from(address.s_addr.to_ne_bytes())
    };
    Ok(Some(ip))
}
