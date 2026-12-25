//! Keeps the names true to the disk.

use super::mounts::Mounts;
use super::names::{Id, Names};
use super::{Command, Found, Hit, Limits};
use crate::rank::Query;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};
use rustix::fs::{CWD, Dir, FileType, Mode, OFlags, openat};
use rustix::io::Errno;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Changes come in heaps. After the first one, wait for a moment of quiet, but not forever.
const QUIET: Duration = Duration::from_millis(100);
const PATIENCE: Duration = Duration::from_secs(1);

/// Folders full of files that programs made for themselves.
const CLOSED: &[&str] = &["node_modules", "__pycache__", "lost+found"];
/// A folder with this file in it says that it is a cache: https://bford.info/cachedir/
const CACHE: &str = "CACHEDIR.TAG";

pub(super) struct Keeper {
    home: PathBuf,
    limits: Limits,
    tell: Box<dyn Fn(Found) + Send>,
    names: Names,
    inotify: OwnedFd,
    /// The folder that each watch belongs to.
    watches: HashMap<i32, Id>,
    mounts: Mounts,
    /// Folders to look into, the ones close to home first.
    ahead: VecDeque<Id>,
    /// Folders that the kernel had no watch left for.
    unwatched: Vec<Id>,
    /// Names that may have changed. `true` if something new has this name now.
    changed: HashMap<(Id, String), bool>,
    changed_since: Option<Instant>,
    question: Option<Question>,
    /// The question is new and has no answer yet.
    asked: bool,
}

struct Question {
    request: u64,
    query: Query,
    chosen: HashMap<String, i32>,
    /// What was answered last.
    said: Option<(Vec<Hit>, bool)>,
}

impl Keeper {
    pub fn new(
        home: PathBuf,
        limits: Limits,
        tell: Box<dyn Fn(Found) + Send>,
    ) -> io::Result<Keeper> {
        // The list of mounts has real paths.
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        Ok(Keeper {
            limits,
            tell,
            names: Names::new(),
            inotify: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?,
            watches: HashMap::new(),
            mounts: Mounts::new(home.clone()),
            ahead: VecDeque::from([0]),
            unwatched: Vec::new(),
            changed: HashMap::new(),
            changed_since: None,
            question: None,
            asked: false,
            home,
        })
    }

