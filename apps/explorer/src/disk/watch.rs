//! Says when something in a folder changes. The kernel tells, so nothing is ever looked at twice for nothing.
//!
//! One thread sleeps until the kernel or a caller wakes it. It ends together with its [`Watcher`].

use super::{Trouble, is_unfinished};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::inotify::{self, ReadFlags, WatchFlags};
use rustix::io::Errno;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long to wait for more of the same before telling. A build can write thousands of files in a second.
const CALM: Duration = Duration::from_millis(60);
/// How long a folder that never comes to rest goes untold.
const LONGEST: Duration = Duration::from_millis(400);

/// What a folder window shows about each file: its name, size and time.
const WHOLE: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::MODIFY)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR)
    .union(WatchFlags::EXCL_UNLINK);
/// What the count of a folder's contents depends on.
const COUNT: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::ONLYDIR)
    .union(WatchFlags::EXCL_UNLINK);

/// How closely to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Closeness {
    /// Everything a window shows.
    Whole,
    /// Only what comes and goes, because just the number of files is shown.
    Count,
}

/// Something is different in these folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub whole: BTreeSet<PathBuf>,
    /// Watched for their count.
    pub count: BTreeSet<PathBuf>,
}

pub struct Watcher {
    shared: Arc<Shared>,
}

struct Shared {
    kernel: OwnedFd,
    wake: OwnedFd,
    watched: Mutex<Watched>,
}

#[derive(Default)]
struct Watched {
    /// The kernel gives the same number to the same folder, whichever path leads there.
    by_number: HashMap<i32, Vec<(PathBuf, Closeness)>>,
    ended: bool,
}

impl Shared {
    fn watched(&self) -> MutexGuard<'_, Watched> {
        self.watched.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Watcher {
    /// `tell` is called on a thread of the watcher.
    pub fn new(tell: impl Fn(Changes) + Send + 'static) -> Result<Self, Trouble> {
        let shared = Arc::new(Shared {
            kernel: inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?,
            wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            watched: Mutex::default(),
        });
        let own = shared.clone();
        std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || listen(&own, &tell))
            .map_err(Trouble::from)?;
        Ok(Watcher { shared })
    }

    /// Watches exactly these folders from now on. A folder that was replaced by another one at the same path, such as one
    /// that is kept since a moment ago, is found anew.
    pub fn set(&self, folders: &[(PathBuf, Closeness)]) {
        let kernel = &self.shared.kernel;
        let mut watched = self.shared.watched();
        let mut by_number: HashMap<i32, Vec<(PathBuf, Closeness)>> = HashMap::new();
        // The closer look first: a second watch on the same folder would replace the first one's flags.
        for wanted in [Closeness::Whole, Closeness::Count] {
            for (path, closeness) in folders.iter().filter(|(_, c)| *c == wanted) {
                let flags = match closeness {
                    Closeness::Whole => WHOLE,
                    Closeness::Count => COUNT,
                };
                // A folder that can't be watched is still shown. It changes when its window opens again.
                let Ok(number) = inotify::add_watch(kernel, path, flags | WatchFlags::MASK_ADD)
                else {
                    continue;
                };
                by_number
                    .entry(number)
                    .or_default()
                    .push((path.clone(), *closeness));
            }
        }
        for number in watched.by_number.keys() {
            if !by_number.contains_key(number) {
                let _ = inotify::remove_watch(kernel, *number);
            }
        }
        watched.by_number = by_number;
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.shared.watched().ended = true;
        let _ = rustix::io::write(&self.shared.wake, &1u64.to_ne_bytes());
    }
}

fn listen(shared: &Shared, tell: &dyn Fn(Changes)) {
    let mut buffer = [MaybeUninit::uninit(); 16 << 10];
    loop {
        // Sleeps without a limit: nothing wakes this thread but a change.
        if !wait(shared, None) || shared.watched().ended {
            return;
        }
        let first = Instant::now();
        let mut changes = Changes::default();
        loop {
            if !gather(shared, &mut buffer, &mut changes) {
                return;
            }
            let rest = LONGEST.saturating_sub(first.elapsed()).min(CALM);
            if rest.is_zero() || !wait(shared, Some(rest)) || shared.watched().ended {
                break;
            }
        }
        if shared.watched().ended {
            return;
        }
        if changes != Changes::default() {
            tell(changes);
        }
    }
}

