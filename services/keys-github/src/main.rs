//! Between `gh` and GitHub, as a system user of its own: the only part of Doma Keys with a network. `gh` comes to the socket `gh`, and for each
//! request the service of Doma Keys is asked for the token at the socket `github`.
//!
//! **It decides nothing,** and it says who `gh` is only by handing over its process as an open file. What it could do, if somebody took it
//! over, is use a token that the owner has just allowed.
//!
//! systemd starts it with the first `gh`. After ten quiet minutes it ends, and the next `gh` brings it back.

use doma_key_programs::github::{Service, Way, serve};
use doma_keys::door::{self, folder};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// So many requests at the same time. `gh` makes one after the other, and a download takes a while.
const MOST: usize = 64;
const QUIET: Timespec = Timespec {
    tv_sec: 600,
    tv_nsec: 0,
};

fn main() -> io::Result<()> {
    // A token is in here for a moment. No other program of this user may look, not even one that somebody gets to run as it.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    doma_log::start("warn,doma=info");
    let keys = folder()
        .ok_or_else(|| io::Error::other("Doma Keys isn't there"))?
        .join("github");
    let way = Arc::new(way()?);
    let listener = from_systemd()?;
    let at_work = Arc::new(AtomicUsize::new(0));
    loop {
        let mut comes = [PollFd::new(&listener, PollFlags::IN)];
        match poll(&mut comes, Some(&QUIET)) {
            Ok(0) if at_work.load(Ordering::Relaxed) == 0 => return Ok(()),
            Ok(0) | Err(rustix::io::Errno::INTR) => continue,
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        // A crowd that takes every open file ends nothing here.
        let stream = door::next(&listener)?;
        let place = Place::take(&at_work);
        let (keys, way) = (keys.clone(), way.clone());
        door::begin("gh", move || {
            // Beyond the last place, it hangs up at once.
            if place.1 < MOST
                && let Err(error) =
                    Service::at(keys, &stream).and_then(|service| serve(&stream, &way, &service))
            {
                tracing::debug!("a request broke off: {error}");
            }
            drop(place);
        });
    }
}

struct Place(Arc<AtomicUsize>, usize);

impl Place {
    fn take(at_work: &Arc<AtomicUsize>) -> Place {
        let before = at_work.fetch_add(1, Ordering::Relaxed);
        Place(at_work.clone(), before)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Only a build for tests can be sent to a made-up GitHub.
fn way() -> io::Result<Way> {
    if cfg!(debug_assertions)
        && let Some(address) = std::env::var("DOMA_GITHUB")
            .ok()
            .and_then(|it| it.parse().ok())
    {
        return Ok(Way::Test(address));
    }
    Way::internet()
}

fn from_systemd() -> io::Result<UnixListener> {
    let count = std::env::var("LISTEN_FDS").ok();
    if count.as_deref() != Some("1") {
        return Err(io::Error::other("systemd starts it, with its socket"));
    }
    // SAFETY: systemd hands over this one, and nothing else in this program has touched it yet.
    let listener = unsafe { OwnedFd::from_raw_fd(3) };
    rustix::io::fcntl_setfd(&listener, rustix::io::FdFlags::CLOEXEC)?;
    Ok(listener.into())
}
