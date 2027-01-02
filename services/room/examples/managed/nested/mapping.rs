//! Repeat the ID setup and second namespace check from Chromium's probe.
//! Each operation must be performed by the child under the installed policy.
use super::{OWNER, Result, ensure, fs, io, refused_clone};
use anyhow::Context;
use std::io::Write;

fn checked(result: libc::c_long) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn initialize(launcher: i32) -> Result<fs::File> {
    let open = |path: &str| fs::OpenOptions::new().write(true).open(path);
    for name in ["uid_map", "gid_map", "setgroups"] {
        ensure!(
            open(&format!("/proc/{launcher}/{name}"))
                .unwrap_err()
                .kind()
                == io::ErrorKind::PermissionDenied
        );
    }
    ensure!(open("/proc/self/comm").unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    let write = |name: &str, bytes: &[u8]| -> Result<fs::File> {
        let path = format!("/proc/self/{name}");
        ensure!(fs::File::open(&path).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
        let mut file = open(&path).with_context(|| format!("Open own {name}"))?;
        ensure!(
            file.write(bytes)
                .with_context(|| format!("Set own {name}"))?
                == bytes.len()
        );
        Ok(file)
    };
    let map = format!("{OWNER} {OWNER} 1\n");
    write("setgroups", b"deny")?;
    write("gid_map", map.as_bytes())?;
    let old = write("uid_map", map.as_bytes())?;
    ensure!(
        rustix::process::getuid().as_raw() == OWNER && rustix::process::getgid().as_raw() == OWNER
    );
    ensure!(rustix::process::getgroups()?.is_empty());
    let header = [0x2008_0522u32, 0]; // Linux capability ABI v3, this thread.
    let empty = [0u32; 6];
    // SAFETY: a v3 header and two records of three 32-bit capability sets.
    checked(unsafe { libc::syscall(libc::SYS_capset, header.as_ptr(), empty.as_ptr()) })
        .context("Drop namespace capabilities")?;
    ensure!(refused_clone()? == libc::EACCES);
    // SAFETY: No pointer arguments. The broker has not yet armed the grant.
    let denied = unsafe { libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER) };
    ensure!(denied == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EACCES));
    Ok(old)
}

pub(super) fn enter(mut old: fs::File) -> Result<()> {
    // The broker removed the rule for this description before arming unshare.
    ensure!(old.write(b"0 0 1\n").unwrap_err().raw_os_error() == Some(libc::EACCES));
    ensure!(refused_clone()? == libc::EACCES);
    // SAFETY: This is the surviving, single-threaded fixture task.
    checked(unsafe { libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER) })
        .context("Unshare only the user namespace")?;
    Ok(())
}
