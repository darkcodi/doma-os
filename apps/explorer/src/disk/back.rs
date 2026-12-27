//! Takes back what was copied or moved, and brings back what was replaced by it.
//!
//! For each file it is all or nothing: if the older one can't come back, the newer one stays. What changed since then is
//! never erased. It is in the Trash, and whoever asked hears about it.

use super::transfer::{self, Order, Talk, What};
use super::trash::{Trash, Trashed};
use super::{Trouble, exists, is_folder, look, rename_new};
use crate::home::shown;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where something is that had a name before something else got it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Older {
    Trash(Trashed),
    /// There was no Trash for it, so it got another name.
    Beside(PathBuf),
}

impl Older {
    /// Why it can't come back, if it is gone.
    fn gone(&self) -> Option<&'static str> {
        let (there, why) = match self {
            Older::Trash(item) => (
                item.is_there(),
                "what it replaced isn't in the Trash any more, so nothing changed",
            ),
            Older::Beside(path) => (
                exists(path),
                "what it replaced isn't there any more, so nothing changed",
            ),
        };
        (!there).then_some(why)
    }

    /// Gives it its name again, or the next one that is free.
    fn put_back(&self, place: &Path, trash: &Trash) -> Result<PathBuf, Trouble> {
        match self {
            Older::Trash(item) => trash.put_back(item),
            Older::Beside(path) => {
                rename_new(path, place)?;
                Ok(place.to_owned())
            }
        }
    }
}

/// What something looked like when it was new, to notice what changed since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Like {
    File {
        size: i64,
        changed: i64,
    },
    /// It got there at this second. Everything in it is older.
    Folder {
        since: i64,
    },
    /// A folder with nothing in it.
    Empty,
}

/// Drives for cameras and older computers only know every other second.
const EXACT: i64 = 2;

impl Like {
    pub fn now(path: &Path) -> Option<Self> {
        let stat = look(path).ok()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        Some(match is_folder(&stat) {
            true => Like::Folder {
                since: now.as_secs().try_into().ok()?,
            },
            false => Like::File {
                size: stat.st_size,
                changed: stat.st_mtime,
            },
        })
    }

    fn has_changed(self, path: &Path) -> bool {
        match (self, look(path)) {
            (_, Err(_)) => false,
            (Like::Empty, _) => !transfer::is_empty(path),
            (Like::File { size, changed }, Ok(now)) => {
                now.st_size != size || (now.st_mtime - changed).abs() > EXACT
            }
            (Like::Folder { since }, Ok(_)) => has_newer(path, since + EXACT),
        }
    }
}

/// Whether a file in this folder was written after that.
fn has_newer(folder: &Path, than: i64) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .any(|path| match look(&path) {
            Ok(stat) if is_folder(&stat) => has_newer(&path, than),
            Ok(stat) => stat.st_mtime > than,
            Err(_) => false,
        })
}

/// One thing to take back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thing {
    /// Where it is now.
    pub is: PathBuf,
    /// Where it was. What was nowhere before goes to the Trash.
    pub was: Option<PathBuf>,
    /// The rules it takes along to the Trash.
    pub rules: Option<String>,
    /// What it has replaced.
    pub older: Option<Older>,
    pub like: Option<Like>,
}

/// What came out of it.
#[derive(Debug, Default)]
pub struct Back {
    /// From where, to where.
    pub landed: Vec<(PathBuf, PathBuf)>,
    /// What had been replaced and is there again.
    pub restored: Vec<PathBuf>,
    /// What went to the Trash with changes that nobody has seen here.
    pub changed: Vec<PathBuf>,
    /// Ends of sentences, as in [`Trouble`].
    pub left: Vec<(PathBuf, String)>,
    pub mounts: Vec<PathBuf>,
    pub stopped: bool,
}

/// Takes all of them back, one after the other.
pub fn take_back(things: Vec<Thing>, trash: &Trash, talk: &mut dyn Talk) -> Back {
    let mut back = Back::default();
    let mut home: BTreeMap<PathBuf, Vec<(Thing, PathBuf)>> = BTreeMap::new();
    for thing in things {
        if talk.stopped() {
            back.stopped = true;
            return back;
        }
        if let Some(why) = thing.older.as_ref().and_then(Older::gone) {
            // Otherwise there would be neither of them.
            back.left.push((thing.is, why.into()));
        } else if !exists(&thing.is) {
            let why = "it isn't there any more".to_string();
            back.left.push((thing.is.clone(), why));
            back.bring(&thing, trash);
        } else if let Some(was) = thing.was.clone() {
            let folder = was.parent().unwrap_or(&was).to_owned();
            home.entry(folder).or_default().push((thing, was));
        } else {
            back.throw_away(&thing, trash, talk);
        }
    }
    for (folder, things) in home {
        if talk.stopped() {
            back.stopped = true;
            break;
        }
        back.move_home(&folder, &things, trash, talk);
    }
    back
}

