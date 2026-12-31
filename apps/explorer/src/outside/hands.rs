//! The part of the world that is a disk.
//!
//! [`Hands::work`] turns an [`Ask`] into something to run on a thread of its own. It never blocks itself, so it can be
//! called where windows are drawn.

use super::apps::Apps;
use crate::disk::archive::{self, Made, Refused};
use crate::disk::back::{self, Like, Thing};
use crate::disk::drives::Drive;
use crate::disk::transfer::{self, Answer, Copied, Done, Order, Progress, Question, Talk, What};
use crate::disk::trash::{Trash, Trashed};
use crate::disk::watch::{Changes, Closeness, Watcher};
use crate::disk::{self, Stop, Trouble, inspect, many, read};
use crate::home::Home;
use crate::model::{Ask, Astray, Facts, Fullness, MOST_FOUND, News, Outcome, Password};
use doma_hardware::{Files, disk_behind};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// How long the end of Explorer waits for copies to be taken back.
const ENDING: Duration = Duration::from_secs(3);

/// Something to do on a thread. Tells what it finds as it goes.
pub type Work = Box<dyn FnOnce(&dyn Fn(News)) + Send>;

/// Explorer is one process with one pair of hands.
#[derive(Clone)]
pub struct Hands(Arc<Inner>);

struct Inner {
    home: Home,
    trash: Trash,
    apps: Apps,
    running: Mutex<HashMap<u64, Running>>,
    /// How many of them are getting on. One that waits for an answer isn't.
    going_on: watch::Sender<usize>,
    /// Something in `running` is over.
    ended: Condvar,
    /// Originals behind finished copies.
    held: Mutex<HashMap<u64, Copied>>,
    /// Where drives are, for the Trash on each of them.
    drives: Mutex<Vec<PathBuf>>,
    watcher: Mutex<Option<Watcher>>,
    /// Stops the search that was started last.
    finding: Mutex<Stop>,
    /// The same for the folders that fit an address.
    guessing: Mutex<Stop>,
    /// The list of folders to watch that was asked for last.
    watch_turn: AtomicU64,
    watch_done: Mutex<u64>,
    helper: OnceLock<PathBuf>,
}

/// The way to a transfer that is going on.
struct Running {
    stop: Stop,
    answers: Sender<(Answer, bool)>,
    asks: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// From a transfer to the model and back.
struct Line<'a> {
    hands: &'a Inner,
    work: u64,
    tell: &'a dyn Fn(News),
    stop: Stop,
    answers: Receiver<(Answer, bool)>,
}

impl Talk for Line<'_> {
    fn progress(&mut self, progress: &Progress) {
        (self.tell)(News::Progress {
            work: self.work,
            progress: progress.clone(),
        });
    }
    fn ask(&mut self, question: Question) -> (Answer, bool) {
        self.hands.asks(self.work, true);
        (self.tell)(News::Question {
            work: self.work,
            question,
        });
        // If nobody is there to answer, nothing is replaced and nothing is lost.
        let answer = self.answers.recv().unwrap_or((Answer::Stop, true));
        self.hands.asks(self.work, false);
        answer
    }
    fn stopped(&self) -> bool {
        self.stop.is_set()
    }
}

/// Folders that are remembered while somebody types an address.
const MOST_GUESSED: usize = 500;

impl Hands {
    /// `data` is `~/.local/share`. `changes` hears what changes in the folders that are watched.
    pub fn new(
        home: Home,
        data: &Path,
        apps: Apps,
        changes: impl Fn(Changes) + Send + 'static,
    ) -> Self {
        let watcher = Watcher::new(changes)
            .inspect_err(|e| tracing::warn!("Changes in folders don't show by themselves: {e}."))
            .ok();
        Hands(Arc::new(Inner {
            trash: Trash::new(home.clone(), data),
            home,
            apps,
            running: Mutex::default(),
            going_on: watch::Sender::new(0),
            ended: Condvar::new(),
            held: Mutex::default(),
            drives: Mutex::default(),
            watcher: Mutex::new(watcher),
            finding: Mutex::default(),
            guessing: Mutex::default(),
            watch_turn: AtomicU64::new(0),
            watch_done: Mutex::new(0),
            helper: OnceLock::new(),
        }))
    }

