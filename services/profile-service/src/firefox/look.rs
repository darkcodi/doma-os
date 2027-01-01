//! One look from beginning to end: what both sides say, what `crates/firefox` decides about it, and doing that in the order in which each step can be
//! done again after a crash. [`super::step`] writes into Firefox.

use super::files::{Got, Last, sync};
use super::folder::Folder;
use super::lock::{self, Lock, Process, State};
use super::memory::Keeper;
use super::who::{self, Found, Place, Profiles, Target};
use crate::error::{Failure, Result};
use crate::places::Places;
use doma_firefox::look::{
    Answer, Chosen, Decision, FileNow, FirefoxNow, Memory, Question, Seen, Sight, Which, answered,
    checksum, look,
};
use doma_firefox::words::Sentence;
use doma_firefox::{
    BOOKMARKS, Broken, Known, SETTINGS, Settings, Tree, is_blank, is_silent, limits, read,
    read_bookmarks, write, write_bookmarks,
};
use doma_firefox_files as firefox;
use doma_history::Root;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Notify;

/// So often somebody may click in Firefox between looking and writing. More often than that, it isn't closed.
const ROUNDS: usize = 4;

/// Looks after the Firefox of the owner. The service has one, and only [the real one](who::home_of_the_owner).
pub struct Firefox {
    pub(super) home: PathBuf,
    pub(super) places: Places,
    pub(super) process: Process,
    pub(super) profiles: Profiles,
    pub(super) last: Last,
    /// Rings when another Firefox may take part than before.
    pub(super) changed: Notify,
    /// One look at a time.
    turn: Mutex<Option<Turn>>,
    /// From the moment in which somebody hears of an end until the look at it.
    early: Mutex<Option<Lock>>,
}

/// What the last look was about.
struct Turn {
    folder: Folder,
    /// Of that folder.
    name: String,
    memory: Memory,
}

/// As much of the memory as says which profile takes part, so that nobody has to read all of it again for that.
fn about_profiles(memory: &Memory) -> Memory {
    let all = memory.seen.iter();
    let taken_part = all.filter(|(_, seen)| seen.settings.is_some() || seen.bookmarks.is_some());
    let taken_part = taken_part.map(|(name, _)| {
        let seen = Seen {
            settings: Some(Settings::new()),
            ..Seen::default()
        };
        (name.clone(), seen)
    });
    Memory {
        firefox: memory.firefox.clone(),
        seen: taken_part.collect(),
        ..Memory::default()
    }
}

/// Why somebody looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Firefox has written something. Bookmarks aren't read then, because each page that somebody opens is in the same file. Only an import that
    /// has just ended is looked at.
    News,
    /// Firefox has just ended. The look begins with its lock, because after **Restart** the next one comes within the blink of an eye.
    End,
    /// Something else: the owner looks at their changes, the profile is another one, or the service has started.
    Asked,
}

/// What a look can't find out by itself.
pub struct About<'a> {
    pub why: Why,
    /// The folder of this computer in the profile.
    pub folder: &'a Root,
    /// Whether some version has this file already: [`SETTINGS`] or [`BOOKMARKS`].
    pub is_in_a_version: &'a dyn Fn(&str) -> bool,
    /// The owner looks at an earlier version.
    pub is_visit: bool,
    /// Another one after each sign-in.
    pub sign_in: &'a str,
    pub fetched: &'a Fetched,
    /// Called before one of the two files is written, for whoever has to know what was uncommitted until then. More than once, if somebody writes there
    /// at the same time.
    pub before_writing: &'a dyn Fn(),
}

/// Extensions that somebody has tried to get from addons.mozilla.org.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetched {
    /// Those that [came](Firefox::keep_extension), and whether each of them wants to be the default search engine.
    pub here: BTreeMap<String, bool>,
    /// Those that aren't to be had for this Firefox right now.
    pub nowhere: BTreeSet<String>,
}