impl Back {
    fn throw_away(&mut self, thing: &Thing, trash: &Trash, talk: &mut dyn Talk) {
        let has_changed = thing.like.is_some_and(|like| like.has_changed(&thing.is));
        let put = match trash.put(&thing.is, thing.rules.as_deref(), talk) {
            Ok(put) => put,
            Err(_) if talk.stopped() => {
                self.stopped = true;
                return;
            }
            Err(why) => {
                let why = format!("it can't go to the Trash, because {why}");
                self.left.push((thing.is.clone(), why));
                return;
            }
        };
        let restored = self.restored.len();
        self.bring(thing, trash);
        if thing.older.is_some() && self.restored.len() == restored {
            // Better the newer one than none at all.
            if trash.put_back(&put.item).is_ok() {
                return;
            }
        }
        self.landed.push((thing.is.clone(), put.item.place()));
        self.left.extend(put.stayed);
        self.mounts.extend(put.mounts);
        if has_changed {
            self.changed.push(thing.is.clone());
        }
    }

    /// Moves everything back that was in the same folder. If that is gone, it is made again, as for the Trash.
    fn move_home(
        &mut self,
        folder: &Path,
        things: &[(Thing, PathBuf)],
        trash: &Trash,
        talk: &mut dyn Talk,
    ) {
        if let Err(why) = fs::create_dir_all(folder) {
            let why = Trouble::from(why);
            let why = format!("the folder it was in can't be made again, because {why}");
            let all = things.iter().map(|(thing, _)| thing.is.clone());
            self.left.extend(all.map(|is| (is, why.clone())));
            return;
        }
        let name = |was: &Path| was.file_name().map(OsStr::to_owned);
        let items = things.iter();
        let order = Order {
            what: What::Move,
            items: items
                .filter_map(|(thing, was)| Some((thing.is.clone(), name(was)?)))
                .collect(),
            into: folder.to_owned(),
            free_names: false,
            hold: false,
        };
        let done = transfer::run(&order, trash, talk);
        self.landed.extend(done.landed);
        self.left.extend(done.left.into_iter().chain(done.stayed));
        self.mounts.extend(done.mounts);
        self.stopped |= done.stopped;
        for (thing, _) in things {
            if !exists(&thing.is) {
                self.bring(thing, trash);
            }
        }
    }

    /// Brings back what had the place before.
    fn bring(&mut self, thing: &Thing, trash: &Trash) {
        let Some(older) = &thing.older else { return };
        match older.put_back(&thing.is, trash) {
            Ok(place) => {
                if place != thing.is {
                    let name = shown(place.file_name().unwrap_or_default());
                    let why = format!(
                        "the older one is called {name} now, because something has its name"
                    );
                    self.left.push((thing.is.clone(), why));
                }
                self.restored.push(place);
            }
            Err(why) => {
                let why = format!("the older one can't come back, because {why}");
                self.left.push((thing.is.clone(), why));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::transfer::{Answer, Done, Progress, Question};
    use super::super::trash::Quiet;
    use super::*;
    use crate::home::Home;

    /// Replaces everything.
    struct Bold;

    impl Talk for Bold {
        fn progress(&mut self, _: &Progress) {}
        fn ask(&mut self, _: Question) -> (Answer, bool) {
            (Answer::Replace, true)
        }
        fn stopped(&self) -> bool {
            false
        }
    }

    struct Place {
        dir: tempfile::TempDir,
        trash: Trash,
    }

    impl Place {
        /// `a` has two new files, and `b` an older one of the first.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let trash = Trash::new(Home::new(dir.path()), &dir.path().join(".local/share"));
            let place = Place { dir, trash };
            for folder in ["a", "b"] {
                fs::create_dir(place.at(folder)).unwrap();
            }
            for (path, text) in [("a/plan", "new"), ("a/list", "list"), ("b/plan", "old")] {
                fs::write(place.at(path), text).unwrap();
            }
            place
        }

        fn at(&self, path: &str) -> PathBuf {
            fs::canonicalize(self.dir.path()).unwrap().join(path)
        }

        /// What is in `a/plan`, `a/list`, `b/plan` and `b/list`.
        fn all(&self) -> [String; 4] {
            ["a/plan", "a/list", "b/plan", "b/list"]
                .map(|path| fs::read_to_string(self.at(path)).unwrap_or_default())
        }

        fn bring(&self, what: What, into: &Path) -> Done {
            let order = Order {
                what,
                items: ["plan", "list"]
                    .map(|name| (self.at("a").join(name), name.into()))
                    .into(),
                into: into.to_owned(),
                free_names: false,
                hold: false,
            };
            let done = transfer::run(&order, &self.trash, &mut Bold);
            assert_eq!((done.landed.len(), done.replaced.len()), (2, 1));
            done
        }

        fn things(&self, what: What, done: Done) -> Vec<Thing> {
            let thing = |(from, to): (PathBuf, PathBuf)| Thing {
                was: (what == What::Move).then_some(from),
                rules: None,
                older: done
                    .replaced
                    .iter()
                    .find(|(place, _)| *place == to)
                    .map(|(_, older)| older.clone()),
                like: Like::now(&to),
                is: to,
            };
            done.landed.into_iter().map(thing).collect()
        }
    }

    const BEFORE: [&str; 4] = ["new", "list", "old", ""];

    #[test]
    fn what_was_replaced_comes_back() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            let done = p.bring(what, &p.at("b"));
            let back = take_back(p.things(what, done), &p.trash, &mut Quiet);
            assert_eq!(p.all(), BEFORE, "{what:?}");
            assert_eq!(back.restored, [p.at("b/plan")]);
            assert_eq!(
                (back.landed.len(), back.left, back.changed),
                (2, vec![], vec![])
            );
        }
    }