    /// Has another program work on archives. A test isn't Explorer, so it names one.
    pub fn helped_by(self, program: PathBuf) -> Self {
        let _ = self.0.helper.set(program);
        self
    }

    /// How many copies and the like are getting on.
    pub fn going_on(&self) -> watch::Receiver<usize> {
        self.0.going_on.subscribe()
    }

    /// Says where drives are mounted.
    pub fn set_drives(&self, places: Vec<PathBuf>) {
        *lock(&self.0.drives) = places;
    }

    /// Stops everything that is going on, because Explorer ends. Half-finished copies are removed, and all originals stay.
    /// Waits for that, but not for a disk that doesn't answer: what is left then goes at the next start.
    pub fn end(&self) {
        let mut running = lock(&self.0.running);
        for running in running.values() {
            running.stop.now();
            let _ = running.answers.send((Answer::Stop, true));
        }
        let end = Instant::now() + ENDING;
        while !running.is_empty() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            let waited = self.0.ended.wait_timeout(running, left);
            running = waited.unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Work for an ask about the disk. What isn't about the disk comes back.
    pub fn work(&self, ask: Ask) -> Result<Work, Ask> {
        let hands = self.0.clone();
        Ok(match ask {
            Ask::Read { folder, turn } => Box::new(move |tell| {
                let result = read::read(&folder, &Stop::default()).map_err(|e| e.0);
                let bytes = read::free(&folder);
                tell(News::Read {
                    folder: folder.clone(),
                    turn,
                    result,
                });
                tell(News::Free { folder, bytes });
            }),
            Ask::Find {
                folder,
                turn,
                words,
                hidden,
            } => {
                // Nobody waits for the last search any more.
                let stop = Stop::default();
                std::mem::replace(&mut *lock(&hands.finding), stop.clone()).now();
                Box::new(move |tell| {
                    // One more says that there are more.
                    let found = read::find(&folder, &words, hidden, MOST_FOUND + 1, &stop);
                    tell(News::Read {
                        folder,
                        turn,
                        result: Ok(found),
                    });
                })
            }
            Ask::Folders {
                folder,
                begins,
                turn,
            } => {
                let stop = Stop::default();
                std::mem::replace(&mut *lock(&hands.guessing), stop.clone()).now();
                Box::new(move |tell| {
                    let (names, whole) = read::folders(&folder, &begins, MOST_GUESSED, &stop);
                    if !stop.is_set() {
                        tell(News::Folders { turn, names, whole });
                    }
                })
            }
            Ask::Branch(folder) => Box::new(move |tell| {
                let inside = read::branch(&folder);
                tell(News::Branch { folder, inside });
            }),
            Ask::Count {
                folder,
                turn,
                names,
                hidden,
            } => Box::new(move |tell| {
                let count = |name: OsString| {
                    let count = read::count(&folder.join(&name), hidden);
                    (name, count)
                };
                let counts = names.into_iter().map(count).collect();
                tell(News::Counted {
                    folder,
                    turn,
                    counts,
                });
            }),
            Ask::Watch(folders) => {
                let turn = hands.watch_turn.fetch_add(1, Ordering::SeqCst) + 1;
                Box::new(move |_| hands.watch(turn, &folders))
            }
            Ask::Follow(link) => Box::new(move |tell| {
                let to = fs::canonicalize(&link)
                    .and_then(|path| Ok((path.clone(), fs::metadata(&path)?.is_dir())))
                    .map_err(|e| match (disk::leads_nowhere(&link), e.kind()) {
                        (Some(to), _) => Astray::Link(to),
                        (None, ErrorKind::NotFound) => Astray::Nothing,
                        _ => Astray::Because(Trouble::from(e).0),
                    });
                tell(News::Followed { link, to });
            }),
            Ask::NewFolder(folder) => Box::new(move |tell| {
                hands.make_desktop(&folder);
                tell(News::NewFolder(disk::new_folder(&folder).map_err(|e| e.0)));
            }),
            Ask::Shortcuts {
                parent,
                into,
                paths,
            } => Box::new(move |tell| {
                hands.make_desktop(&into);
                let desktop = into == hands.home.path().join("Desktop");
                let done = disk::shortcuts::create(&into, paths, desktop);
                tell(News::Shortcuts { parent, done });
            }),
            Ask::NewFile(folder) => Box::new(move |tell| {
                hands.make_desktop(&folder);
                tell(News::NewFile(disk::new_file(&folder).map_err(|e| e.0)));
            }),
            Ask::EraseFiles { work, items } => {
                let (stop, _) = hands.begin(work);
                Box::new(move |tell| hands.erase(work, items, &stop, tell))
            }
            Ask::Rename { from, to } => Box::new(move |tell| {
                if disk::mounts_at(&from).is_empty() {
                    let result = disk::rename(&from, &to).map_err(|e| e.0);
                    tell(News::Renamed { from, to, result });
                } else {
                    tell(News::RenameNeedsCopy { from, to });
                }
            }),
            Ask::RenameAll { paths, name } => Box::new(move |tell| {
                let mounts = disk::mounts_at(Path::new("/"));
                let is_kept = |path: &PathBuf| mounts.iter().any(|mount| mount.starts_with(path));
                let (kept, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(is_kept);
                let (done, mut left) = many::rename_all(many::numbered(&paths, &name));
                let why = "it is a kept folder. Rename it by itself";
                left.extend(kept.into_iter().map(|path| (path, why.to_owned())));
                let back = false;
                tell(News::RenamedAll { done, left, back });
            }),
            Ask::RenameBack(pairs) => Box::new(move |tell| {
                let (done, left) = many::rename_all(pairs);
                let back = true;
                tell(News::RenamedAll { done, left, back });
            }),
            Ask::Transfer { work, order } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| hands.transfer(work, &order, stop, answers, tell))
            }
            Ask::ToTrash { work, items } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| hands.throw_away(work, items, stop, answers, tell))
            }
            Ask::TakeBack { work, things } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| hands.take_back(work, things, stop, answers, tell))
            }
            Ask::Extract {
                work,
                archive,
                into,
                password,
                closed,
            } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| {
                    let password = password.as_ref().map(Password::reveal);
                    let from = vec![archive.clone()];
                    hands.make(work, from, stop, answers, tell, &|program, line| {
                        let may = |real: &Path| closed.may_unpack(&archive, real);
                        archive::unpack(&archive, &into, password, &may, program, line)
                    });
                })
            }
            Ask::Compress {
                work,
                items,
                into,
                name,
            } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| {
                    let from = items.clone();
                    hands.make(work, from, stop, answers, tell, &|program, line| {
                        archive::pack(&items, &into, name.as_ref(), program, line)
                    });
                })
            }
            Ask::Finish(work) => Box::new(move |tell| {
                let Some(held) = lock(&hands.held).remove(&work) else {
                    return;
                };
                let mut done = Done::default();
                transfer::finish(held, &mut done);
                let outcome = Outcome {
                    notes: done.stayed,
                    leftovers: done.mounts,
                    ..Outcome::default()
                };
                tell(News::Transferred {
                    work,
                    done: outcome,
                });
            }),
            Ask::Forget(work) => {
                lock(&hands.held).remove(&work);
                Box::new(|_| {})
            }
            Ask::Answer { work, answer, all } => {
                if let Some(running) = lock(&hands.running).get(&work) {
                    let _ = running.answers.send((answer, all));
                }
                Box::new(|_| {})
            }
            Ask::Stop(work) => {
                if let Some(running) = lock(&hands.running).get(&work) {
                    running.stop.now();
                }
                Box::new(|_| {})
            }
            Ask::CleanUp { into, unfinished } => {
                Box::new(move |_| transfer::clean_up(into.as_deref(), unfinished))
            }
            Ask::Desk => Box::new(move |tell| {
                let home = hands.home.path();
                tell(News::Desk {
                    desktop: home.join("Desktop").is_dir(),
                    projects: home.join("Projects").is_dir(),
                    installer: doma_platform::drives::brings_doma(),
                });
            }),
            Ask::Trash => Box::new(move |tell| {
                let drives = lock(&hands.drives).clone();
                tell(News::Trash(hands.trash.list(&drives).map_err(|e| e.0)));
            }),
            Ask::PutBack(items) => Box::new(move |tell| {
                let back = |item: Trashed| {
                    let result = hands
                        .trash
                        .put_back(&item)
                        .map_err(|e| match item.is_there() {
                            true => format!("it is still in the Trash, because {e}"),
                            false => "it isn't in the Trash any more".into(),
                        });
                    (item, result)
                };
                tell(News::PutBack(items.into_iter().map(back).collect()));
            }),
            Ask::Erase(items) => Box::new(move |tell| {
                let mut result = Ok(());
                for item in &items {
                    if let Err(e) = hands.trash.erase(item) {
                        let name = crate::home::name_of(&item.from);
                        result = Err(format!("{name} can't be erased: {e}"));
                    }
                }
                tell(News::Erased(result));
            }),
            Ask::Inspect { paths, turn } => Box::new(move |tell| {
                let found =
                    inspect::inspect(&paths, &|path| hands.home.short(path), &Stop::default());
                tell(News::Inspected { turn, found });
            }),
            Ask::Measure { path, turn } => Box::new(move |tell| hands.measure(&path, turn, tell)),
            Ask::ModelIcon { turn } => Box::new(move |tell| {
                let icon = hands.apps.icon_for_kind(crate::kinds::THREE_MF);
                tell(News::ModelIcon { turn, icon });
            }),
            Ask::Openers { files, turn } => Box::new(move |tell| {
                let found = hands.apps.openers(&files);
                tell(News::Openers { turn, found });
            }),
            Ask::Space { path, turn } => Box::new(move |tell| {
                if let Ok(space) = rustix::fs::statvfs(&path) {
                    tell(News::Space {
                        turn,
                        all: space.f_blocks * space.f_frsize,
                        free: space.f_bavail * space.f_frsize,
                    });
                }
            }),
            Ask::Full(place) => Box::new(move |tell| {
                let space = rustix::fs::statvfs(&place).ok();
                let full = space.map(|space| Fullness {
                    all: space.f_blocks * space.f_frsize,
                    free: space.f_bavail * space.f_frsize,
                });
                let full = full.filter(|full| full.all > 0);
                tell(News::Full { place, full });
            }),
            Ask::LocalDisk => Box::new(move |tell| {
                let disk = || {
                    let disk = disk_behind(&Files::here(), Path::new("/")).unwrap_or_default();
                    Drive::local(disk.name, disk.id)
                };
                let runs_from_drive = doma_platform::drives::brings_doma();
                tell(News::LocalDisk((!runs_from_drive).then(disk)));
            }),
            Ask::Rights { path, change, run } => Box::new(move |tell| {
                tell(News::RightsSet(
                    set_rights(&path, change, run).map_err(|e| e.0),
                ));
            }),
            ask => return Err(ask),
        })
    }
}

