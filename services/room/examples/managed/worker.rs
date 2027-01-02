//! The installed ELF is started afresh, with a real HOME and no root
//! environment. It takes only the fixed fixture's test arguments.
use super::*;
use anyhow::Context;
use rustix::net::{RecvFlags, SendFlags, recv, send};
use std::{
    ffi::CString,
    fs,
    io::{self, Read},
    net::UdpSocket,
    os::{fd::FromRawFd, unix::net::UnixDatagram},
    path::Path,
};

// A real fork and exec. Keep a denied exec distinct from a tool that ran
// and returned a failure status.
fn tool(path: &str, file: &str) -> Result<i32> {
    let program = CString::new(path)?;
    let file = CString::new(file)?;
    let args = [
        program.as_ptr(),
        c"-qx".as_ptr(),
        c"outside".as_ptr(),
        file.as_ptr(),
        std::ptr::null(),
    ];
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
            libc::execve(program.as_ptr(), args.as_ptr(), [std::ptr::null()].as_ptr());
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

pub fn run(grep: &str, denied: &str, registration: &str, profile: &str) -> Result<()> {
    // SAFETY: FD 0 is the inherited private status socket.
    let line = unsafe { UnixDatagram::from_raw_fd(0) };
    let result = exercise(&line, grep, denied, registration, profile);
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
    let mut byte = [0];
    let mut window = display::restricted(&home.parent().unwrap().join("display"))
        .context("private Wayland connection")?;
    builds::request(false)?;
    window.paste(false)?;
    send(line, b"r", SendFlags::empty())?;
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"p");
    let mut build = builds::request(true)?;
    window.paste(true)?;
    window.copy(|| {
        send(line, b"c", SendFlags::empty())
            .map(|_| ())
            .map_err(Into::into)
    })?;
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"g");
    fs::write(&note, b"y")?;
    ensure!(fs::read("other/note").unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    send(line, b"e", SendFlags::empty())?;
    ensure!(recv(line, &mut byte, RecvFlags::empty())?.0 == 1);
    ensure!(fs::read(&note)? == b"outside\n");
    match byte[0] {
        b'x' => {}
        #[cfg(feature = "cargo-proof")]
        b'B' => doma_build_server::managed_proof::build(builds::request(true)?, Path::new("work"))?,
        _ => anyhow::bail!("Unexpected edit notification."),
    }
    send(line, b"b", SendFlags::empty())?;
    // Stopping the service must end the backend and its open connection.
    ensure!(build.read(&mut byte)? == 0);
    for (path, file, expected) in [
        (grep, "work/note", 0),
        (grep, "other/note", 2),
        (denied, "work/note", 126),
    ] {
        let status = tool(path, file)?;
        ensure!(
            status == expected,
            "{path} on {file} returned {status}, expected {expected}"
        );
    }

    let sock = UdpSocket::bind("127.0.0.1:0")?;
    sock.connect("127.0.0.1:53")?;
    let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04site\x07example\0\0\x01\0\x01";
    ensure!(send(&sock, query, SendFlags::empty())? == query.len());
    let mut reply = [0; 512];
    let (n, _) = recv(&sock, &mut reply, RecvFlags::empty())?;
    ensure!(reply[..n].ends_with(&[203, 0, 113, 6]));
    send(line, b"y", SendFlags::empty())?;
    recv(line, &mut byte, RecvFlags::empty())?;
    anyhow::bail!("Only a kill on revocation counts")
}