/// What has come of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    /// These files of the profile are other ones now.
    pub changed: Which,
    /// And this is a click, so it goes into a version by itself.
    pub commits_itself: Which,
    /// Doma has written into Firefox, or somebody has answered. So whoever shows what waits has to look again.
    pub has_moved: bool,
    /// Somebody has to ask the owner, and to come back with [`Firefox::answer`].
    pub question: Option<Question>,
    /// Extensions that have to be fetched. They get into Firefox at its next end, or right away if it is closed.
    pub get: BTreeSet<String>,
    /// Firefox opens this profile by now, and somebody has things of their own in there. The one from before still takes part. Somebody has to ask the
    /// owner, and to call [`Firefox::takes_over`] after a yes.
    pub opens: Option<Chosen>,
    /// For **Your changes**.
    pub says: Vec<Sentence>,
    /// With it, a question [says what it is about](Question::lines).
    pub memory: Memory,
}

/// One of the two files of the profile.
struct Text {
    name: &'static str,
    text: String,
    /// It can't be read, so it stays as it is.
    broken: Option<Broken>,
}

impl Text {
    fn read(folder: &Folder, name: &'static str, most: usize) -> Result<Text> {
        let text = |text: String, broken: Option<Broken>| Ok(Text { name, text, broken });
        let unreadable = Some(Broken::NotToml { line: None });
        match folder.open(name) {
            Ok(None) => return text(String::new(), None),
            Ok(Some((_, stamp))) if stamp.size > most as u64 => {
                return text(String::new(), Some(Broken::TooLong));
            }
            Ok(Some(_)) => {}
            // Nobody follows a link that came with a repository.
            Err(error) if error.kind() == ErrorKind::InvalidData => {
                return text(String::new(), unreadable);
            }
            Err(error) => return Err(Failure::io(name)(error)),
        }
        let bytes = folder.read(name, most).map_err(Failure::io(name))?;
        match String::from_utf8(bytes.unwrap_or_default()) {
            Ok(read) => text(read, None),
            Err(_) => text(String::new(), unreadable),
        }
    }

    /// The same as it is there now.
    fn is_same(&self, folder: &Folder, most: usize) -> Result<bool> {
        Ok(Text::read(folder, self.name, most)?.text == self.text)
    }

    /// An empty text is no file.
    fn write(&self, folder: &Folder, text: &str) -> Result<()> {
        let done = match text.is_empty() {
            true => folder.remove(self.name).and_then(|()| folder.sync()),
            false => folder.replace(self.name, text.as_bytes(), 0o644),
        };
        done.map_err(Failure::io(self.name))
    }

    fn sentence(&self) -> Option<Sentence> {
        let broken = self.broken.clone()?;
        Some(Sentence::Broken(self.name, broken))
    }
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Milliseconds since 1970.
pub(super) fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(now.unwrap_or_default().as_millis()).unwrap_or(i64::MAX)
}

impl Firefox {
    /// `None` for everybody but the real service.
    pub fn of(places: &Places) -> Option<Firefox> {
        Some(Firefox {
            home: places.firefox.as_ref()?.home.clone(),
            places: places.clone(),
            process: Process::default(),
            profiles: Profiles::default(),
            last: Last::default(),
            changed: Notify::new(),
            turn: Mutex::default(),
            early: Mutex::default(),
        })
    }

    /// Firefox's lock, for the next look. `None`: it doesn't need it any more, or it takes too long to begin.
    pub(super) fn hands_over(&self, lock: Option<Lock>) {
        *locked(&self.early) = lock;
    }

    /// Another Firefox may take part than before: an app has come or gone, or it may do everything now.
    pub fn is_another(&self) {
        self.changed.notify_one();
    }

    /// Brings both sides together. **The caller holds the writer of the profile.**
    ///
    /// An error means that nothing is known, and that the next look finds the same again.
    pub fn look(&self, about: &About<'_>) -> Result<Looked> {
        self.run(about, None)
    }

    /// The same after somebody was asked.
    pub fn answer(&self, about: &About<'_>, question: &Question, answer: Answer) -> Result<Looked> {
        self.run(about, Some((question, answer)))
    }