impl Inner {
    fn begin(&self, work: u64) -> (Stop, Receiver<(Answer, bool)>) {
        let stop = Stop::default();
        let (answers, heard) = channel();
        self.change_running(|running| {
            let stop = stop.clone();
            let new = Running {
                stop,
                answers,
                asks: false,
            };
            running.insert(work, new);
        });
        (stop, heard)
    }

    fn asks(&self, work: u64, asks: bool) {
        self.change_running(|running| {
            if let Some(running) = running.get_mut(&work) {
                running.asks = asks;
            }
        });
    }

    fn change_running(&self, change: impl FnOnce(&mut HashMap<u64, Running>)) {
        let mut running = lock(&self.running);
        change(&mut running);
        let now = running.values().filter(|running| !running.asks).count();
        self.going_on.send_replace(now);
    }

    /// The desktop is there before its folder is.
    fn make_desktop(&self, folder: &Path) {
        if folder == self.home.path().join("Desktop") {
            let _ = fs::create_dir(folder);
        }
    }

    fn erase(
        &self,
        work: u64,
        items: Vec<(PathBuf, Vec<PathBuf>)>,
        stop: &Stop,
        tell: &dyn Fn(News),
    ) {
        let mut done = Outcome::default();
        for (path, kept) in items {
            match disk::erase::erase(&path, &kept, stop) {
                Ok(left) => {
                    done.leftovers.extend(left);
                    done.landed.push((path, PathBuf::new()));
                }
                Err(_) if stop.is_set() => {
                    done.stopped = true;
                    break;
                }
                Err(why) => done.notes.push((path, why.0)),
            }
        }
        self.is_over(work);
        tell(News::Transferred { work, done });
    }

