//! Hears when the installed apps change, or the lists that say which app opens what.
//!
//! On NixOS that is a link: a new system is put in place by pointing `/run/current-system` elsewhere, so the links on the way are
//! watched, too. Only they are, and not the folders they are in: others write into `/run`, `/etc` and the home folder all day long.

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::inotify::{self, CreateFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Installing an app writes many files. This long without a change is the end of it.
const QUIET: i64 = 300_000_000;
/// What can happen to a file in a folder.
const CHANGES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CLOSE_WRITE);

/// What to listen to.
#[derive(Debug, Clone, Default)]
pub struct Followed {
    /// Folders in which everything counts, such as `applications`.
    pub folders: Vec<PathBuf>,
    /// Single files. Their folders have to be there.
    pub files: Vec<PathBuf>,
}

/// Follows all of it for as long as it exists.
#[derive(Debug)]
pub struct Follow {
    end: Arc<OwnedFd>,
}

impl Follow {
    /// Calls `look` once at first, and again after every change, on a thread of its own.
    pub fn start(
        followed: Followed,
        mut look: impl FnMut() + Send + 'static,
    ) -> io::Result<Follow> {
        let end = Arc::new(eventfd(0, EventfdFlags::CLOEXEC)?);
        let ended = Arc::clone(&end);
        std::thread::Builder::new()
            .name("apps".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                loop {
                    // Watch first and read then, so that nothing falls in between.
                    let watch = Watch::new(&followed)
                        .inspect_err(|e| tracing::warn!("changes to apps can't be followed: {e}"));
                    look();
                    match watch.and_then(|watch| watch.wait(&ended)) {
                        Ok(true) => {}
                        Ok(false) | Err(_) => return,
                    }
                }
            })?;
        Ok(Follow { end })
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        let _ = rustix::io::write(&self.end, &1u64.to_ne_bytes());
    }
}

struct Watch {
    inotify: OwnedFd,
    /// Folders in which only these names count: what is missing on the way to the apps, and single files. Whatever else happens there
    /// is no news.
    only: HashMap<i32, Vec<OsString>>,
}

impl Watch {
    fn new(followed: &Followed) -> io::Result<Watch> {
        let mut watch = Watch {
            inotify: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?,
            only: HashMap::new(),
        };
        for file in &followed.files {
            watch.file(file);
        }
        for folder in &followed.folders {
            watch.follow(folder);
        }
        Ok(watch)
    }

    /// Watches one file, also one that isn't there yet. Programs write a new one and move it into place.
    fn file(&mut self, file: &Path) {
        if let (Some(folder), Some(name)) = (file.parent(), file.file_name()) {
            self.only_for(folder, name.to_owned(), CHANGES);
        }
    }

    /// Watches a folder, and every link on the way that could lead to another one.
    fn follow(&mut self, path: &Path) {
        let mut at = PathBuf::new();
        // Links lead to links. After this many it is a circle.
        let mut left = 40;
        let mut ahead: Vec<OsString> = path
            .components()
            .rev()
            .map(|c| c.as_os_str().to_owned())
            .collect();
        while let Some(name) = ahead.pop() {
            let next = match Path::new(&name).components().next() {
                Some(Component::ParentDir) => {
                    at.pop();
                    continue;
                }
                Some(Component::CurDir) | None => continue,
                _ => at.join(&name),
            };
            let found = fs::symlink_metadata(&next).or_else(|_| {
                self.wait_for(&at, name);
                // It may have come just now.
                fs::symlink_metadata(&next)
            });
            match found {
                Ok(meta) if meta.file_type().is_symlink() => {
                    self.link(&next);
                    left -= 1;
                    let Some(target) = fs::read_link(&next).ok().filter(|_| left > 0) else {
                        return;
                    };
                    if target.is_absolute() {
                        at = PathBuf::new();
                    }
                    let steps = target.components().rev();
                    ahead.extend(steps.map(|c| c.as_os_str().to_owned()));
                }
                Ok(_) => at = next,
                // It isn't there yet. Its folder will say when it comes.
                Err(_) => return,
            }
        }
        if let Some(watch) = self.add(&at, CHANGES) {
            // Everything in there counts.
            self.only.remove(&watch);
        }
    }

