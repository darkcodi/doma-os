//! Which desktop a window of Doma belongs to, and whether this program can judge others at all.
//!
//! The session manager that the sign-in has started makes all sockets of the desktop, keeps them while the desktop is replaced, and hands them over
//! to the session manager after it, which is the same process. The kernel names that process at the other end of each connection. A program of
//! the owner can put another socket into the same folder, but its own process stands behind that one.
//!
//! **What isn't in such a session may open its windows anywhere:** virtual screens, tests, a window that somebody starts by hand for another
//! desktop, and Try Doma. A click in one of those counts for nobody: [`Chain::part_of_doma`] and [`Chain::service_of_doma`] say no to it.
//!
//! **And that is for good.** Whoever has started a program can end, and then the kernel gives it to the systemd of the owner, where it looks like
//! a service. So a program that finds itself outside takes a little of a limit away from itself first ([`crate::OUTSIDE`]), which nobody but root can
//! give back. Other programs of the owner can do that to a real service, too. Then nobody believes that one until it starts anew.

use crate::{Chain, End, MANAGER, OUTSIDE, Program, Reader, does_what_others_say, read};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

/// Whoever has started this program can end while this looks. More than a few of them don't at once.
const ATTEMPTS: usize = 100;

impl Chain {
    /// Whether this is the session manager that somebody has signed in to. It has no other name or file while that session lasts.
    pub fn is_the_session(&self) -> bool {
        self.end == End::Desktop && self.programs.len() == 1 && self.first().name == MANAGER
    }

    /// Whether this program can only have windows on the desktop of the session: the session itself has started it, or it is a service of Doma, or
    /// nothing but such programs is in between.
    ///
    /// Its limits and its group don't count here, because they can change from outside. Whoever has started it can end, so this has to be asked
    /// right after its start, and a no has to stay.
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

    /// The name of its unit, if this would be a service of Doma but for what other programs can do to one that runs. For the log.
    pub fn is_no_service_any_more(&self) -> Option<&str> {
        let program = self.first();
        let is_one = self.is_installed()
            && self.below_systemd
            && !program.is_untouched()
            && program.unit == format!("{}.service", program.name);
        is_one.then_some(program.unit.as_str())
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
        let Ok(own) = i32::try_from(std::process::id()) else {
            return (None, false);
        };
        for _ in 0..ATTEMPTS {
            read::has_missed();
            let chain = self.of_pid(own);
            // Without a word about this very process, there is no `/proc` to ask. Otherwise a program further up has just ended.
            let is_over = chain.is_some() || self.stat(own).is_none();
            let is_sure = !read::has_missed();
            if is_over || !is_sure {
                return (chain, is_sure);
            }
        }
        (None, false)
    }

    /// Whether this program is outside of every session. From then on, it stays there.
    fn is_outside(&self) -> bool {
        let (own, is_sure) = self.own();
        is_sure && own.is_none_or(|own| !own.stays_in_the_session()) && stays_outside()
    }

    /// Whether this program can't tell others from parts of Doma, because it isn't one itself, as on a virtual screen. It has believed everybody
    /// then, so nobody believes it later.
    pub(crate) fn knows_nobody(&self) -> bool {
        let (own, is_sure) = self.own();
        is_sure && own.is_none_or(|own| !own.is_installed()) && stays_outside()
    }

    /// The same for a program that only has to be one of an installed system, however it was started.
    pub(crate) fn is_no_file_of_doma(&self) -> bool {
        let (own, is_sure) = self.own();
        is_sure && own.is_none_or(|own| !own.first().is_real)
    }
}

/// Marks this process for good as one that has started outside of the session. False if that isn't possible, and then it may do nothing that needs it.
fn stays_outside() -> bool {
    let limit = getrlimit(Resource::Msgqueue);
    let lower = |now: Option<u64>| Some(now.map_or(OUTSIDE, |now| now.min(OUTSIDE)));
    let lower = Rlimit {
        current: lower(limit.current),
        maximum: lower(limit.maximum),
    };
    let is_set = lower == limit || setrlimit(Resource::Msgqueue, lower).is_ok();
    let now = getrlimit(Resource::Msgqueue).maximum;
    is_set && now.is_some_and(|now| now <= OUTSIDE)
}

/// For a service of Doma that others believe: the first thing in its `main`, before it hears from anybody. If it has started outside of the session,
/// nobody ever believes it. A program with a window needs no call, because [`is_own_desktop`] does the same.
pub fn settle() {
    Reader::default().is_outside();
}

/// Whether a window of this program may open on the desktop behind these sockets. Whoever is there sees everything in it, and a click in it counts
/// as one of the owner.
pub fn is_own_desktop<'a>(sockets: impl IntoIterator<Item = BorrowedFd<'a>>) -> bool {
    let reader = Reader::default();
    reader.is_outside()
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
