//! Which program is behind an opening.
//!
//! The name of a program is worth nothing here. In a room of its own, which everybody may make, a program can put its file in
//! the place of any other, and `/proc/PID/exe` then shows the name of that one. So a program is known by its file. In such a
//! room a program may even say that it runs another file than it does, so whoever is in one counts as nobody.

use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{AtFlags, CWD, StatxFlags, statx};

use crate::Opening;

/// A file, whatever its name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Identity {
    device: (u32, u32),
    number: u64,
}

impl Identity {
    /// Follows links. This asks no other program, also if the file is in a file system that one makes up.
    pub fn of(file: &Path) -> io::Result<Identity> {
        let what = statx(CWD, file, AtFlags::STATX_DONT_SYNC, StatxFlags::INO)?;
        Ok(Identity {
            device: (what.stx_dev_major, what.stx_dev_minor),
            number: what.stx_ino,
        })
    }
}

/// Who runs it, as the kernel says it about a process that is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person {
    pub real: u32,
    pub effective: u32,
    pub saved: u32,
    pub parent: u32,
}

impl Person {
    /// `sshd` takes the owner's place while it reads their files, but could go back.
    pub fn is_root(&self) -> bool {
        self.real == 0 || self.effective == 0 || self.saved == 0
    }
}

/// `struct pidfd_info` as Linux 6.13 brought it.
#[repr(C)]
#[derive(Default)]
struct Info {
    mask: u64,
    group: u64,
    /// The process, all of its threads as one, and its parent. Then the people and their groups: real, effective, saved, and
    /// the one for files. At last how it ended.
    numbers: [u32; 12],
}

impl Opening {
    /// Its program, or an error if it has gone or isn't in the same place as this service.
    pub fn program(&self) -> io::Result<Identity> {
        let place = |who: &str| fs::metadata(format!("/proc/{who}/ns/user")).map(|it| it.ino());
        if place(&self.pid.to_string())? != place("self")? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "it is in a room",
            ));
        }
        let program = Identity::of(Path::new(&format!("/proc/{}/exe", self.pid)))?;
        // Only now is it sure that all of this was about the same process, and not about the next one with that number.
        self.person()?;
        Ok(program)
    }

    pub fn person(&self) -> io::Result<Person> {
        let process: &OwnedFd = self.process.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let mut info = Info {
            mask: 0b11,
            ..Info::default()
        };
        const GET_INFO: libc::c_ulong = 0xC040_FF0B;
        // SAFETY: The number says how large the place is, and the kernel fills no more than that.
        let done = unsafe { libc::ioctl(process.as_raw_fd(), GET_INFO, &mut info) };
        if done != 0 {
            return Err(io::Error::last_os_error());
        }
        let [_, _, parent, real, _, effective, _, saved, ..] = info.numbers;
        Ok(Person {
            real,
            effective,
            saved,
            parent,
        })
    }
}

/// Why a program does what somebody else wants, although it is the right one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenOver {
    /// Another program controls it, as a debugger does.
    Controlled,
    /// It runs code from a file that somebody other than root can change.
    Code(std::path::PathBuf),
    /// It runs code that is in no file. Browsers do that by themselves, for the scripts of pages.
    MadeUp,
}

impl Opening {
    /// Looks for the usual ways to get into somebody else's program. It doesn't find all of them: whoever starts a program can
    /// change it and leave again before it opens anything.
    pub fn taken_over(&self) -> io::Result<Option<TakenOver>> {
        let status = fs::read_to_string(format!("/proc/{}/status", self.pid))?;
        let controls = status
            .lines()
            .find_map(|line| line.strip_prefix("TracerPid:"));
        if controls.is_none_or(|who| who.trim() != "0") {
            return Ok(Some(TakenOver::Controlled));
        }
        let mut found = None;
        for line in fs::read_to_string(format!("/proc/{}/maps", self.pid))?.lines() {
            let mut words = line.split_ascii_whitespace();
            let (Some(range), Some(rights)) = (words.next(), words.next()) else {
                continue;
            };
            if !rights.contains('x') {
                continue;
            }
            match words.nth(2) {
                Some("0") if words.next().is_some_and(|name| name.starts_with("[v")) => {}
                Some("0") => found = Some(TakenOver::MadeUp),
                _ => {
                    let file = format!("/proc/{}/map_files/{range}", self.pid);
                    let asked = StatxFlags::UID | StatxFlags::MODE;
                    let what = statx(CWD, &file, AtFlags::STATX_DONT_SYNC, asked)?;
                    if what.stx_uid != 0 || what.stx_mode & 0o022 != 0 {
                        let name = fs::read_link(&file).unwrap_or_default();
                        return Ok(Some(TakenOver::Code(name)));
                    }
                }
            }
        }
        self.person()?;
        Ok(found)
    }
}

#[test]
fn it_is_as_large_as_the_kernel_expects() {
    assert_eq!(size_of::<Info>(), 64);
}