    fn is_over(&self, work: u64) {
        self.change_running(|running| drop(running.remove(&work)));
        self.ended.notify_all();
    }

    fn watch(&self, turn: u64, folders: &[(PathBuf, Closeness)]) {
        // A slow drive can make this take a while, and then a newer list may have been faster.
        let mut done = lock(&self.watch_done);
        if *done > turn {
            return;
        }
        *done = turn;
        if let Some(watcher) = &*lock(&self.watcher) {
            watcher.set(folders);
        }
    }

    fn transfer(
        &self,
        work: u64,
        order: &Order,
        stop: Stop,
        answers: Receiver<(Answer, bool)>,
        tell: &dyn Fn(News),
    ) {
        let mut line = Line {
            hands: self,
            work,
            tell,
            stop,
            answers,
        };
        let mut done = transfer::run(order, &self.trash, &mut line);
        self.is_over(work);
        let held = std::mem::take(&mut done.held);
        // Without a mount in the way, a move is only a new name, and nothing had to be held.
        let is_held = order.hold && !held.is_empty();
        if is_held {
            lock(&self.held).insert(work, held);
        }
        let mut done = outcome(done, is_held);
        if order.what == What::Copy {
            let like = |(_, to): &(PathBuf, PathBuf)| Some((to.clone(), Like::now(to)?));
            done.like = done.landed.iter().filter_map(like).collect();
        }
        tell(News::Transferred { work, done });
    }