    #[test]
    fn so_does_what_had_to_take_another_name() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            fs::write(p.at(".local"), "no Trash").unwrap();
            let done = p.bring(what, &p.at("b"));
            assert!(p.at("b/plan 2").exists());
            fs::remove_file(p.at(".local")).unwrap();
            take_back(p.things(what, done), &p.trash, &mut Quiet);
            assert_eq!(p.all(), BEFORE, "{what:?}");
            assert!(!p.at("b/plan 2").exists());
        }
    }

    #[test]
    fn between_two_drives_as_well() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            // Without another file system, there is nothing to test.
            let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
                return;
            };
            let there = fs::canonicalize(other.path()).unwrap();
            fs::write(there.join("plan"), "on the stick").unwrap();
            let done = p.bring(what, &there);
            let back = take_back(p.things(what, done), &p.trash, &mut Quiet);
            assert_eq!(p.all(), BEFORE, "{what:?}: {:?}", back.left);
            assert_eq!(fs::read(there.join("plan")).unwrap(), b"on the stick");
            assert!(!there.join("list").exists());
        }
    }

    #[test]
    fn without_the_older_one_the_newer_one_stays() {
        for what in [What::Copy, What::Move] {
            let p = Place::new();
            let done = p.bring(what, &p.at("b"));
            for item in p.trash.list(&[]).unwrap() {
                p.trash.erase(&item).unwrap();
            }
            let after = p.all();
            let back = take_back(p.things(what, done), &p.trash, &mut Quiet);
            assert_eq!(p.all()[2], after[2], "{what:?}");
            // The other one has nothing to do with it.
            assert_eq!((p.all()[1].as_str(), p.all()[3].as_str()), ("list", ""));
            assert_eq!(back.left[0].0, p.at("b/plan"));
            assert!(back.left[0].1.contains("isn't in the Trash any more"));
        }
    }

    #[test]
    fn what_changed_since_is_in_the_trash_and_named() {
        let p = Place::new();
        let done = p.bring(What::Copy, &p.at("b"));
        let things = p.things(What::Copy, done);
        fs::write(p.at("b/plan"), "an hour of work").unwrap();
        let back = take_back(things, &p.trash, &mut Quiet);
        assert_eq!(p.all(), BEFORE);
        assert_eq!(back.changed, [p.at("b/plan")]);
        let (_, place) = back
            .landed
            .iter()
            .find(|(is, _)| is.ends_with("plan"))
            .unwrap();
        assert_eq!(fs::read(place).unwrap(), b"an hour of work");
    }

    #[test]
    fn a_folder_has_changed_if_a_file_in_it_is_newer() {
        let p = Place::new();
        let like = Like::now(&p.at("a")).unwrap();
        assert!(!like.has_changed(&p.at("a")));
        let file = fs::File::options()
            .append(true)
            .open(p.at("a/plan"))
            .unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        file.set_modified(later).unwrap();
        assert!(like.has_changed(&p.at("a")));
        assert!(Like::Empty.has_changed(&p.at("a")));
    }

    #[test]
    fn a_folder_that_is_gone_is_made_again_and_a_place_that_is_taken_is_asked_about() {
        let p = Place::new();
        let done = p.bring(What::Move, &p.at("b"));
        let things = p.things(What::Move, done);
        fs::remove_dir(p.at("a")).unwrap();
        take_back(things, &p.trash, &mut Quiet);
        assert_eq!(p.all(), BEFORE);
        // Nobody answers, so everything stays.
        let done = p.bring(What::Move, &p.at("b"));
        fs::write(p.at("a/plan"), "another one").unwrap();
        let back = take_back(p.things(What::Move, done), &p.trash, &mut Quiet);
        assert!(back.stopped);
        assert_eq!((&*p.all()[0], &*p.all()[2]), ("another one", "new"));
        assert_eq!(
            p.trash.list(&[]).unwrap().len(),
            1,
            "the older one is still there"
        );
    }
}
