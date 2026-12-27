//! Tells when something happens in a folder with profiles. The kernel says so, and nothing looks for it.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;
use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Watch(OwnedFd);

impl Watch {
    pub fn new() -> io::Result<Watch> {
        Ok(Watch(inotify::init(
            CreateFlags::NONBLOCK | CreateFlags::CLOEXEC,
        )?))
    }

    /// How many of these places are there. From now on, this knows what happens in them.
    pub fn follow(&self, places: &[PathBuf]) -> usize {
        let what = WatchFlags::CREATE
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::ONLYDIR;
        let followed = |place: &&PathBuf| match inotify::add_watch(&self.0, *place, what) {
            Ok(_) => true,
            Err(Errno::NOENT | Errno::NOTDIR) => false,
            Err(e) => {
                tracing::warn!("new profiles in {} aren't noticed: {e}", place.display());
                false
            }
        };
        places.iter().filter(followed).count()
    }

    /// Waits until something has happened, but no longer than this.
    pub fn something_happens(&self, patience: Duration) -> bool {
        let end = Instant::now() + patience;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let left = Timespec::try_from(left).unwrap_or_default();
            match poll(&mut [PollFd::new(&self.0, PollFlags::IN)], Some(&left)) {
                Ok(0) => return false,
                Ok(_) => break,
                Err(Errno::INTR) => {}
                Err(e) => {
                    tracing::warn!("new profiles aren't noticed: {e}");
                    return false;
                }
            }
        }
        // What it was doesn't matter.
        let mut room = [0; 4096];
        while rustix::io::read(&self.0, &mut room).is_ok_and(|length| length > 0) {}
        true
    }
}
