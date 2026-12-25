//! The screens of tasks, for the owner outside (docs/DEVELOPMENT.md, "One session per task"): watch one live, pause it or
//! take it over.
//!
//! A screen that was made in the shell of a task belongs to that shell, and is called `TASK:SCREEN` out here. Whatever is in
//! the folders of a task may come from an agent. So nothing it says about itself is believed, and no link is followed.

use crate::error::{Error, Result};
use crate::paths;
use rustix::fs::{CWD, FileType, Mode, OFlags, ResolveFlags, fstat, openat2};
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// What the task sees as its runtime folder and as its home folder is here.
const SCREENS: &str = "room/runtime/doma-screens";
const FILES: &str = "room/home/.local/state/doma/screens";

/// A socket of a screen in a task. The path is good for as long as this lives.
pub struct Socket(OwnedFd);

impl Socket {
    pub fn path(&self) -> PathBuf {
        format!("/proc/self/fd/{}", self.0.as_raw_fd()).into()
    }
}

/// The two halves of `TASK:SCREEN`, or `None` for any other name.
pub fn split(name: &str) -> Option<(&str, &str)> {
    let plain = |part: &str| {
        let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        !part.is_empty() && part.chars().all(fine)
    };
    name.split_once(':')
        .filter(|(task, screen)| plain(task) && plain(screen))
}

fn folder(task: &str) -> Result<PathBuf> {
    Ok(paths::state()?.join("tasks").join(task))
}

/// Where an agent asks. A whole session has it in the usual place, a compositor alone beside its other files.
pub fn agent(task: &str, screen: &str) -> Result<Socket> {
    socket(task, screen, SCREENS, "run/doma/screen.sock")
        .or_else(|_| socket(task, screen, SCREENS, "screen.sock"))
}

pub fn owner(task: &str, screen: &str) -> Result<Socket> {
    socket(task, screen, SCREENS, "owner.sock")
}

/// Where the pictures come from. In a sandbox, the screen's own runtime folder is among its files.
pub fn watch(task: &str, screen: &str) -> Result<Socket> {
    let name = "run/doma/watch.sock";
    socket(task, screen, FILES, name).or_else(|_| socket(task, screen, SCREENS, name))
}

fn socket(task: &str, screen: &str, below: &str, name: &str) -> Result<Socket> {
    let path = Path::new(below).join(screen).join(name);
    find(&folder(task)?, &path)
        .map(Socket)
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                Error::not_found(format!("There is no screen {screen} in the task {task}."))
            }
            _ => Error::failed(format!(
                "The screen {screen} of the task {task} can't be reached: {error}."
            )),
        })
}

fn find(task: &Path, socket: &Path) -> io::Result<OwnedFd> {
    let folder = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let task = rustix::fs::openat(CWD, task, folder, Mode::empty())?;
    let found = openat2(
        task,
        socket,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?;
    match FileType::from_raw_mode(fstat(&found)?.st_mode) {
        FileType::Socket => Ok(found),
        _ => Err(io::Error::other("there is no socket in its place")),
    }
}

/// Where pictures of it go while somebody watches. The task can't write there, and it goes away with the task.
pub fn pictures(task: &str, screen: &str) -> Result<PathBuf> {
    Ok(folder(task)?.join("watching").join(screen))
}

/// All of them that run, as `doma screen list` shows them.
pub fn screens() -> Vec<Value> {
    let names = |folder: &Path| -> Vec<String> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<_> = entries
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    };
    let Ok(tasks) = paths::state().map(|state| state.join("tasks")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for task in names(&tasks) {
        for screen in names(&tasks.join(&task).join(SCREENS)) {
            let name = format!("{task}:{screen}");
            let answers = split(&name).is_some()
                && agent(&task, &screen)
                    .is_ok_and(|socket| UnixStream::connect(socket.path()).is_ok());
            if answers {
                found.push(json!({"name": name, "task": task, "running": true}));
            }
        }
    }
    found
}
