//! A server of a room that works outside of it, in a sandbox of its own: the one for sound, and the X server.
//!
//! The app says to it whatever it likes, and could take it over with that. So it sees the store, a socket that apps connect to, and what
//! else it is given. Nothing of the owner is there, no network, no message bus and no other process, and the kernel refuses it what it
//! refuses the app.
//!
//! **It ends with this value.** bubblewrap ends what is in the sandbox if it ends itself, but only from the moment on in which that
//! starts. Whoever ends bubblewrap earlier leaves a program behind that nobody knows of. So this holds on to the program, too.

use anyhow::{Context, Result};
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use serde::Deserialize;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::process::{Child, Command};

/// The number of the socket for apps in the sandbox. systemd passes sockets on from this one, so programs know it.
pub const SOCKET: i32 = 3;
/// So long bubblewrap gets to make the sandbox.
const MADE_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub struct Boxed {
    /// bubblewrap
    child: Child,
    /// The program itself, as everybody outside of the sandbox knows it.
    pub pid: u32,
    held: OwnedFd,
}

impl Drop for Boxed {
    fn drop(&mut self) {
        // It may have ended already.
        let _ = pidfd_send_signal(&self.held, Signal::KILL);
    }
}

/// What bubblewrap says about the sandbox.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Made {
    child_pid: u32,
}

/// What goes into the sandbox besides the store.
#[derive(Debug, Default)]
pub struct Contents {
    pub arguments: Vec<OsString>,
    pub program: PathBuf,
    pub words: Vec<OsString>,
}

impl Contents {
    pub fn add(&mut self, words: impl IntoIterator<Item = impl Into<OsString>>) -> &mut Self {
        self.arguments.extend(words.into_iter().map(Into::into));
        self
    }
}

impl Boxed {
    /// Starts it, and passes the socket on as number [`SOCKET`]. The program is the first one in its sandbox and has the number 1 there.
    pub async fn start(
        bubblewrap: PathBuf,
        contents: Contents,
        apps: &UnixListener,
    ) -> Result<Boxed> {
        let apps = apps.try_clone()?;
        // In a task of its own: if nobody waits for it any more, it still comes to its end, and what it has started ends then.
        tokio::spawn(start(bubblewrap, contents, apps)).await?
    }

    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.child.wait().await
    }
}