    pub fn run(mut self, commands: &Receiver<Command>, wake: &OwnedFd) {
        let mut steps = 0u32;
        loop {
            loop {
                match commands.try_recv() {
                    Ok(command) => self.command(command),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            // Whoever types fast gets an answer to the last question, and none to those before.
            if std::mem::take(&mut self.asked) {
                // A file that was saved a moment ago is found.
                if self.ahead.is_empty() {
                    self.read_events();
                    self.apply();
                }
                self.answer();
            }
            if let Some(folder) = self.ahead.pop_front() {
                self.look_into(folder);
                steps = steps.wrapping_add(1);
                if steps.is_multiple_of(64) {
                    self.read_events();
                }
                if self.ahead.is_empty() {
                    self.settle();
                }
                continue;
            }
            if let Err(e) = self.wait(wake) {
                tracing::error!("Search stops following your files: {e}");
                return;
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Ask {
                request,
                query,
                chosen,
            } => {
                self.question = Some(Question {
                    request,
                    query,
                    chosen,
                    said: None,
                });
                self.asked = true;
            }
            Command::Opened => self.look_again(),
            Command::Closed => self.question = None,
        }
    }

    fn answer(&mut self) {
        let Some(question) = &mut self.question else {
            return;
        };
        let most = self.limits.hits;
        let hits = self.names.search(&question.query, most, &question.chosen);
        let answer = (hits, self.ahead.is_empty());
        if question.said.as_ref() != Some(&answer) {
            question.said = Some(answer.clone());
            (self.tell)(Found {
                request: question.request,
                hits: answer.0,
                complete: answer.1,
            });
        }
    }

    /// Sleeps until something happens, or until changes have waited long enough.
    fn wait(&mut self, wake: &OwnedFd) -> io::Result<()> {
        let pause = self.changed_since.map(|since| {
            let left = PATIENCE.saturating_sub(since.elapsed()).min(QUIET);
            Timespec {
                tv_sec: 0,
                tv_nsec: left.as_nanos() as _,
            }
        });
        let (woken, changed, mounted) = {
            let mut all = vec![
                PollFd::new(wake, PollFlags::IN),
                PollFd::new(&self.inotify, PollFlags::IN),
            ];
            if let Some(table) = self.mounts.as_fd() {
                all.push(PollFd::from_borrowed_fd(table, PollFlags::PRI));
            }
            match poll(&mut all, pause.as_ref()) {
                Ok(_) => {}
                Err(Errno::INTR) => return Ok(()),
                Err(e) => return Err(e.into()),
            }
            let news = |at: usize| all.get(at).is_some_and(|fd| !fd.revents().is_empty());
            (news(0), news(1), news(2))
        };
        if woken {
            let _ = rustix::io::read(wake, &mut [0u8; 8]);
        }
        if changed {
            self.read_events();
        }
        if mounted {
            self.mounted();
        }
        let waited = self.changed_since.map(|since| since.elapsed());
        if waited.is_some_and(|waited| !changed || waited >= PATIENCE) && !woken {
            self.apply();
            if self.ahead.is_empty() {
                self.settle();
            }
        }
        Ok(())
    }

    /// Nothing is ahead any more.
    fn settle(&mut self) {
        self.read_events();
        self.apply();
        if !self.ahead.is_empty() {
            return;
        }
        if self.names.is_wasteful() {
            let moved = self.names.compact();
            let new = |id: Id| moved.get(id as usize).copied().flatten();
            self.watches = std::mem::take(&mut self.watches)
                .into_iter()
                .filter_map(|(watch, id)| Some((watch, new(id)?)))
                .collect();
            self.unwatched = self.unwatched.iter().copied().filter_map(new).collect();
        }
        self.answer();
    }

    fn on_disk(&self, folder: Id) -> PathBuf {
        match folder {
            0 => self.home.clone(),
            id => self.home.join(self.names.below_home(id)),
        }
    }

    fn look_into(&mut self, folder: Id) {
        if self.names.is_gone(folder) {
            return;
        }
        let path = self.on_disk(folder);
        if self.mounts.is_elsewhere(&path) {
            return;
        }
        // Watch first and look then, so that nothing falls in between.
        let what = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::EXCL_UNLINK
            | WatchFlags::ONLYDIR
            | WatchFlags::DONT_FOLLOW;
        let watch = match inotify::add_watch(&self.inotify, &path, what) {
            Ok(watch) => {
                self.watches.insert(watch, folder);
                Some(watch)
            }
            Err(Errno::NOSPC | Errno::NOMEM) => {
                if self.unwatched.is_empty() {
                    tracing::info!("Search can't follow all folders, there are too many.");
                }
                self.unwatched.push(folder);
                None
            }
            // It is gone again, or belongs to somebody else.
            Err(_) => return,
        };
        let Ok(children) = self.read(&path) else {
            return;
        };
        if folder != 0 && children.iter().any(|(name, _)| name == CACHE) {
            if let Some(watch) = watch {
                // The tag can come after the first files, but it doesn't go away again.
                self.watches.remove(&watch);
                let _ = inotify::remove_watch(&self.inotify, watch);
            }
            return;
        }
        for (name, is_folder) in children {
            self.add(folder, &name, is_folder);
        }
    }

    fn add(&mut self, parent: Id, name: &str, is_folder: bool) {
        if self.names.len() >= self.limits.names {
            return;
        }
        if self.names.len() + 1 == self.limits.names {
            tracing::info!(
                "Search leaves out files deep down in your folders, there are too many."
            );
        }
        let id = self.names.add(parent, name, is_folder);
        if is_folder
            && !is_closed(name)
            && let Some(id) = id
        {
            self.ahead.push_back(id);
        }
    }

    /// Names and whether they are folders. Names that aren't text are left out, because no app could be told to open them.
    fn read(&self, path: &Path) -> io::Result<Vec<(String, bool)>> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut children = Vec::new();
        for entry in Dir::new(openat(CWD, path, flags, Mode::empty())?)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let is_folder = match entry.file_type() {
                FileType::Directory => true,
                FileType::Symlink | FileType::Unknown => self.is_folder(&path.join(name)),
                _ => false,
            };
            children.push((name.to_string(), is_folder));
        }
        Ok(children)
    }

    /// Whether this is a folder, or a link to one. It never asks a drive that may not answer.
    fn is_folder(&self, path: &Path) -> bool {
        if self.mounts.is_mount(path) {
            return true;
        }
        let Ok(link) = std::fs::read_link(path) else {
            return path.is_dir();
        };
        let target = path.parent().unwrap_or(path).join(link);
        // A link out of the home folder may lead to any drive.
        target.starts_with(&self.home) && !self.mounts.is_elsewhere(&target) && path.is_dir()
    }

    fn read_events(&mut self) {
        let mut buffer = [MaybeUninit::uninit(); 16 * 1024];
        let mut overflow = false;
        let mut reader = Reader::new(&self.inotify, &mut buffer);
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => break,
                Err(e) => {
                    tracing::warn!("changes to your files can't be read: {e}");
                    break;
                }
            };
            let what = event.events();
            if what.contains(ReadFlags::QUEUE_OVERFLOW) {
                overflow = true;
                continue;
            }
            if what.contains(ReadFlags::IGNORED) {
                self.watches.remove(&event.wd());
                continue;
            }
            let Some(folder) = self.watches.get(&event.wd()) else {
                continue;
            };
            let Some(Ok(name)) = event.file_name().map(|name| name.to_str()) else {
                continue;
            };
            let new = what.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO);
            *self.changed.entry((*folder, name.to_string())).or_default() |= new;
        }
        if overflow {
            self.start_over();
        } else if !self.changed.is_empty() {
            self.changed_since.get_or_insert_with(Instant::now);
        }
    }

    /// Too much changed at once for the kernel to say what.
    fn start_over(&mut self) {
        tracing::info!("Search looks through your files again, because very many changed at once.");
        let inotify = match inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC) {
            Ok(inotify) => inotify,
            Err(e) => {
                tracing::warn!("your files can't be looked through again: {e}");
                return;
            }
        };
        self.inotify = inotify;
        self.names = Names::new();
        self.watches.clear();
        self.unwatched.clear();
        self.changed.clear();
        self.changed_since = None;
        self.ahead = VecDeque::from([0]);
    }

    /// Something was mounted or unmounted. What is in that folder now is something else.
    fn mounted(&mut self) {
        for path in self.mounts.changed() {
            let Some((parent, name)) = path.parent().zip(path.file_name()) else {
                continue;
            };
            let Ok(below) = parent.strip_prefix(&self.home) else {
                continue;
            };
            let mut folder = Some(0);
            for step in below {
                let wanted = folder
                    .zip(step.to_str())
                    .map(|(folder, step)| (folder, step.to_string()));
                folder = wanted.and_then(|key| {
                    let found = self.names.find(&HashMap::from([(key.clone(), ())]));
                    found.get(&key).copied()
                });
            }
            if let (Some(folder), Some(name)) = (folder, name.to_str()) {
                self.changed.insert((folder, name.to_string()), true);
                self.changed_since.get_or_insert_with(Instant::now);
            }
        }
    }

    /// Looks at each name that may have changed, and believes only what is there now.
    fn apply(&mut self) {
        self.changed_since = None;
        if self.changed.is_empty() {
            return;
        }
        let changed = std::mem::take(&mut self.changed);
        let known = self.names.find(&changed);
        let mut gone = Vec::new();
        let mut emptied = Vec::new();
        let mut new = Vec::new();
        for ((folder, name), is_new) in changed {
            if self.names.is_gone(folder) {
                continue;
            }
            let path = self.on_disk(folder).join(&name);
            // For a mount, being in the list is enough. Its drive may not answer.
            let now = if self.mounts.is_mount(&path) {
                Some(true)
            } else {
                std::fs::symlink_metadata(&path)
                    .ok()
                    .map(|m| m.is_dir() || (m.file_type().is_symlink() && self.is_folder(&path)))
            };
            if name == CACHE && now.is_some() && folder != 0 {
                emptied.push(folder);
                continue;
            }
            let key = (folder, name);
            match (known.get(&key).copied(), now) {
                (Some(id), None) => gone.push(id),
                (Some(id), Some(is_folder)) => {
                    // A folder with the same name can be another one, with other files in it.
                    if self.names.is_folder(id) != is_folder || (is_folder && is_new) {
                        gone.push(id);
                        new.push((key, is_folder));
                    }
                }
                (None, Some(is_folder)) => new.push((key, is_folder)),
                (None, None) => {}
            }
        }
        self.names.remove(&gone, &emptied);
        if !gone.is_empty() || !emptied.is_empty() {
            let (names, inotify) = (&self.names, &self.inotify);
            self.watches.retain(|watch, folder| {
                let stays = !names.is_gone(*folder) && !emptied.contains(folder);
                if !stays {
                    let _ = inotify::remove_watch(inotify, *watch);
                }
                stays
            });
            self.unwatched
                .retain(|folder| !names.is_gone(*folder) && !emptied.contains(folder));
        }
        // What is in a new folder is found by looking into it.
        for ((folder, name), is_folder) in new {
            if !self.names.is_gone(folder) && !emptied.contains(&folder) {
                self.add(folder, &name, is_folder);
            }
        }
    }

    /// Compares folders without a watch with the disk.
    fn look_again(&mut self) {
        if self.unwatched.is_empty() {
            return;
        }
        let known = self.names.children(&self.unwatched);
        let mut different = Vec::new();
        for (folder, before) in &known {
            let Ok(now) = self.read(&self.on_disk(*folder)) else {
                continue;
            };
            let mut before = before.clone();
            for (name, is_folder) in now {
                if before.remove(name.as_str()) != Some(is_folder) {
                    different.push(((*folder, name), true));
                }
            }
            different.extend(
                before
                    .into_keys()
                    .map(|n| ((*folder, n.to_string()), false)),
            );
        }
        self.changed.extend(different);
        self.apply();
    }
}

fn is_closed(name: &str) -> bool {
    name.starts_with('.') || CLOSED.contains(&name)
}
