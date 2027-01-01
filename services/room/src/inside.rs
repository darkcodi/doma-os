//! The first program inside of a room. It starts the app and whatever is asked for later, takes care of everything that they leave
//! behind, and says how they ended. When it ends, the kernel ends everything else in the room.
//!
//! It has no rights that the app doesn't have. An app could take it over, and would only cut itself off with that: whoever listens
//! outside believes nothing from here but how the room's own programs ended.

use crate::lines::{self, Lines};
use rustix::event::{PollFd, PollFlags};
use rustix::process::{Pid, Resource, Rlimit, Signal, WaitOptions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "do")]
pub enum ToRoom {
    Start(Start),
    /// Asks all programs that were started to end.
    Terminate,
}

/// A program for the room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Start {
    pub id: u64,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// All of it. Nothing comes from this program.
    pub environment: BTreeMap<String, OsString>,
    /// Home, if this one isn't in the room.
    pub folder: PathBuf,
    /// How many files it may have open, unless it asks for more.
    pub files: Option<u64>,
    /// The app can reach the owner's Secret Service, so tell Electron to use it.
    #[serde(default)]
    pub keeps_passwords: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "is")]
pub enum FromRoom {
    /// The room is complete.
    Ready,
    Started {
        id: u64,
    },
    Failed {
        id: u64,
        why: String,
    },
    Ended {
        id: u64,
        /// As a shell says it: 128 and the signal, if it was one.
        code: i32,
    },
    /// Nobody else is in the room any more.
    Empty,
    /// Something ended that was left behind by another program, and others are still there.
    Fewer,
}

pub fn main() -> i32 {
    // SAFETY: whoever starts this has put a socket there, and nobody else in here knows the number.
    let socket = unsafe { UnixStream::from_raw_fd(crate::stage::INSIDE) };
    match go(&socket) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("The room ends: {why}");
            1
        }
    }
}

fn go(socket: &UnixStream) -> io::Result<()> {
    crate::stage::close_on_exec(crate::stage::INSIDE, true)?;
    let ended = child_signals()?;
    let mut incoming = Lines::default();
    let mut running: HashMap<Pid, u64> = HashMap::new();
    lines::send(socket, &FromRoom::Ready)?;
    loop {
        let mut both = [
            PollFd::new(socket, PollFlags::IN),
            PollFd::new(&ended, PollFlags::IN),
        ];
        match rustix::event::poll(&mut both, None) {
            Err(rustix::io::Errno::INTR) => continue,
            other => other?,
        };
        let [asked, someone_ended] = both.map(|one| !one.revents().is_empty());
        if someone_ended {
            let _ = rustix::io::read(&ended, &mut [0; 128]);
            collect(socket, &mut running)?;
        }
        if asked {
            if !incoming.read(socket)? {
                return Ok(());
            }
            while let Some(what) = incoming.take() {
                match what? {
                    ToRoom::Start(wanted) => start(socket, wanted, &mut running)?,
                    ToRoom::Terminate => {
                        for pid in running.keys() {
                            let _ = rustix::process::kill_process(*pid, Signal::TERM);
                        }
                    }
                }
            }
        }
    }
}

fn prepare(wanted: &mut Start) {
    if wanted.keeps_passwords {
        let path = wanted.environment.get("PATH").map(OsString::as_os_str);
        doma_who::electron::keep_passwords(&wanted.program, &mut wanted.arguments, path);
    }
}

