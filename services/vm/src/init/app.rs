//! The programs in the machine: the one that shows the windows outside, and the app.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use doma_vm::{ENDED, Inside, USER};
use rustix::process::WaitOptions;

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
        .current_dir(HOME)
        .spawn()?;
    wait(&app, shows);
    Ok(())
}

/// Every program in the machine is the user's, and none can become root.
fn as_user<'a>(command: &'a mut Command, inside: &Inside) -> &'a mut Command {
    let output = || match inside.loud {
        true => crate::console().map_or(Stdio::null(), Stdio::from),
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
            let failed = command
                .env("LISTEN_PID", std::process::id().to_string())
                .exec();
            say(&format!("the windows: {failed}"));
            std::process::exit(1)
        }
        child => Ok(child as u32),
    }
}

/// How long something that the app has left behind may take to open a window. Some apps start another program and end at once.
const PATIENCE: Duration = Duration::from_secs(10);

/// Waits until nobody can see anything of the app any more. Everything that lost its parent comes here, because this is the first
/// program.
fn wait(app: &Child, shows: u32) {
    let mut has_ended = false;
    let mut until = Instant::now();
    loop {
        // Usually this sleeps until a program ends. Only for a while after the end of an app, it looks whether more comes.
        let is_watching = has_ended && !is_seen();
        if is_watching && (Instant::now() >= until || !leaves_programs(shows)) {
            return;
        }
        let how = if is_watching {
            WaitOptions::NOHANG
        } else {
            WaitOptions::empty()
        };
        match rustix::process::wait(how) {
            Ok(Some((ended, status))) => {
                let ended = ended.as_raw_nonzero().get() as u32;
                let code = status.exit_status();
                let code = code
                    .or_else(|| Some(128 + status.terminating_signal()?))
                    .unwrap_or(1);
                if ended == shows {
                    say(&format!("nothing shows the windows any more: {code}"));
                    return;
                }
                if ended == app.id() {
                    say(&format!("{ENDED}{code}"));
                    has_ended = true;
                }
                until = Instant::now() + PATIENCE;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return,
        }
    }
}

/// Whether a program is connected to the desktop.
fn is_seen() -> bool {
    let sockets = std::fs::read_to_string("/proc/net/unix").unwrap_or_default();
    has_connection(
        &sockets,
        &[&format!("{RUNTIME}/wayland-0"), "@/tmp/.X11-unix/X0"],
    )
}

/// In `/proc/net/unix`, each connection to a socket has a line with the path of that, and with the state 3. The proxy keeps some of
/// them although nobody is at the other end any more. Then the first number, the references, is 2 and not 3.
fn has_connection(sockets: &str, paths: &[&str]) -> bool {
    sockets.lines().any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let references = words
            .get(1)
            .and_then(|word| u32::from_str_radix(word, 16).ok());
        references.is_some_and(|references| references > 2)
            && words.get(5) == Some(&"03")
            && words.get(7).is_some_and(|path| paths.contains(path))
    })
}

/// Whether any program is left beside this one, those of the kernel, and the one for the windows with its X server.
fn leaves_programs(shows: u32) -> bool {
    let mut parents = BTreeMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        // The name is in brackets and can have anything in it.
        let after = stat.rsplit_once(')').map_or("", |(_, after)| after);
        if let Some(parent) = after
            .split_whitespace()
            .nth(1)
            .and_then(|word| word.parse().ok())
        {
            parents.insert(id, parent);
        }
    }
    has_others(&parents, shows)
}

/// `parents` has the parent of each program. The kernel's own threads come from number 2.
fn has_others(parents: &BTreeMap<u32, u32>, shows: u32) -> bool {
    parents.keys().any(|id| {
        let mut at = *id;
        loop {
            if at == 2 || at == shows {
                return false;
            }
            match parents.get(&at) {
                Some(0) | None => return at != 1 || *id != 1,
                Some(parent) => at = *parent,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_is_left_behind_counts_and_the_x_server_doesnt() {
        // The first program, a thread of the kernel, the proxy and its X server.
        let quiet = BTreeMap::from([(1, 0), (2, 0), (20, 2), (50, 1), (51, 50)]);
        assert!(!has_others(&quiet, 50));
        let mut left = quiet.clone();
        left.insert(60, 1);
        assert!(has_others(&left, 50));
    }

    #[test]
    fn only_connections_count_and_not_the_sockets_that_wait() {
        let head = "Num       RefCount Protocol Flags    Type St Inode Path\n";
        let waits = "0000: 00000002 00000000 00010000 0001 01 7 /run/user/1000/wayland-0\n";
        let open = "0000: 00000003 00000000 00000000 0001 03 8 /run/user/1000/wayland-0\n";
        let other = "0000: 00000003 00000000 00000000 0001 03 9\n";
        let left = "0000: 00000002 00000000 00000000 0001 03 8 /run/user/1000/wayland-0\n";
        let paths = ["/run/user/1000/wayland-0"];
        assert!(!has_connection(&format!("{head}{waits}{left}"), &paths));
        assert!(!has_connection(&format!("{head}{waits}{other}"), &paths));
        assert!(has_connection(&format!("{head}{waits}{open}"), &paths));
    }
}