    /// Watches the link itself. When another one takes its place, this one is gone.
    fn link(&self, link: &Path) {
        let gone = WatchFlags::ATTRIB | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
        self.add(link, gone | WatchFlags::DONT_FOLLOW);
    }

    /// Watches a folder until something with this name is there.
    fn wait_for(&mut self, folder: &Path, name: OsString) {
        self.only_for(folder, name, WatchFlags::CREATE | WatchFlags::MOVED_TO);
    }

    fn only_for(&mut self, folder: &Path, name: OsString, what: WatchFlags) {
        if let Some(watch) = self.add(folder, what) {
            self.only.entry(watch).or_default().push(name);
        }
    }

    fn add(&self, path: &Path, what: WatchFlags) -> Option<i32> {
        // The store never changes.
        if path.starts_with("/nix/store") {
            return None;
        }
        inotify::add_watch(&self.inotify, path, what | WatchFlags::MASK_ADD).ok()
    }

    /// Sleeps until something has changed and settled again. `false` at the end.
    fn wait(&self, end: &OwnedFd) -> io::Result<bool> {
        let quiet = Timespec {
            tv_sec: 0,
            tv_nsec: QUIET as _,
        };
        let mut changed = false;
        loop {
            let mut both = [
                PollFd::new(&self.inotify, PollFlags::IN),
                PollFd::new(end, PollFlags::IN),
            ];
            match poll(&mut both, changed.then_some(&quiet)) {
                Ok(0) => return Ok(true),
                Ok(_) | Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
            if !both[1].revents().is_empty() {
                return Ok(false);
            }
            changed |= self.has_news();
        }
    }

    /// Whether anything that happened since the last time can have changed the apps.
    fn has_news(&self) -> bool {
        let mut news = false;
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = Reader::new(&self.inotify, &mut buffer);
        while let Ok(event) = reader.next() {
            let name = event.file_name().map(|name| name.to_bytes());
            news |= match (self.only.get(&event.wd()), name) {
                (Some(only), Some(name)) => only.iter().any(|one| one.as_bytes() == name),
                _ => true,
            };
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    /// Other programs write beside the links and beside what is missing all the time, as into `/run`.
    #[test]
    fn what_others_write_on_the_way_is_no_news() {
        let root = tempfile::tempdir().unwrap();
        let at = |path: &str| root.path().join(path);
        write(at("one/share/applications/a.desktop"));
        write(at("config/browser/history"));
        std::os::unix::fs::symlink(at("one"), at("current")).unwrap();
        let followed = Followed {
            folders: vec![at("current/share/applications"), at("own/applications")],
            files: vec![at("config/mimeapps.list")],
        };
        let watch = || Watch::new(&followed).unwrap();
        let before = watch();
        write(at("answer"));
        fs::rename(at("answer"), at("other")).unwrap();
        fs::remove_file(at("other")).unwrap();
        write(at("config/settings.toml"));
        assert!(!before.has_news());

        // The kernel says it before the call returns, so nothing here has to wait.
        fs::create_dir(at("own")).unwrap();
        assert!(before.has_news(), "what was missing");
        let before = watch();
        fs::remove_file(at("current")).unwrap();
        assert!(before.has_news(), "the link is gone");
        let before = watch();
        std::os::unix::fs::symlink(at("one"), at("current")).unwrap();
        assert!(before.has_news(), "the link is back");
        let before = watch();
        write(at("one/share/applications/b.desktop"));
        assert!(before.has_news(), "another app");
        let before = watch();
        write(at("config/new"));
        fs::rename(at("config/new"), at("config/mimeapps.list")).unwrap();
        assert!(before.has_news(), "another list");
        let before = watch();
        fs::remove_file(at("config/mimeapps.list")).unwrap();
        assert!(before.has_news(), "no list");
    }
}