fn start(
    socket: &UnixStream,
    mut wanted: Start,
    running: &mut HashMap<Pid, u64>,
) -> io::Result<()> {
    prepare(&mut wanted);
    let id = wanted.id;
    let mut command = Command::new(&wanted.program);
    command
        .args(&wanted.arguments)
        .env_clear()
        .envs(&wanted.environment)
        .stdin(Stdio::null());
    let home = wanted.environment.get("HOME").map(PathBuf::from);
    let folders = [Some(wanted.folder), home].into_iter().flatten();
    command.current_dir(
        folders
            .into_iter()
            .find(|folder| folder.is_dir())
            .unwrap_or("/".into()),
    );
    if let Some(files) = wanted.files {
        // SAFETY: only system calls.
        unsafe {
            command.pre_exec(move || {
                let mut limit = rustix::process::getrlimit(Resource::Nofile);
                limit.current = Some(limit.maximum.map_or(files, |most| most.min(files)));
                let Rlimit { current, maximum } = limit;
                Ok(rustix::process::setrlimit(
                    Resource::Nofile,
                    Rlimit { current, maximum },
                )?)
            });
        }
    }
    match command.spawn() {
        Ok(child) => {
            if let Some(pid) = Pid::from_raw(child.id() as i32) {
                running.insert(pid, id);
            }
            lines::send(socket, &FromRoom::Started { id })
        }
        Err(why) => {
            let why = why.to_string();
            lines::send(socket, &FromRoom::Failed { id, why })
        }
    }
}

/// Whoever has ended: programs from [`start`], and those that others have left behind, which are ours then.
fn collect(socket: &UnixStream, running: &mut HashMap<Pid, u64>) -> io::Result<()> {
    let mut others = false;
    loop {
        match rustix::process::wait(WaitOptions::NOHANG) {
            Ok(Some((pid, status))) => {
                let code = status.exit_status();
                let code = code
                    .or_else(|| Some(128 + status.terminating_signal()?))
                    .unwrap_or(1);
                match running.remove(&pid) {
                    Some(id) => lines::send(socket, &FromRoom::Ended { id, code })?,
                    None => others = true,
                }
            }
            Err(rustix::io::Errno::INTR) => {}
            Ok(None) => {
                if others {
                    lines::send(socket, &FromRoom::Fewer)?;
                }
                return Ok(());
            }
            // Nobody is left to wait for.
            Err(_) => return lines::send(socket, &FromRoom::Empty),
        }
    }
}

/// A descriptor that can be read when a child has ended. The signal itself does nothing any more, and children start without that.
fn child_signals() -> io::Result<OwnedFd> {
    // SAFETY: the set is filled before it is used, and the descriptor is new and belongs to nobody else.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGCHLD);
        if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        match libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) {
            -1 => Err(io::Error::last_os_error()),
            number => Ok(OwnedFd::from_raw_fd(number)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn electron_gets_password_store_only_when_it_can_reach_secret_service() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("usr/lib/claude-desktop/resources")).unwrap();
        fs::create_dir_all(root.join("usr/bin")).unwrap();
        fs::write(
            root.join("usr/lib/claude-desktop/chrome_100_percent.pak"),
            "",
        )
        .unwrap();
        fs::write(root.join("usr/lib/claude-desktop/resources/app.asar"), "").unwrap();
        fs::write(root.join("usr/lib/claude-desktop/claude-desktop"), "").unwrap();
        let link = root.join("usr/bin/claude-desktop");
        symlink("../lib/claude-desktop/claude-desktop", &link).unwrap();

        let make = |keeps_passwords| Start {
            id: 0,
            program: PathBuf::from("/usr/bin/env"),
            arguments: vec![
                OsString::from("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu"),
                link.as_os_str().to_owned(),
                OsString::from("claude://auth"),
            ],
            environment: BTreeMap::new(),
            folder: PathBuf::from("/"),
            files: None,
            keeps_passwords,
        };

        let mut isolated = make(false);
        prepare(&mut isolated);
        assert_eq!(
            isolated.arguments,
            [
                OsString::from("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu"),
                link.as_os_str().to_owned(),
                OsString::from("claude://auth"),
            ]
        );

        let mut everything = make(true);
        prepare(&mut everything);
        assert_eq!(
            everything.arguments,
            [
                OsString::from("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu"),
                link.as_os_str().to_owned(),
                OsString::from(doma_who::electron::KEEPS_PASSWORDS),
                OsString::from("claude://auth"),
            ]
        );
    }
}