    fn run(&self, about: &About<'_>, answer: Option<(&Question, Answer)>) -> Result<Looked> {
        let mut turn = locked(&self.turn);
        // First of all, because every moment counts. Whoever comes first takes it over.
        let early = locked(&self.early).take().filter(|lock| !lock.is_old());
        let lock = match (about.why, &*turn) {
            (Why::End, Some(last)) => {
                early.or_else(|| self.lock_at_the_end(&last.folder, &last.name))
            }
            _ => early,
        };
        let home = Folder::home(&self.home).map_err(Failure::io(&self.home))?;
        let Some((keeper, memory)) = Keeper::open(&home, &self.places)? else {
            return Ok(Looked::default());
        };
        let mut one = One {
            firefox: self,
            about,
            profile: Folder::of(about.folder).map_err(Failure::io(about.folder.path()))?,
            home,
            keeper,
            memory,
            lock,
            looked: Looked::default(),
        };
        let mut answer = answer;
        for _ in 0..ROUNDS {
            if one.round(answer.take())? {
                break;
            }
        }
        one.lock = None;
        let One {
            home,
            memory,
            looked,
            ..
        } = one;
        *turn = match self.find(&home, &memory)? {
            Found::Here(target) => Some(Turn {
                folder: target.folder,
                name: target.chosen.folder,
                memory: about_profiles(&memory),
            }),
            _ => None,
        };
        Ok(Looked { memory, ..looked })
    }

    /// `None`: it is there again already, or it isn't over yet.
    fn lock_at_the_end(&self, folder: &Folder, name: &str) -> Option<Lock> {
        let state = self.process.state(folder, name, None).ok()?;
        match state.is_closed() {
            true => lock::take(folder).ok()?,
            false => None,
        }
    }

    /// `memory` says which ones have taken part before.
    fn find(&self, home: &Folder, memory: &Memory) -> Result<Found> {
        let installed = who::installed(&self.places);
        let is_fresh = |place: &Place, folder: &Folder, name: &str| {
            let fresh = self.last.is_fresh(folder, &self.place(place, name));
            fresh.unwrap_or(false)
        };
        let found = who::find(home, installed.as_ref(), &self.profiles, memory, &is_fresh);
        found.map_err(Failure::io(&self.home))
    }

    /// Where this Firefox thinks that it is. In a room, the home folder is called as that of the owner.
    pub(super) fn place(&self, place: &Place, name: &str) -> firefox::Place {
        let home = self.home.display().to_string();
        firefox::Place {
            folder: format!("{home}/{}/{name}", place.name),
            home,
        }
    }

    /// The Firefox that takes part, for whoever watches it.
    pub(super) fn found(&self) -> Result<Found> {
        let turn = locked(&self.turn);
        let home = Folder::home(&self.home).map_err(Failure::io(&self.home))?;
        if let Some(last) = &*turn {
            return self.find(&home, &last.memory);
        }
        let memory = Keeper::open(&home, &self.places)?;
        let memory = memory.map(|(_, memory)| memory).unwrap_or_default();
        self.find(&home, &memory)
    }

    /// Firefox's own list of its profiles, for a question about it.
    pub(super) fn list(&self) -> Option<PathBuf> {
        let Ok(Found::Here(target)) = self.found() else {
            return None;
        };
        let around = target.folder.path().parent()?;
        Some(around.join(firefox::File::Profiles.name()))
    }

    /// Whether this `firefox-bookmarks.toml` counts as a whole, so that nothing in it waits for an answer.
    pub(super) fn knows_bookmarks(&self, text: &str) -> Result<bool> {
        let _turn = locked(&self.turn);
        let home = Folder::home(&self.home).map_err(Failure::io(&self.home))?;
        let memory = Keeper::open(&home, &self.places)?;
        Ok(memory.is_some_and(|(_, memory)| memory.bookmark_texts.knows(&checksum(text))))
    }

    /// Nobody has written a setting since the last look.
    pub(super) fn is_as_seen(&self) -> Result<bool> {
        let turn = locked(&self.turn);
        let Some(last) = &*turn else {
            return Ok(false);
        };
        let is_same = self.last.is_same(&last.folder);
        is_same.map_err(Failure::io(&last.name))
    }

    /// The owner wants the profile that Firefox opens by now to take part, see [`Looked::opens`]. What both have goes from one to the other then.
    pub fn takes_over(&self, chosen: Chosen) -> Result<()> {
        self.remember(|memory| memory.firefox = Some(chosen))?;
        *locked(&self.turn) = None;
        self.is_another();
        Ok(())
    }

    /// The file of an extension from addons.mozilla.org, whose checksum, size and ID somebody has checked. It waits where no other program can
    /// change it. Then its ID belongs into [`Fetched::here`].
    pub fn keep_extension(&self, id: &str, file: &[u8]) -> Result<()> {
        let _turn = locked(&self.turn);
        let home = Folder::home(&self.home).map_err(Failure::io(&self.home))?;
        match Keeper::open(&home, &self.places)? {
            Some((keeper, _)) => keeper.put_extension(id, file),
            None => Ok(()),
        }
    }

