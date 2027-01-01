//! What a held process wants to start, read from its memory.
//!
//! **This is for the owner's eyes, and no wall.** Another thread of the same app can change the path after it was read here and before
//! the kernel reads it again, and an app can also load a program without `execve`. That gains it nothing: whatever it starts is in the
//! same room, with the same rights. The wall is the room.

use super::listener::Held;
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

const PAGE: u64 = 4096;
/// So often it looks for a program once more.
const AGAIN: usize = 200;
/// A command is for reading, so the rest of a long one is left out.
const MOST_ARGUMENTS: usize = 64;
const LONGEST_ARGUMENT: usize = 1024;

/// What to start, before anybody has looked at the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Absolute, as the caller sees it.
    Path(PathBuf),
    /// Something that the caller has open, below its folder in `/proc`: `fd/3`, `exe`.
    Open(String),
}

/// The file behind it.
#[derive(Debug)]
pub struct Found {
    /// With all links followed, as the room sees it.
    pub real: PathBuf,
    /// The program that reads it, if it is a script.
    pub reader: Option<PathBuf>,
}

impl Target {
    /// Reads the path. Never touches a disk, so it doesn't wait for anybody.
    pub fn read(held: &Held) -> io::Result<Target> {
        let mut folder = None;
        let mut at = held.args[0];
        if held.at {
            folder = Some(held.args[0] as i32).filter(|folder| *folder != libc::AT_FDCWD);
            at = held.args[1];
        }
        let path = text(held.pid, at, libc::PATH_MAX as usize)?;
        let path = PathBuf::from(OsString::from_vec(path));
        if path.as_os_str().is_empty() {
            let empty = held.at && held.args[4] & libc::AT_EMPTY_PATH as u64 != 0;
            return match folder.filter(|_| empty) {
                Some(open) => Ok(Target::Open(format!("fd/{open}"))),
                None => Err(io::Error::from_raw_os_error(libc::ENOENT)),
            };
        }
        // What `self` leads to depends on who looks.
        for own in ["/proc/self", "/proc/thread-self"] {
            if let Ok(rest) = path.strip_prefix(own) {
                let rest = rest.to_string_lossy();
                let open = rest.strip_prefix("fd/");
                let open = open.is_some_and(|open| open.parse::<u32>().is_ok());
                return match open || rest == "exe" {
                    true => Ok(Target::Open(rest.into_owned())),
                    false => Err(io::Error::from_raw_os_error(libc::EACCES)),
                };
            }
        }
        if path.is_absolute() {
            return Ok(Target::Path(path));
        }
        let folder = match folder {
            Some(folder) => format!("fd/{folder}"),
            None => "cwd".into(),
        };
        let folder = std::fs::read_link(format!("/proc/{}/{folder}", held.pid))?;
        Ok(Target::Path(folder.join(path)))
    }

    /// Whether looking for it can never wait for the owner: his folders are behind [`doma_room_files`], and opening something there
    /// can be a question of its own.
    pub fn is_quick(&self) -> bool {
        const QUICK: [&str; 5] = [crate::INSIDE, "/nix/store", "/usr", "/app", "/bin"];
        match self {
            Target::Open(_) => false,
            Target::Path(path) => {
                QUICK.iter().any(|quick| path.starts_with(quick))
                    && !path.components().any(|part| part.as_os_str() == "..")
            }
        }
    }

    /// Follows all links in the room of the caller. The error is the one that the caller would get from the kernel.
    pub fn find(&self, pid: u32) -> io::Result<Found> {
        let file = match self {
            Target::Open(what) => rustix::fs::openat(
                CWD,
                format!("/proc/{pid}/{what}"),
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
            )?,
            Target::Path(path) => {
                let root = root(pid)?;
                let mut again = 0;
                loop {
                    let found = rustix::fs::openat2(
                        &root,
                        path.as_path(),
                        OFlags::PATH | OFlags::CLOEXEC,
                        Mode::empty(),
                        ResolveFlags::IN_ROOT,
                    );
                    match found {
                        // On the way was a `..`, and somewhere on this computer something was moved or mounted meanwhile. The kernel can't
                        // tell then whether it led out of the room. While a lot is built, that happens now and then.
                        Err(Errno::AGAIN) if again < AGAIN => again += 1,
                        found => break found?,
                    }
                }
            }
        };
        let place = format!("/proc/self/fd/{}", file.as_raw_fd());
        let about = std::fs::metadata(&place)?;
        if !about.is_file() || about.mode() & 0o111 == 0 {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        let real = std::fs::read_link(&place)?;
        let real = match real.to_string_lossy().strip_suffix(" (deleted)") {
            Some(real) => real.into(),
            None => real,
        };
        let mut head = [0; 256];
        let head = match std::fs::File::open(&place).and_then(|file| file.read_at(&mut head, 0)) {
            Ok(length) => &head[..length],
            Err(_) => &[],
        };
        Ok(Found {
            real,
            reader: reader(head),
        })
    }
}

/// The folder that a process sees as `/`.
pub fn root(pid: u32) -> io::Result<OwnedFd> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let place = format!("/proc/{pid}/root");
    Ok(rustix::fs::openat(CWD, place, flags, Mode::empty())?)
}

