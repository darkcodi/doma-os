//! A service that answers, or that does something wrong instead: `holds FOLDER FILE`. The file has a word for each start, the
//! next one first, and the last one is for all further starts. systemd keeps its group while it is away.
//! `tests/kernel/stops.rs` starts it in the small virtual machine.

use std::io::IoSlice;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::{fs, io, thread};

use doma_fanotify::{Answer, Group, answer_all, mark_all};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::CWD;
use rustix::net::{
    AddressFamily, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix,
    SocketType, sendmsg_addr, socket,
};

/// More descriptors than this one never has, so no opening has a higher number.
const MOST: i32 = 4096;

fn main() -> io::Result<()> {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(folder), Some(words)) = (arguments.next(), arguments.next()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let said = fs::read_to_string(&words)?;
    let (word, rest) = said
        .trim()
        .split_once(' ')
        .unwrap_or((said.trim(), said.trim()));
    fs::write(&words, rest)?;
    if word == "dies-at-start" {
        return Err(io::Error::other("as it was told"));
    }
    if word == "hangs-at-start" {
        never_go_on();
    }

    let stored = std::env::var("LISTEN_FDS").is_ok_and(|count| count != "0");
    let group = if stored {
        // SAFETY: systemd puts the first descriptor there, and nobody else has taken it.
        let group = Group::from_store(unsafe { OwnedFd::from_raw_fd(3) });
        let left = group.answer_what_was_left(MOST, Answer::Refuse);
        eprintln!("holds: answered {left} that were left");
        group
    } else {
        Group::new()?
    };
    let group = Arc::new(group);
    if word == "answers" || word == "is-slow" {
        let limit = Duration::from_millis(500);
        let slow = word == "is-slow";
        answer_all(group.clone(), limit, Answer::Refuse, move |_| {
            if slow {
                never_go_on();
            }
            Answer::Refuse
        })?;
    } else {
        // One thread for everything, without a clock. This is how it shouldn't be.
        let (its, word, file) = (group.clone(), word.to_owned(), folder.join("id"));
        thread::spawn(move || {
            loop {
                _ = poll(&mut [PollFd::new(&*its, PollFlags::IN)], None);
                let Ok(Some(opening)) = its.read_one() else {
                    continue;
                };
                if opening.pid == std::process::id() as i32 {
                    _ = its.answer(opening.number(), Answer::Allow);
                    continue;
                }
                match word.as_str() {
                    "dies" => std::process::abort(),
                    "opens-itself" => _ = fs::read(&file),
                    _ => never_go_on(),
                }
            }
        });
    }
    if !stored {
        mark_all(&group, None, CWD, &folder)?;
        tell("FDSTORE=1\nFDNAME=group\nFDPOLL=0", Some(group.as_fd()))?;
    }
    tell("READY=1", None)?;
    never_go_on()
}

fn never_go_on() -> ! {
    loop {
        thread::park();
    }
}

/// `sd_notify`, with or without a descriptor.
fn tell(what: &str, fd: Option<BorrowedFd>) -> io::Result<()> {
    let Some(place) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    let socket = socket(AddressFamily::UNIX, SocketType::DGRAM, None)?;
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = SendAncillaryBuffer::new(&mut room);
    let fds: Vec<BorrowedFd> = fd.into_iter().collect();
    if !fds.is_empty() {
        more.push(SendAncillaryMessage::ScmRights(&fds));
    }
    let place = SocketAddrUnix::new(Path::new(&place))?;
    sendmsg_addr(
        &socket,
        &place,
        &[IoSlice::new(what.as_bytes())],
        &mut more,
        SendFlags::empty(),
    )?;
    Ok(())
}
