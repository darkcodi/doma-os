//! The part of the world that is a disk.
//!
//! [`Hands::work`] turns an [`Ask`] into something to run on a thread of its own. It never blocks itself, so it can be
//! called where windows are drawn.

use super::apps::Apps;
use crate::disk::transfer::{self, Answer, Copied, Done, Order, Progress, Question, Talk};
use crate::disk::trash::{Trash, Trashed};
use crate::disk::watch::{Changes, Closeness, Watcher};
use crate::disk::{self, Stop, Trouble, inspect, read};
use crate::home::Home;
use crate::model::{Ask, Facts, News, Outcome};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

/// Something to do on a thread. Tells what it finds as it goes.
pub type Work = Box<dyn FnOnce(&dyn Fn(News)) + Send>;

/// Files is one process with one pair of hands.
#[derive(Clone)]
pub struct Hands(Arc<Inner>);

struct Inner {
    home: Home,
    trash: Trash,
    apps: Apps,
    running: Mutex<HashMap<u64, Running>>,
    /// Originals behind finished copies.
    held: Mutex<HashMap<u64, Copied>>,
    /// Where drives are, for the Trash on each of them.
    drives: Mutex<Vec<PathBuf>>,
    watcher: Mutex<Option<Watcher>>,
    /// The list of folders to watch that was asked for last.
    watch_turn: AtomicU64,
    watch_done: Mutex<u64>,
}

