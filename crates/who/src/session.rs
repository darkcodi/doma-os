//! Which desktop a window of Doma belongs to, and whether this program can judge others at all.
//!
//! The session manager that the sign-in has started makes all sockets of the desktop, keeps them while the desktop is replaced, and hands them over
//! to the session manager after it, which is the same process. The kernel names that process at the other end of each connection. A program of
//! the owner can put another socket into the same folder, but its own process stands behind that one.
//!
//! **What isn't in such a session may open its windows anywhere:** virtual screens, tests, a window that somebody starts by hand for another
//! desktop, and Try Doma. A click in one of those counts for nobody: [`Chain::part_of_doma`] and [`Chain::service_of_doma`] say no to it.

use crate::{Chain, End, MANAGER, Program, Reader, does_what_others_say, read};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

impl Chain {
    /// Whether this is the session manager that somebody has signed in to. It has no other name or file while that session lasts.
    pub fn is_the_session(&self) -> bool {
        self.end == End::Desktop && self.programs.len() == 1 && self.first().name == MANAGER
    }

    /// Whether this program can only have windows on the desktop of the session: the session itself has started it, or it is a service of Doma, or
    /// nothing but such programs is in between.
    ///
    /// Only what stays the same for as long as this program runs counts here. Its limits and its group can change from outside and back again.
    fn stays_in_the_session(&self) -> bool {
        let Some((first, above)) = self.programs.split_first() else {
            return true;
        };
        let is_own = |program: &Program| program.is_real && program.name != MANAGER;
        let starts_windows =
            |program: &Program| is_own(program) && !does_what_others_say(&program.name);
        match self.end {
            End::Desktop => match above {
                // Whatever file it is, also one of a Doma that isn't installed yet.
                [] | [_] => true,
                [between @ .., _] => is_own(first) && between.iter().all(starts_windows),
            },
            End::Background if !self.below_systemd => false,
            End::Background | End::Unknown => is_own(first) && above.iter().all(starts_windows),
            End::Console | End::Ssh(_) => false,
        }
    }

    /// Whether this is a part or a service in the session of an installed system. Then others can be judged. As above, without what can change.
    fn is_installed(&self) -> bool {
        let is_real = self.programs.iter().all(|program| program.is_real);
        let is_short = match self.end {
            End::Desktop => self.programs.len() <= 2,
            End::Background => self.below_systemd && self.programs.len() == 1,
            _ => false,
        };
        is_real && is_short
    }
}

impl Reader {
    /// The chain of the program that asks, and whether everything in it could be read.
    fn own(&self) -> (Option<Chain>, bool) {
        read::has_missed();
        let own = i32::try_from(std::process::id()).ok();
        let own = own.and_then(|own| self.of_pid(own));
        (own, !read::has_missed())
    }

    /// Whether this program can't tell others from parts of Doma, because it isn't one itself, as on a virtual screen.
    pub(crate) fn knows_nobody(&self) -> bool {
        let (own, is_sure) = self.own();
        is_sure && own.is_none_or(|own| !own.is_installed())
    }

    /// The same for a program that only has to be one of an installed system, however it was started.
    pub(crate) fn is_no_file_of_doma(&self) -> bool {
        let (own, is_sure) = self.own();
        is_sure && own.is_none_or(|own| !own.first().is_real)
    }
}

/// Whether a window of this program may open on the desktop behind these sockets. Whoever is there sees everything in it, and a click in it counts
/// as one of the owner.
pub fn is_own_desktop<'a>(sockets: impl IntoIterator<Item = BorrowedFd<'a>>) -> bool {
    let reader = Reader::default();
    let (own, is_sure) = reader.own();
    let is_free = is_sure && own.is_none_or(|own| !own.stays_in_the_session());
    is_free
        || sockets.into_iter().all(|socket| {
            let maker = other_end(socket).ok();
            let maker = maker.and_then(|maker| reader.of_pidfd(maker.as_fd()));
            maker.is_some_and(|maker| maker.is_the_session())
        })
}

/// The process that has made the socket at the other end, or has connected from there. With a number instead, another process could have that one by
/// now.
pub fn other_end(socket: BorrowedFd<'_>) -> io::Result<OwnedFd> {
    let mut held: libc::c_int = -1;
    let mut size = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: the kernel writes one number, into the place for one.
    let done = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&raw mut held).cast(),
            &raw mut size,
        )
    };
    if done != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the kernel has just made it, for nobody else.
    Ok(unsafe { OwnedFd::from_raw_fd(held) })
}

#[cfg(test)]
#[path = "session/tests.rs"]
mod tests;