    fn throw_away(
        &self,
        work: u64,
        items: Vec<(PathBuf, Option<String>)>,
        stop: Stop,
        answers: Receiver<(Answer, bool)>,
        tell: &dyn Fn(News),
    ) {
        let mut line = Line {
            hands: self,
            work,
            tell,
            stop,
            answers,
        };
        let mut done = Outcome::default();
        for (path, rules) in items {
            if line.stopped() {
                done.stopped = true;
                break;
            }
            match self.trash.put(&path, rules.as_deref(), &mut line) {
                Ok(put) => {
                    done.landed.push((path, put.item.place()));
                    done.trashed.push(put.item);
                    done.notes.extend(put.stayed);
                    done.leftovers.extend(put.mounts);
                }
                Err(_) if line.stopped() => done.stopped = true,
                Err(why) => done
                    .notes
                    .push((path, format!("it can't go to the Trash, because {why}"))),
            }
        }
        self.is_over(work);
        tell(News::Transferred { work, done });
    }

    /// Extracts or compresses `from`. What came of it is one file or folder.
    fn make(
        &self,
        work: u64,
        from: Vec<PathBuf>,
        stop: Stop,
        answers: Receiver<(Answer, bool)>,
        tell: &dyn Fn(News),
        make: &dyn Fn(&Path, &mut dyn Talk) -> Result<Made, Refused>,
    ) {
        let mut line = Line {
            hands: self,
            work,
            tell,
            stop,
            answers,
        };
        // This program once more. By its file it could be another one, after an update.
        let program = self.helper.get();
        let program = program.map_or(Path::new("/proc/self/exe"), PathBuf::as_path);
        let made = make(program, &mut line);
        self.is_over(work);
        let done = match made {
            Ok(made) => Outcome {
                like: Like::now(&made.path)
                    .map(|like| (made.path.clone(), like))
                    .into_iter()
                    .collect(),
                landed: from
                    .into_iter()
                    .map(|from| (from, made.path.clone()))
                    .collect(),
                notes: made.notes,
                ..Outcome::default()
            },
            Err(why) => Outcome {
                stopped: why == Refused::Stopped,
                refused: from.into_iter().next().map(|from| (from, why)),
                ..Outcome::default()
            },
        };
        tell(News::Transferred { work, done });
    }

    fn take_back(
        &self,
        work: u64,
        things: Vec<Thing>,
        stop: Stop,
        answers: Receiver<(Answer, bool)>,
        tell: &dyn Fn(News),
    ) {
        let mut line = Line {
            hands: self,
            work,
            tell,
            stop,
            answers,
        };
        let back = back::take_back(things, &self.trash, &mut line);
        self.is_over(work);
        let done = Outcome {
            landed: back.landed,
            notes: back.left,
            leftovers: back.mounts,
            restored: back.restored,
            changed: back.changed,
            stopped: back.stopped,
            ..Outcome::default()
        };
        tell(News::Transferred { work, done });
    }