/// The way to a transfer that is going on.
struct Running {
    stop: Stop,
    answers: Sender<(Answer, bool)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// From a transfer to the model and back.
struct Line<'a> {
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
        (self.tell)(News::Question {
            work: self.work,
            question,
        });
        // If nobody is there to answer, nothing is replaced and nothing is lost.
        self.answers.recv().unwrap_or((Answer::Stop, true))
    }
    fn stopped(&self) -> bool {
        self.stop.is_set()
    }
}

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
            held: Mutex::default(),
            drives: Mutex::default(),
            watcher: Mutex::new(watcher),
            watch_turn: AtomicU64::new(0),
            watch_done: Mutex::new(0),
        }))
    }

    /// Says where drives are mounted.
    pub fn set_drives(&self, places: Vec<PathBuf>) {
        *lock(&self.0.drives) = places;
    }

    /// Stops everything that is going on, because Files ends. Half-finished copies are removed, and all originals stay.
    pub fn stop_all(&self) {
        for running in lock(&self.0.running).values() {
            running.stop.now();
            let _ = running.answers.send((Answer::Stop, true));
        }
    }

    /// Work for an ask about the disk. What isn't about the disk comes back.
    pub fn work(&self, ask: Ask) -> Result<Work, Ask> {
        let hands = self.0.clone();
        Ok(match ask {
            Ask::Read { folder, turn } => Box::new(move |tell| {
                let result = read::read(&folder, &Stop::default()).map_err(|e| e.0);
                tell(News::Read {
                    folder,
                    turn,
                    result,
                });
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
                    .map(|path| at_home(path, hands.home.path(), kept_files().as_deref()))
                    .and_then(|path| Ok((path.clone(), fs::metadata(&path)?.is_dir())))
                    .map_err(|e| Trouble::from(e).0);
                tell(News::Followed { link, to });
            }),
            Ask::NewFolder(folder) => Box::new(move |tell| {
                // The desktop is there before its folder is.
                if folder == hands.home.path().join("Desktop") {
                    let _ = std::fs::create_dir(&folder);
                }
                tell(News::NewFolder(disk::new_folder(&folder).map_err(|e| e.0)));
            }),
            Ask::Rename { from, to } => Box::new(move |tell| {
                if disk::mounts_at(&from).is_empty() {
                    let result = disk::rename(&from, &to).map_err(|e| e.0);
                    tell(News::Renamed { from, to, result });
                } else {
                    tell(News::RenameNeedsCopy { from, to });
                }
            }),
            Ask::Transfer { work, order } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| hands.transfer(work, &order, stop, answers, tell))
            }
            Ask::ToTrash { work, items } => {
                let (stop, answers) = hands.begin(work);
                Box::new(move |tell| hands.throw_away(work, items, stop, answers, tell))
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
            Ask::Desk => Box::new(move |tell| {
                let home = hands.home.path();
                tell(News::Desk {
                    desktop: home.join("Desktop").is_dir(),
                    projects: home.join("Projects").is_dir(),
                });
            }),
            Ask::Trash => Box::new(move |tell| {
                let drives = lock(&hands.drives).clone();
                tell(News::Trash(hands.trash.list(&drives).map_err(|e| e.0)));
            }),
            Ask::PutBack(items) => Box::new(move |tell| {
                let back = |item: Trashed| {
                    let result = hands.trash.put_back(&item).map_err(|e| e.0);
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
        lock(&self.running).insert(
            work,
            Running {
                stop: stop.clone(),
                answers,
            },
        );
        (stop, heard)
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
            work,
            tell,
            stop,
            answers,
        };
        let mut done = transfer::run(order, &self.trash, &mut line);
        lock(&self.running).remove(&work);
        let held = std::mem::take(&mut done.held);
        // Without a mount in the way, a move is only a new name, and nothing had to be held.
        let is_held = order.hold && !held.is_empty();
        if is_held {
            lock(&self.held).insert(work, held);
        }
        tell(News::Transferred {
            work,
            done: outcome(done, is_held),
        });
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
                    done.landed
                        .push((path, put.item.trash.join("files").join(&put.item.file)));
                    done.notes.extend(put.stayed);
                    done.leftovers.extend(put.mounts);
                }
                Err(_) if line.stopped() => done.stopped = true,
                Err(why) => done
                    .notes
                    .push((path, format!("it can't go to the Trash, because {why}"))),
            }
        }
        lock(&self.running).remove(&work);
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
            facts.opens_with = self.apps.for_file(path).map(|app| app.name);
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

/// Where the files of kept folders really are. A home folder shows them in their usual places.
fn kept_files() -> Option<PathBuf> {
    let persistent = std::env::var_os("DOMA_PERSISTENT").unwrap_or_else(|| "/persistent".into());
    let user = std::env::var_os("USER")?;
    fs::canonicalize(Path::new(&persistent).join("home").join(user)).ok()
}

/// A link can lead to where kept files really are. The owner knows that folder by its place in the home folder, and only
/// there does it have an entry in the profile. On a virtual screen, every kept folder is such a link.
fn at_home(path: PathBuf, home: &Path, kept: Option<&Path>) -> PathBuf {
    let usual = kept.and_then(|kept| crate::home::follow(&path, kept, home));
    match usual {
        Some(usual) if fs::canonicalize(&usual).is_ok_and(|there| there == path) => usual,
        _ => path,
    }
}

fn outcome(done: Done, held: bool) -> Outcome {
    Outcome {
        landed: done.landed,
        notes: done.left.into_iter().chain(done.stayed).collect(),
        leftovers: done.mounts,
        held,
        stopped: done.stopped,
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

    #[test]
    fn a_kept_folder_is_called_by_its_place_at_home() {
        let folder = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(folder.path()).unwrap();
        let (home, kept) = (folder.join("home"), folder.join("persistent/home/ana"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(kept.join("Sample/Projects")).unwrap();
        fs::create_dir_all(kept.join("Other")).unwrap();
        std::os::unix::fs::symlink(kept.join("Sample"), home.join("Sample")).unwrap();
        let shown = |path: PathBuf| at_home(path, &home, Some(&kept));
        assert_eq!(shown(kept.join("Sample")), home.join("Sample"));
        assert_eq!(
            shown(kept.join("Sample/Projects")),
            home.join("Sample/Projects")
        );
        // Nothing at home shows this one, and that one has nothing to do with kept folders.
        assert_eq!(shown(kept.join("Other")), kept.join("Other"));
        assert_eq!(shown(folder.join("persistent")), folder.join("persistent"));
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