    pub(super) fn remember(&self, change: impl FnOnce(&mut Memory)) -> Result<()> {
        let _turn = locked(&self.turn);
        let home = Folder::home(&self.home).map_err(Failure::io(&self.home))?;
        let Some((mut keeper, mut memory)) = Keeper::open(&home, &self.places)? else {
            return Ok(());
        };
        change(&mut memory);
        keeper.save(&memory)
    }

    /// The owner has agreed to go to the version with this text. Call it before the text is in its place, with the very bytes: what is there a moment
    /// later can be from somebody else. See [`Memory::goes_to`].
    pub fn goes_to(&self, folder: &Root, text: &str) -> Result<()> {
        let profile = Folder::of(folder).map_err(Failure::io(folder.path()))?;
        let now = Text::read(&profile, SETTINGS, limits::SETTINGS_FILE)?;
        self.remember(|memory| {
            if now.broken.is_none() {
                memory.goes_to(&now.text, text);
            }
        })
    }
}

/// A look that is under way.
pub(super) struct One<'a> {
    pub firefox: &'a Firefox,
    pub about: &'a About<'a>,
    /// The folder of this computer in the profile.
    profile: Folder,
    home: Folder,
    pub keeper: Keeper<'a>,
    /// As it is on the disk.
    pub memory: Memory,
    /// Firefox's own, while Doma has it.
    pub lock: Option<Lock>,
    pub looked: Looked,
}

/// What this look can write into.
enum Goal {
    Nobody,
    /// The folder is still to be made.
    New(Place),
    Here(Box<Target>),
}