/// The program after `#!`, as the kernel reads it.
fn reader(head: &[u8]) -> Option<PathBuf> {
    let line = head.strip_prefix(b"#!")?;
    let line = line.split(|byte| *byte == b'\n').next()?;
    let mut words = line.split(|byte| matches!(byte, b' ' | b'\t' | 0));
    let program = words.find(|word| !word.is_empty())?;
    Some(OsString::from_vec(program.to_vec()).into())
}

/// The arguments with the name of the program in front. A broken command can be cut short, but if the
/// kernel refuses inspection, don't ask the owner to approve a command that we couldn't see.
pub fn arguments(held: &Held) -> io::Result<Vec<String>> {
    let at = if held.at { held.args[2] } else { held.args[1] };
    let size = if held.short { 4 } else { 8 };
    let mut list = Vec::new();
    for i in 0..MOST_ARGUMENTS as u64 {
        let mut pointer = [0; 8];
        if at == 0 {
            break;
        }
        if let Err(error) = copy(held.pid, at + i * size, &mut pointer[..size as usize]) {
            if error.kind() == io::ErrorKind::PermissionDenied {
                return Err(error);
            }
            break;
        }
        let pointer = u64::from_ne_bytes(pointer);
        if pointer == 0 {
            return Ok(list);
        }
        match text(held.pid, pointer, LONGEST_ARGUMENT) {
            Ok(text) => list.push(String::from_utf8_lossy(&text).into_owned()),
            Err(e) if e.raw_os_error() == Some(libc::ENAMETOOLONG) => list.push("\u{2026}".into()),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Err(error),
            Err(_) => return Ok(list),
        }
    }
    list.push("\u{2026}".into());
    Ok(list)
}

/// A text that ends with a zero.
fn text(pid: u32, at: u64, longest: usize) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    let mut at = at;
    while text.len() < longest {
        // Up to the end of the page: the next one may not be there.
        let mut part = [0; 256];
        let size = (PAGE - at % PAGE).min(part.len() as u64) as usize;
        copy(pid, at, &mut part[..size])?;
        if let Some(end) = part[..size].iter().position(|byte| *byte == 0) {
            text.extend(&part[..end]);
            return Ok(text);
        }
        text.extend(&part[..size]);
        at += size as u64;
    }
    Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG))
}

fn copy(pid: u32, at: u64, to: &mut [u8]) -> io::Result<()> {
    let here = libc::iovec {
        iov_base: to.as_mut_ptr().cast(),
        iov_len: to.len(),
    };
    let there = libc::iovec {
        iov_base: at as usize as *mut libc::c_void,
        iov_len: to.len(),
    };
    // SAFETY: the kernel writes no more than `to` has, and checks every address of the other process.
    let read = unsafe { libc::process_vm_readv(pid as i32, &here, 1, &there, 1, 0) };
    match read {
        read if read == to.len() as isize => Ok(()),
        read if read >= 0 => Err(io::Error::from_raw_os_error(libc::EFAULT)),
        _ => Err(io::Error::last_os_error()),
    }
}

/// When a process began. Together with its number, that is one process and no later one.
pub fn began(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name can have spaces and brackets in it.
    let (_, rest) = stat.rsplit_once(") ")?;
    rest.split(' ').nth(19)?.parse().ok()
}

/// Whether this path is in one of these folders of the store.
pub fn is_in(path: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| path.starts_with(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_of_a_script_names_its_reader() {
        let reader = |head: &str| super::reader(head.as_bytes());
        assert_eq!(reader("#!/bin/sh\nx"), Some("/bin/sh".into()));
        assert_eq!(
            reader("#! /usr/bin/env -S a b"),
            Some("/usr/bin/env".into())
        );
        assert_eq!(reader("#!\n/bin/sh"), None);
        assert_eq!(reader("\u{7f}ELF"), None);
    }

    #[test]
    fn a_process_has_a_beginning() {
        let own = std::process::id();
        assert!(began(own).is_some_and(|began| began > 0));
        assert_eq!(began(own), began(own));
    }
}