async fn start(bubblewrap: PathBuf, contents: Contents, apps: UnixListener) -> Result<Boxed> {
    let (made, end) = std::io::pipe()?;
    // Not the number that the socket gets.
    let tells = rustix::io::fcntl_dupfd_cloexec(&end, SOCKET + 7)?;
    let filter = rustix::io::fcntl_dupfd_cloexec(filter()?, SOCKET + 7)?;
    let mut command = Command::new(&bubblewrap);
    command
        .env_clear()
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .arg("--as-pid-1")
        .args(["--info-fd", &tells.as_raw_fd().to_string()])
        .args(["--seccomp", &filter.as_raw_fd().to_string()])
        .args(["--ro-bind", "/nix/store", "/nix/store"])
        // It is the same program elsewhere, and lies in /usr there.
        .args(["--ro-bind-try", "/usr", "/usr"])
        .args(["--symlink", "usr/lib64", "/lib64"])
        .args(["--symlink", "usr/bin", "/bin"])
        .args(["--proc", "/proc", "--dev", "/dev"])
        .args(["--tmpfs", "/tmp", "--dir", "/run/user/0"])
        .args(["--setenv", "XDG_RUNTIME_DIR", "/run/user/0"])
        .args(["--setenv", "HOME", "/tmp"])
        .args(&contents.arguments)
        .arg("--")
        .arg(in_store(&contents.program))
        .args(&contents.words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let (tell, rules, socket) = (tells.as_raw_fd(), filter.as_raw_fd(), apps.as_raw_fd());
    // SAFETY: only system calls run between the fork and the program, and they touch no memory.
    unsafe {
        command.pre_exec(move || {
            let open = |number| libc::fcntl(number, libc::F_SETFD, 0);
            let passed = match socket {
                // The same number twice would keep it closed for the program.
                SOCKET => open(SOCKET),
                _ => libc::dup2(socket, SOCKET),
            };
            match passed == -1 || open(tell) == -1 || open(rules) == -1 {
                true => Err(std::io::Error::last_os_error()),
                false => Ok(()),
            }
        });
    }
    let child = command
        .spawn()
        .with_context(|| format!("{} can't be started.", bubblewrap.display()))?;
    // Only bubblewrap has the other end from here on, so what is read below ends as soon as it has said everything, or if it stops.
    drop((command, end, tells));
    let read = tokio::task::spawn_blocking(move || {
        let mut text = String::new();
        File::from(OwnedFd::from(made)).read_to_string(&mut text)?;
        Ok::<_, std::io::Error>(text)
    });
    let text = tokio::time::timeout(MADE_WITHIN, read)
        .await
        .context("Its sandbox isn't ready in time.")???;
    let made: Made =
        serde_json::from_str(&text).context("There is no sandbox for it, so it doesn't start.")?;
    let number = i32::try_from(made.child_pid).ok().and_then(Pid::from_raw);
    let number = number.context("bubblewrap has started nothing.")?;
    Ok(Boxed {
        child,
        pid: made.child_pid,
        held: pidfd_open(number, PidfdFlags::empty())?,
    })
}

/// What the kernel refuses in rooms, for bubblewrap to read.
fn filter() -> std::io::Result<File> {
    let rules = memfd_create("filter", MemfdFlags::CLOEXEC)?;
    let mut rules = File::from(rules);
    rules.write_all(&crate::seccomp::bytes())?;
    rules.rewind()?;
    Ok(rules)
}

/// The same program by a path that leads somewhere in the sandbox: the system has its tools behind links. The last one stays, because a
/// program can go by its own name.
fn in_store(program: &Path) -> PathBuf {
    let folder = program
        .parent()
        .and_then(|folder| folder.canonicalize().ok());
    let Some((folder, name)) = folder.zip(program.file_name()) else {
        return program.into();
    };
    let here = folder.join(name);
    match here.starts_with("/nix/store") || here.starts_with("/usr") {
        true => here,
        // Such as a folder with nothing but links to the programs of the system.
        false => here.canonicalize().unwrap_or(here),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_a_program_is_followed() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        std::fs::create_dir(folder.join("store")).unwrap();
        std::fs::write(folder.join("store/satellite"), "").unwrap();
        std::os::unix::fs::symlink("store/satellite", folder.join("tool")).unwrap();
        assert_eq!(
            in_store(&folder.join("tool")),
            folder.join("store/satellite")
        );
    }

    /// Whether anybody still has the other end of this socket, or listens to it.
    fn listens(path: &Path) -> bool {
        std::os::unix::net::UnixStream::connect(path).is_ok()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_kernel_refuses_it_what_it_refuses_an_app() {
        let folder = tempfile::tempdir().unwrap();
        let apps = UnixListener::bind(folder.path().join("socket")).unwrap();
        let find = |name: &str| {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let found = std::env::split_paths(&path).map(|folder| folder.join(name));
            found.into_iter().find(|path| path.is_file())
        };
        let Some((bubblewrap, sleep)) = find("bwrap").zip(find("sleep")) else {
            return;
        };
        let contents = Contents {
            program: sleep,
            words: vec!["600".into()],
            ..Contents::default()
        };
        let boxed = Boxed::start(bubblewrap, contents, &apps).await.unwrap();
        // The filter comes last, right before the program itself.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let status = std::fs::read_to_string(format!("/proc/{}/status", boxed.pid)).unwrap();
            if status.contains("Seccomp:\t2") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{status}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Nobody who is dropped in the middle of starting leaves a program behind. It would hold the socket that it was given.
    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_stays_whenever_somebody_loses_interest() {
        let find = |name: &str| {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let found = std::env::split_paths(&path).map(|folder| folder.join(name));
            found.into_iter().find(|path| path.is_file())
        };
        let Some((bubblewrap, sleep)) = find("bwrap").zip(find("sleep")) else {
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        for after in [0, 1, 3, 10, 30, 100, 300] {
            let path = folder.path().join(format!("socket-{after}"));
            let apps = UnixListener::bind(&path).unwrap();
            let contents = Contents {
                program: sleep.clone(),
                words: vec!["600".into()],
                ..Contents::default()
            };
            let started = Boxed::start(bubblewrap.clone(), contents, &apps);
            let _ = tokio::time::timeout(Duration::from_millis(after), started).await;
            drop(apps);
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while listens(&path) {
                assert!(std::time::Instant::now() < deadline, "after {after} ms");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
}