    fn measure(&self, path: &Path, turn: u64, tell: &dyn Fn(News)) {
        let Ok(stat) = fs::symlink_metadata(path) else {
            return;
        };
        let mut facts = Facts {
            more: stat.is_dir(),
            change: stat.permissions().mode() & 0o200 != 0,
            run: stat.permissions().mode() & 0o100 != 0,
            own: stat.uid() == rustix::process::getuid().as_raw() && !stat.is_symlink(),
            ..Facts::default()
        };
        if stat.is_file() {
            facts.sum.bytes = stat.len();
            facts.sum.files = 1;
        }
        tell(News::Measured {
            turn,
            facts: facts.clone(),
        });
        if stat.is_dir() {
            let sum = transfer::measure(path, &mut |sum| {
                tell(News::Measured {
                    turn,
                    facts: Facts {
                        sum: *sum,
                        ..facts.clone()
                    },
                });
                true
            });
            tell(News::Measured {
                turn,
                facts: Facts {
                    sum,
                    more: false,
                    ..facts
                },
            });
        }
    }
}

fn outcome(done: Done, held: bool) -> Outcome {
    Outcome {
        landed: done.landed,
        merged: done.merged,
        replaced: done.replaced,
        notes: done.left.into_iter().chain(done.stayed).collect(),
        leftovers: done.mounts,
        held,
        stopped: done.stopped,
        ..Outcome::default()
    }
}

fn set_rights(path: &Path, change: bool, run: bool) -> Result<(), Trouble> {
    let mode = fs::metadata(path)?.permissions().mode();
    let mut new = mode & 0o7777;
    new = if change { new | 0o200 } else { new & !0o222 };
    // Whoever may read it may also run it, as usual.
    new = if run {
        new | (new & 0o444) >> 2
    } else {
        new & !0o111
    };
    fs::set_permissions(path, fs::Permissions::from_mode(new))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The computer doesn't fall asleep in the middle of a copy. It may while a question waits for somebody who has gone.
    #[test]
    fn a_copy_gets_on_except_while_it_asks() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::create_dir(home.join("into")).unwrap();
        fs::write(home.join("a"), "new").unwrap();
        fs::write(home.join("into/a"), "old").unwrap();
        let apps = Apps::new(vec![home.join(".config")], vec![home.join(".local/share")]);
        let hands = Hands::new(Home::new(home), &home.join(".local/share"), apps, |_| {});
        let going_on = hands.going_on();
        let now = || *going_on.borrow();
        assert_eq!(now(), 0);
        let order = Order {
            what: What::Copy,
            items: vec![(home.join("a"), "a".into())],
            into: home.join("into"),
            free_names: false,
            hold: false,
        };
        let copy = hands.work(Ask::Transfer { work: 1, order }).unwrap();
        assert_eq!(now(), 1);
        let seen = RefCell::new(Vec::new());
        copy(&|news| match news {
            News::Question { work, .. } => {
                seen.borrow_mut().push(("asks", now()));
                let (answer, all) = (Answer::Replace, false);
                let answer = hands.work(Ask::Answer { work, answer, all }).unwrap();
                answer(&|_| {});
            }
            News::Progress { .. } => seen.borrow_mut().push(("copies", now())),
            _ => {}
        });
        let seen = seen.into_inner();
        assert!(seen.contains(&("asks", 0)), "{seen:?}");
        assert_eq!(seen.last(), Some(&("copies", 1)));
        assert_eq!(fs::read_to_string(home.join("into/a")).unwrap(), "new");
        assert_eq!(now(), 0);
    }

    #[test]
    fn rights_follow_who_may_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        fs::write(&file, "").unwrap();
        let mode = |change, run, before| {
            fs::set_permissions(&file, fs::Permissions::from_mode(before)).unwrap();
            set_rights(&file, change, run).unwrap();
            fs::metadata(&file).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(true, true, 0o644), 0o755);
        assert_eq!(mode(true, true, 0o600), 0o700);
        assert_eq!(mode(false, false, 0o755), 0o444);
        assert_eq!(mode(true, false, 0o444), 0o644);
    }
}