impl One<'_> {
    pub fn save(&mut self, memory: Memory) -> Result<()> {
        self.keeper.save(&memory)?;
        self.memory = memory;
        Ok(())
    }

    /// `false`: somebody has written meanwhile, so all of it begins again.
    fn round(&mut self, answer: Option<(&Question, Answer)>) -> Result<bool> {
        self.may_be_waited_for();
        let settings = Text::read(&self.profile, SETTINGS, limits::SETTINGS_FILE)?;
        let bookmarks = Text::read(&self.profile, BOOKMARKS, limits::BOOKMARKS_FILE)?;
        let mut says: Vec<Sentence> = [&settings, &bookmarks]
            .into_iter()
            .filter_map(Text::sentence)
            .collect();

        let found = self.firefox.find(&self.home, &self.memory)?;
        self.take_back_new(&found)?;
        let opens = match &found {
            Found::Here(target) => target.opens.clone(),
            _ => None,
        };
        let (goal, now) = match found {
            Found::Nobody | Found::Alone(_) => (Goal::Nobody, None),
            Found::Never(place) => (Goal::New(place), Some(new_one()?)),
            Found::Here(target) => match self.look_at(&target)? {
                Got::Now(now) => (Goal::Here(target), Some(*now)),
                Got::Newer => {
                    says.push(Sentence::NewerFirefox);
                    (Goal::Nobody, None)
                }
                Got::Alone => (Goal::Nobody, None),
                Got::NotNow(why) => {
                    tracing::debug!("Firefox can't be read right now: {why}");
                    (Goal::Nobody, None)
                }
            },
        };
        let now = match (&goal, now) {
            (Goal::Here(target), Some(now)) => Some(self.recover(target, now)?),
            (_, now) => now,
        };

        let mut memory = self.memory.clone();
        if let Goal::Here(target) = &goal {
            memory.firefox = Some(target.chosen.clone());
        }
        let sight = self.sight(&settings, &bookmarks, now, &mut says)?;
        self.looked.has_moved |= answer.is_some();
        let mut decision = match answer {
            Some((question, answer)) => answered(&memory, &sight, question, answer),
            None => look(&memory, &sight),
        };
        says.append(&mut decision.says);
        self.looked.question = decision.question.take();
        self.looked.get.clear();
        self.looked.opens = opens;
        let now = sight.firefox;
        if let (Goal::New(_), Some(now)) = (&goal, &now) {
            // It is only there once its folder is made.
            decision.then.seen.remove(&now.folder);
        }
        let is_done = match self.write(&settings, &bookmarks, &mut decision, &goal, now.as_ref()) {
            Ok(is_done) => is_done,
            Err(Wrote::TooLong(name)) => {
                says.push(Sentence::Broken(name, Broken::TooLong));
                self.looked.says = says;
                return Ok(true);
            }
            Err(Wrote::Failed(failure)) => return Err(failure),
        };
        if !is_done {
            return Ok(false);
        }
        self.may_be_waited_for();
        let is_closed = now.as_ref().is_some_and(|now| !now.is_running);
        let writes = decision.plan.is_some() && is_closed;
        let done = match (goal, now, decision.plan) {
            (Goal::Here(target), Some(now), Some(plan)) if !now.is_running => {
                self.step(&target, &now, &plan, &mut says)?
            }
            (Goal::Here(target), Some(_), Some(plan)) => {
                self.looked.get = self.to_get(&target, &plan)?;
                true
            }
            (Goal::New(place), Some(now), Some(plan)) if !self.about.is_visit => {
                self.make_new(&place, &now, &plan)?
            }
            _ => true,
        };
        self.looked.has_moved |= writes;
        self.looked.says = says;
        Ok(done)
    }

    fn look_at(&mut self, target: &Target) -> Result<Got> {
        let name = &target.chosen.folder;
        let failed = |error: io::Error| Failure::io(name)(error);
        // Another profile may take part since somebody took it.
        let id = target.folder.id().map_err(failed)?;
        self.lock = self.lock.take().filter(|lock| lock.is_in(id));
        // Our own lock looks like that of a Firefox.
        let state = match self.lock {
            Some(_) => State::Closed,
            None => {
                let state = self.firefox.process.state(&target.folder, name, None);
                match state {
                    Err(error) if error.kind() == ErrorKind::InvalidData => {
                        return Ok(Got::Alone);
                    }
                    state => state.map_err(failed)?,
                }
            }
        };
        let with_bookmarks = self.about.why != Why::News || state.is_closed();
        let seen = self.memory.seen.get(name);
        let got = self.firefox.last.look(
            target,
            &self.firefox.place(&target.place, name),
            &state,
            seen,
            with_bookmarks,
        );
        got.map_err(failed)
    }

    /// Once more, after Doma has written into it.
    pub fn look_again(&self, target: &Target) -> Result<Option<FirefoxNow>> {
        let name = &target.chosen.folder;
        let got = self.firefox.last.look(
            target,
            &self.firefox.place(&target.place, name),
            &State::Closed,
            self.memory.seen.get(name),
            true,
        );
        Ok(match got.map_err(Failure::io(name))? {
            Got::Now(now) => Some(*now),
            _ => None,
        })
    }

    fn sight(
        &self,
        settings: &Text,
        bookmarks: &Text,
        firefox: Option<FirefoxNow>,
        says: &mut Vec<Sentence>,
    ) -> Result<Sight> {
        // A broken file says nothing about them. And an earlier version has its own, which would have to be asked about at the return.
        let mut switches = self.memory.switches;
        let is_in_a_version = self.about.is_in_a_version;
        let settings_now = match read(&settings.text) {
            _ if settings.broken.is_some() => FileNow::Broken,
            Err(why) => {
                says.push(Sentence::Broken(SETTINGS, why));
                FileNow::Broken
            }
            Ok(read) => {
                if !self.about.is_visit {
                    switches = read.switches;
                }
                let notes = read.notes.into_iter();
                says.extend(notes.map(|note| Sentence::Line(SETTINGS, note)));
                FileNow::<Known>::Says {
                    what: read.known,
                    checksum: checksum(&settings.text),
                    is_in_a_version: is_in_a_version(SETTINGS),
                    is_whole: read.is_whole,
                }
            }
        };
        let settings_now = match is_silent(&settings.text) && settings.broken.is_none() {
            true => FileNow::Silent,
            false => settings_now,
        };
        let bookmarks_now = match read_bookmarks(&bookmarks.text) {
            _ if bookmarks.broken.is_some() => FileNow::Broken,
            _ if is_blank(&bookmarks.text) => FileNow::Silent,
            Err(why) => {
                says.push(Sentence::Broken(BOOKMARKS, why));
                FileNow::Broken
            }
            Ok(read) => {
                let notes = read.notes.into_iter();
                says.extend(notes.map(|note| Sentence::Line(BOOKMARKS, note)));
                FileNow::<Tree>::Says {
                    what: read.tree,
                    checksum: checksum(&bookmarks.text),
                    is_in_a_version: is_in_a_version(BOOKMARKS),
                    is_whole: read.is_whole,
                }
            }
        };
        Ok(Sight {
            switches,
            settings: settings_now,
            bookmarks: bookmarks_now,
            firefox,
            sign_in: self.about.sign_in.into(),
            is_visit: self.about.is_visit,
        })
    }

    /// Both files and the memory, each on the disk before the next. `false`: somebody is writing into one of them right now.
    fn write(
        &mut self,
        settings: &Text,
        bookmarks: &Text,
        decision: &mut Decision,
        goal: &Goal,
        now: Option<&FirefoxNow>,
    ) -> Result<bool, Wrote> {
        let new_settings = match decision.settings.is_empty() {
            true => None,
            false => {
                let new = write(&settings.text, &decision.settings);
                Some(new.map_err(|_| Wrote::TooLong(SETTINGS))?)
            }
        };
        let new_bookmarks = match &decision.bookmarks {
            None => None,
            Some(tree) => {
                let new = write_bookmarks(&bookmarks.text, tree);
                Some(new.map_err(|_| Wrote::TooLong(BOOKMARKS))?)
            }
        };
        if let Some(text) = &new_settings {
            decision.wrote_settings(&checksum(text));
        }
        if let Some(text) = &new_bookmarks {
            decision.wrote_bookmarks(&checksum(text));
        }
        if new_settings.is_some() || new_bookmarks.is_some() {
            self.save(decision.first.clone())?;
            (self.about.before_writing)();
            if let Some(new) = new_settings {
                if !settings.is_same(&self.profile, limits::SETTINGS_FILE)? {
                    return Ok(false);
                }
                settings.write(&self.profile, &new)?;
                self.looked.changed.settings = true;
                self.looked.commits_itself.settings |= decision.commits_itself.settings;
            }
            if let Some(new) = new_bookmarks {
                if !bookmarks.is_same(&self.profile, limits::BOOKMARKS_FILE)? {
                    return Ok(false);
                }
                bookmarks.write(&self.profile, &new)?;
                self.looked.changed.bookmarks = true;
                self.looked.commits_itself.bookmarks |= decision.commits_itself.bookmarks;
            }
        }
        if let (Goal::Here(target), Some(now)) = (goal, now) {
            let before = self.memory.seen.get(&now.folder).map(|seen| &seen.files);
            let is_new = |(name, stamp): &(&String, &_)| {
                before.and_then(|before| before.get(*name)) != Some(*stamp)
            };
            if only_files_differ(&self.memory, &decision.then, &now.folder) && now.is_running {
                return Ok(true);
            }
            let names = now.files.iter().filter(is_new);
            let names = names.map(|(name, _)| name.clone());
            sync(&target.folder, names).map_err(Failure::io(&now.folder))?;
            self.save_for(target, decision.then.clone())?;
            return Ok(true);
        }
        self.save(decision.then.clone())?;
        Ok(true)
    }
}

/// Firefox saves its settings every now and then without any news. Nobody has to write that down, because the next look finds out the same.
fn only_files_differ(old: &Memory, new: &Memory, folder: &str) -> bool {
    let without = |memory: &Memory| {
        let mut memory = memory.clone();
        if let Some(seen) = memory.seen.get_mut(folder) {
            seen.files.clear();
        }
        memory
    };
    without(old) == without(new)
}

/// Why nothing was written.
enum Wrote {
    TooLong(&'static str),
    Failed(Failure),
}

impl From<Failure> for Wrote {
    fn from(failure: Failure) -> Wrote {
        Wrote::Failed(failure)
    }
}

/// A Firefox that isn't there yet, with a name as Firefox makes them.
fn new_one() -> Result<FirefoxNow> {
    const NAMES: &str = "/proc/sys/kernel/random/uuid";
    let name = std::fs::read_to_string(NAMES).map_err(Failure::io(NAMES))?;
    Ok(FirefoxNow {
        folder: format!("{}.default", &name[..8]),
        bookmarks: Some(Default::default()),
        ..FirefoxNow::default()
    })
}