/// Waits for the kernel or for the end. `false` if nothing came in time.
fn wait(shared: &Shared, most: Option<Duration>) -> bool {
    loop {
        let mut fds = [
            PollFd::from_borrowed_fd(shared.kernel.as_fd(), PollFlags::IN),
            PollFd::from_borrowed_fd(shared.wake.as_fd(), PollFlags::IN),
        ];
        let most = most.and_then(|most| Timespec::try_from(most).ok());
        match poll(&mut fds, most.as_ref()) {
            Ok(count) => return count > 0,
            Err(Errno::INTR) => {}
            Err(e) => {
                tracing::warn!("Changes in folders don't show any more: {e}");
                return false;
            }
        }
    }
}

/// Takes everything the kernel has to say.
fn gather(shared: &Shared, buffer: &mut [MaybeUninit<u8>], changes: &mut Changes) -> bool {
    let mut reader = inotify::Reader::new(&shared.kernel, buffer);
    loop {
        let event = match reader.next() {
            Ok(event) => event,
            Err(Errno::AGAIN) => return true,
            Err(Errno::INTR) => continue,
            Err(e) => {
                tracing::warn!("Changes in folders don't show any more: {e}");
                return false;
            }
        };
        let watched = shared.watched();
        if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
            // Too much at once, and some of it is lost. So everything may have changed.
            for (path, closeness) in watched.by_number.values().flatten() {
                changes.note(path, *closeness);
            }
            continue;
        }
        let name = event
            .file_name()
            .map(|name| OsStr::from_bytes(name.to_bytes()));
        if name.is_some_and(is_unfinished) || event.events().contains(ReadFlags::IGNORED) {
            continue;
        }
        let comes_or_goes =
            ReadFlags::CREATE | ReadFlags::DELETE | ReadFlags::MOVED_FROM | ReadFlags::MOVED_TO;
        for (path, closeness) in watched.by_number.get(&event.wd()).into_iter().flatten() {
            if *closeness == Closeness::Whole || event.events().intersects(comes_or_goes) {
                changes.note(path, *closeness);
            }
        }
    }
}

impl Changes {
    fn note(&mut self, path: &Path, closeness: Closeness) {
        let set = match closeness {
            Closeness::Whole => &mut self.whole,
            Closeness::Count => &mut self.count,
        };
        if !set.contains(path) {
            set.insert(path.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc;

    const SOON: Duration = Duration::from_secs(10);

    fn watcher() -> (Watcher, mpsc::Receiver<Changes>) {
        let (tell, heard) = mpsc::channel();
        let tell = Mutex::new(tell);
        let watcher = Watcher::new(move |changes| {
            let _ = tell.lock().unwrap().send(changes);
        });
        (watcher.unwrap(), heard)
    }

    #[test]
    fn hears_what_changes_and_counts_what_comes_and_goes() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner");
        fs::create_dir(&inner).unwrap();
        fs::write(inner.join("old"), "").unwrap();
        let (watcher, heard) = watcher();
        watcher.set(&[
            (dir.path().to_owned(), Closeness::Whole),
            (inner.clone(), Closeness::Count),
        ]);
        fs::write(dir.path().join("a"), "x").unwrap();
        let changes = heard.recv_timeout(SOON).unwrap();
        assert!(changes.whole.contains(dir.path()) && changes.count.is_empty());
        // Writing to a file changes no count. A new file does.
        fs::write(inner.join("old"), "more").unwrap();
        fs::write(inner.join("new"), "").unwrap();
        let changes = heard.recv_timeout(SOON).unwrap();
        assert!(changes.count.contains(&inner));
    }

    #[test]
    fn a_folder_replaced_at_the_same_path_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let (watcher, heard) = watcher();
        let wanted = [(folder.clone(), Closeness::Whole)];
        watcher.set(&wanted);
        fs::rename(&folder, dir.path().join("old")).unwrap();
        heard.recv_timeout(SOON).unwrap();
        fs::create_dir(&folder).unwrap();
        watcher.set(&wanted);
        fs::write(folder.join("a"), "").unwrap();
        assert!(heard.recv_timeout(SOON).unwrap().whole.contains(&folder));
    }

    #[test]
    fn half_finished_copies_are_nobodys_business() {
        let dir = tempfile::tempdir().unwrap();
        let (watcher, heard) = watcher();
        watcher.set(&[(dir.path().to_owned(), Closeness::Whole)]);
        let hidden = dir.path().join(format!("{}1", super::super::UNFINISHED));
        fs::write(&hidden, "x").unwrap();
        fs::rename(&hidden, dir.path().join("done")).unwrap();
        let changes = heard.recv_timeout(SOON).unwrap();
        assert_eq!(changes.whole.len(), 1);
        drop(watcher);
        // The thread has ended, and its sender with it.
        assert!(matches!(
            heard.recv_timeout(SOON),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
