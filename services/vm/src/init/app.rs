//! The programs in the machine: the one that shows the windows outside, and the app.

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

use doma_vm::{Inside, USER};

use crate::say;
use crate::system::{HOME, RUNTIME};

/// Runs the app, and returns when nothing of it is left that somebody could see.
pub fn run(inside: &Inside) -> io::Result<()> {
    let wayland = UnixListener::bind(format!("{RUNTIME}/wayland-0"))?;
    std::os::unix::fs::chown(format!("{RUNTIME}/wayland-0"), Some(USER), Some(USER))?;
    let mut sockets = vec![("wayland", OwnedFd::from(wayland))];
    if inside.xwayland.is_some() {
        let name = SocketAddr::from_abstract_name("/tmp/.X11-unix/X0")?;
        sockets.push(("x11", OwnedFd::from(UnixListener::bind_addr(&name)?)));
    }
    let shows = proxy(inside, &sockets)?;
    drop(sockets);

    let mut command = Command::new(&inside.command[0]);
    command.args(&inside.command[1..]);
    let app = as_user(&mut command, inside)
        .env("WAYLAND_DISPLAY", "wayland-0")
        .envs(inside.xwayland.is_some().then_some(("DISPLAY", ":0")))
        .current_dir(inside.folder.as_deref().unwrap_or(HOME))
        .spawn()?;
    wait(&app, shows);
    Ok(())
}

/// Every program in the machine is the user's, and none can become root.
fn as_user<'a>(command: &'a mut Command, inside: &Inside) -> &'a mut Command {
    let output = || match inside.loud {
        true => File::options().write(true).open("/dev/hvc0").map_or(Stdio::null(), Stdio::from),
        false => Stdio::null(),
    };
    command
        .env_clear()
        .envs(&inside.env)
        .env("HOME", HOME)
        .env("USER", "user")
        .env("LOGNAME", "user")
        .env("XDG_RUNTIME_DIR", RUNTIME)
        .stdin(Stdio::null())
        .stdout(output())
        .stderr(output())
        .uid(USER)
        .gid(USER);
    // SAFETY: only calls that are allowed between fork and exec.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::thread::set_no_new_privs(true)?;
            Ok(())
        })
    }
}

/// Gets its sockets as systemd hands them over, so that the app needn't wait until it listens.
fn proxy(inside: &Inside, sockets: &[(&str, OwnedFd)]) -> io::Result<u32> {
    let mut command = Command::new(&inside.proxy);
    command.arg("--virtio-gpu");
    if let Some(xwayland) = &inside.xwayland {
        command.args(["--x-display=0", "--xwayland-binary", xwayland]);
    }
    let names: Vec<&str> = sockets.iter().map(|(name, _)| *name).collect();
    as_user(&mut command, inside)
        .env("LISTEN_FDS", sockets.len().to_string())
        .env("LISTEN_FDNAMES", names.join(":"));
    // SAFETY: this program has one thread, so the copy of it can do everything that it can itself.
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            for (number, (_, socket)) in sockets.iter().enumerate() {
                // Far away first, so that none is in the way of another.
                // SAFETY: the sockets are open.
                unsafe { libc::dup2(socket.as_raw_fd(), 100 + number as i32) };
            }
            for number in 0..sockets.len() as i32 {
                // SAFETY: as above.
                unsafe { libc::dup2(100 + number, 3 + number) };
            }
            let failed = command.env("LISTEN_PID", std::process::id().to_string()).exec();
            say(&format!("the windows: {failed}"));
            std::process::exit(1)
        }
        child => Ok(child as u32),
    }
}

/// Everything that lost its parent comes here, because this is the first program.
fn wait(app: &Child, shows: u32) {
    loop {
        match rustix::process::wait(rustix::process::WaitOptions::empty()) {
            Ok(Some((ended, status))) => {
                let ended = ended.as_raw_nonzero().get() as u32;
                if ended == shows {
                    say(&format!("nothing shows the windows any more: {status:?}"));
                    return;
                }
                if ended == app.id() {
                    say(&format!("the app has ended: {status:?}"));
                    return;
                }
            }
            Ok(None) => {}
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return,
        }
    }
}
