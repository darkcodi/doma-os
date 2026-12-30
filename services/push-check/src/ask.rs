//! Asks the owner in a window of `doma-question`.

use crate::look::Key;
use crate::words::{Said, Why};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{
    Pid, PidfdFlags, Signal, getppid, pidfd_open, set_parent_process_death_signal,
};
use rustix::time::Timespec;
use serde::Deserialize;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// After that, nobody is there.
const PATIENCE: Timespec = Timespec {
    tv_sec: 30 * 60,
    tv_nsec: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Stop,
    Push,
    /// Nobody has answered.
    Nobody(Why),
}

#[derive(Deserialize)]
struct Line {
    answer: String,
    /// The one that is chosen in the list.
    #[serde(default)]
    key: usize,
}

/// Something that ends with the program that has started this one. Then the window closes, because nobody waits for the answer.
pub fn parent() -> Option<OwnedFd> {
    pidfd_open(getppid()?, PidfdFlags::empty()).ok()
}

/// Somebody who has signed in over the network sees no window of this computer.
fn has_desktop() -> bool {
    let is_set = |name: &str| env::var_os(name).is_some_and(|value| !value.is_empty());
    let has_socket = || {
        env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|folder| Path::new(&folder).join("doma/wayland-shell").exists())
    };
    !is_set("SSH_CONNECTION") && (is_set("WAYLAND_DISPLAY") || has_socket())
}

pub fn ask(said: &Said<'_>, gone: Option<OwnedFd>) -> Answer {
    if !has_desktop() {
        return Answer::Nobody(Why::NoDesktop);
    }
    match window(said, gone) {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!("no window can ask: {error}");
            Answer::Nobody(Why::NoWindow)
        }
    }
}

fn beside(name: &str) -> io::Result<PathBuf> {
    Ok(doma_beside::program()?.with_file_name(name))
}

fn window(said: &Said<'_>, gone: Option<OwnedFd>) -> io::Result<Answer> {
    let mut command = Command::new(beside("doma-question")?);
    command
        .arg("push")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let own = rustix::process::getpid();
    // SAFETY: both are single calls to the kernel, which are fine between fork and exec.
    unsafe {
        command.pre_exec(move || {
            // However this program ends, the window goes with it.
            set_parent_process_death_signal(Some(Signal::TERM))?;
            // It may have ended before that.
            if getppid() != Some(own) {
                Err(io::Error::other("nobody asks any more"))
            } else {
                Ok(())
            }
        });
    }
    let mut child = command.spawn()?;
    let mut input = child.stdin.take().expect("it was asked for");
    // It ends with an error if it can't read the question, and then there is no answer.
    let _ = writeln!(input, "{}", said.question());
    drop(input);
    let mut lines = BufReader::new(child.stdout.take().expect("it was asked for"));
    let answer = loop {
        let mut both = vec![PollFd::new(lines.get_ref(), PollFlags::IN)];
        both.extend(gone.as_ref().map(|gone| PollFd::new(gone, PollFlags::IN)));
        match poll(&mut both, Some(&PATIENCE)) {
            Ok(0) => break Answer::Nobody(Why::Silence),
            Ok(_) if both.get(1).is_some_and(|gone| !gone.revents().is_empty()) => {
                break Answer::Nobody(Why::Silence);
            }
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
        let mut line = String::new();
        // One answer is one line, written at once.
        if lines.read_line(&mut line)? == 0 {
            break Answer::Nobody(Why::NoWindow);
        }
        let Ok(line) = serde_json::from_str::<Line>(&line) else {
            break Answer::Nobody(Why::NoWindow);
        };
        match line.answer.as_str() {
            "push" => break Answer::Push,
            // The window stays.
            "show" => {
                if let Some(key) = said.keys.get(line.key)
                    && let Err(error) = show(said, key)
                {
                    tracing::warn!("the line can't be shown: {error}");
                }
            }
            _ => break Answer::Stop,
        }
    };
    // This program's own child. It has ended already if it has said the last word.
    let _ = child.kill();
    child.wait()?;
    Ok(answer)
}

/// Opens the line in Notepad: in the project's own file if the key is still in there, or else in a copy of what the commit has.
fn show(said: &Said<'_>, key: &Key) -> io::Result<()> {
    let at = &key.places[0];
    let relative = Path::new(std::ffi::OsStr::from_bytes(&at.path));
    let top = said
        .git
        .line(&["rev-parse", "--show-toplevel"])
        .map(PathBuf::from);
    let here = top
        .map(|top| top.join(relative))
        .filter(|file| fs::metadata(file).is_ok_and(|file| file.is_file()));
    let line_of = |text: &[u8]| {
        let at = text
            .windows(key.value().len())
            .position(|part| part == key.value())?;
        Some(1 + text[..at].iter().filter(|b| **b == b'\n').count())
    };
    let now = here.and_then(|file| Some((line_of(&fs::read(&file).ok()?)?, file)));
    let (line, file) = match now {
        Some(found) => found,
        None => (at.line, copy(said, &at.commit, &at.path)?),
    };
    let mut notepad = Command::new(beside("doma-notepad")?);
    notepad.arg(format!("--line={line}")).arg(file);
    // It stays when this program has ended.
    notepad
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    notepad.spawn().map(drop)
}

/// The file as a commit has it. It is in the memory of this session, which nobody else can read, and gone after it.
fn copy(said: &Said<'_>, commit: &str, path: &[u8]) -> io::Result<PathBuf> {
    let missing = || io::Error::other("there is no folder for it");
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(missing)?;
    let folder = runtime
        .join("doma/commits")
        .join(&commit[..commit.len().min(12)]);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    let mut name = format!("{commit}:").into_bytes();
    name.extend_from_slice(path);
    let content = said
        .git
        .call(&["cat-file", "blob"])
        .arg(std::ffi::OsStr::from_bytes(&name))
        .output()?
        .stdout;
    let last = Path::new(std::ffi::OsStr::from_bytes(path))
        .file_name()
        .ok_or_else(missing)?;
    let file = folder.join(last);
    let _ = fs::remove_file(&file);
    fs::write(&file, content)?;
    // Changing the copy would change nothing.
    fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o400))?;
    Ok(file)
}

/// The words that a program was started with, or none if it is gone.
pub fn words_of(pid: Pid) -> Vec<Vec<u8>> {
    let words = fs::read(format!("/proc/{}/cmdline", pid.as_raw_nonzero())).unwrap_or_default();
    words.split(|b| *b == 0).map(<[u8]>::to_vec).collect()
}
