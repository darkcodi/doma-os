//! Between `gh` and GitHub, as a system user of its own: the only part of Doma Keys with a network. `gh` comes to the socket `gh`, and for each
//! request the service of Doma Keys is asked for the token at the socket `github`.
//!
//! **It decides nothing,** and it says who `gh` is only by handing over its process as an open file. What it could do, if somebody took it
//! over, is use a token that the owner has just allowed.
//!
//! systemd starts it with the first `gh`. After ten quiet minutes it ends, and the next `gh` brings it back.

use doma_key_programs::github::{self, Asked, Tokens, Way, command};
use doma_keys::door::{Peer, folder};
use doma_keys::{Client, Refusal, Reply, Request, Secret};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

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
        let (stream, _) = listener.accept()?;
        let place = Place::take(&at_work);
        let (keys, way) = (keys.clone(), way.clone());
        thread::Builder::new().name("gh".into()).spawn(move || {
            // Beyond the last place, it hangs up at once.
            if place.1 < MOST
                && let Err(error) = serve(&stream, &way, keys)
            {
                tracing::debug!("a request broke off: {error}");
            }
            drop(place);
        })?;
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

fn serve(stream: &UnixStream, way: &Way, keys: PathBuf) -> io::Result<()> {
    let peer = Peer::of(stream)?;
    github::serve(stream, way, &Owner { peer, keys })
}

/// Asks the owner about one `gh`, through the service.
struct Owner {
    peer: Peer,
    keys: PathBuf,
}

impl Tokens for Owner {
    fn token(&self, asked: &Asked) -> Result<Secret, String> {
        // Only what it says about itself. Who it really is finds out the guard.
        let words = std::fs::read(format!("/proc/{}/cmdline", self.peer.pid())).unwrap_or_default();
        let words = String::from_utf8_lossy(&words);
        let words: Vec<String> = words
            .split_terminator('\0')
            .take(200)
            .map(Into::into)
            .collect();
        let request = Request::GitHubToken {
            command: command(&words),
            method: asked.method.clone(),
            path: asked.path.clone(),
            query: asked.query.clone(),
        };
        let said = Client::at(&self.keys)
            .and_then(|mut keys| keys.ask_with(&request, &[self.peer.process().as_fd()]));
        match said {
            Ok(Reply::Secret(token)) => Ok(token),
            Ok(_) => Err("Doma Keys gave another kind of answer.".into()),
            Err(Refusal::NoSuchEntry) => Err(
                "Doma Keys has no token for GitHub. “gh auth login” makes one, and “doma keys move gh” puts it there."
                    .into(),
            ),
            Err(Refusal::Locked) => Err(
                "Doma Keys is locked. It opens with the screen, or with “doma keys unlock”.".into(),
            ),
            Err(why) => Err(why.to_string()),
        }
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
