use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

/// Tells when a file of the look changes. The kernel says so, nothing looks for it: wait until the descriptor can be
/// read, then ask [`Watch::changed`].
#[derive(Debug)]
pub struct Watch {
    kernel: OwnedFd,
}

impl Watch {
    pub fn new(folder: &Path) -> io::Result<Watch> {
        let kernel = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        // Editors write a new file and move it into place, so the folders are watched and not the files.
        let what = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::DELETE
            | WatchFlags::ONLYDIR;
        inotify::add_watch(&kernel, folder, what)?;
        for inside in ["icons/16", "icons/32", "glyphs"] {
            match inotify::add_watch(&kernel, folder.join(inside), what) {
                Ok(_) | Err(Errno::NOENT | Errno::NOTDIR) => {}
                Err(problem) => return Err(problem.into()),
            }
        }
        Ok(Watch { kernel })
    }

    /// Whether the look or one of its drawings changed since the last time. Never waits.
    pub fn changed(&self) -> bool {
        let mut room = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.kernel, &mut room);
        let mut changed = false;
        loop {
            match events.next() {
                Ok(event) => {
                    let name = event.file_name().map(|n| n.to_bytes()).unwrap_or_default();
                    // When too much happens at once, the kernel only says that it lost some of it.
                    changed |= event.events().contains(ReadFlags::QUEUE_OVERFLOW)
                        || name == b"look.toml"
                        || name.ends_with(b".svg");
                }
                Err(Errno::INTR) => {}
                Err(_) => return changed,
            }
        }
    }
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.kernel.as_fd()
    }
}
