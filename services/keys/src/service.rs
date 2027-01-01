//! Open or closed: the sign-in, the lock, the sign-out, a new password, and what no password opens any more.
//!
//! **Two rules.** Nobody may be locked out by this, so everything that goes wrong here ends with a state that says so, and never with the
//! end of the service. And nothing may be lost: a key is only made where nothing is, and it counts only once what opens it is on the disk.

use crate::away::{self, Away};
use crate::core::{Here, Open};
use crate::desk::Desk;
use crate::disk::{self, Disk};
use crate::guard::Asks;
use crate::one_password::Part;
use crate::own::{HERE, Own};
use crate::saved::Saved;
use crate::shelf::Shelf;
use crate::slots::{Halves, Key, Slots, Stretched, Unusable, random, seal, unseal};
use crate::travel;
use doma_keys::one_password::Standing;
use doma_keys::{AddOn, Event, Feed, Refusal, Runs, Secret, State, Status, Travel};
use doma_vault::{Access, Drawer, RecoveryKey, Set, Vault, VaultKey, twice};
use jiff::Timestamp;
use rustix::fs::FileType;
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zeroize::Zeroizing;

const SLOTS: &str = "slots.json";
/// The last [`Setup::add_on_mark`] that has shown it.
const ADD_ON: &str = "add-on";
const LAST_SLOTS: &str = "slots.last.json";
/// Nothing, sealed with the main key. It tells whether a key is the right one.
const CHECK: &str = "check";
const FOR_THE_WORDS: &str = "for-the-words";
const SET: &str = "set";

/// The names on the shelf of systemd.
const OPEN: &str = "open";
/// The same, and there was a desk. Then the next one has to come soon.
const OPEN_WITH_DESK: &str = "open-with-desk";
const APPS: &str = "apps";
const NAMES: &str = "names";
const TYPED: &str = "typed";

const NEWER: &str = "A newer Doma has changed what opens Doma Keys, and this one can't read that.";

const NO_GUARD: &str =
    "The part of Doma that asks you isn't there, so nobody gets anything from Doma Keys.";

/// How it was set up.
#[derive(Debug, Clone)]
pub struct Setup {
    /// The account of the owner.
    pub owner: String,
    pub owner_id: u32,
    /// The name of this computer, for the others.
    pub computer: String,
    /// Which start of the computer this is.
    pub boot: String,
    pub folder: PathBuf,
    /// `keys.close-with-screen`
    pub closes_with_screen: bool,
    /// What this system has for Firefox.
    pub add_on: AddOn,
    /// Which add-on Firefox loads at its start, and which Firefox. Each new pair has to show first that it goes together, and is
    /// [`AddOn::NotYet`] until then. Empty if Mozilla has signed it.
    pub add_on_mark: String,
    pub times: Times,
}

/// How long things may take.
#[derive(Debug, Clone, Copy)]
pub struct Times {
    /// For windows with something half typed.
    pub drafts: Duration,
    /// Until the next desk comes.
    pub desk: Duration,
    /// Until a password that somebody has signed in with is here. PAM hands it over before the desk comes.
    pub signs_in: Duration,
    /// How long the password of a sign-in stays, for what is in oo7's files.
    pub password: Duration,
    /// After the last session. PAM hands over the password before logind knows of the session that belongs to it, and the one from before can
    /// end just then.
    pub ended: Duration,
    /// Somebody has opened it, and no session has come: PAM has said yes, and the session couldn't start.
    pub no_session: Duration,
    /// Until the entries of the other computers are here. They can have something newer that 1Password doesn't know.
    pub others: Duration,
    /// What a wrong password costs after three of them. Each further one takes twice as long, up to [`Times::LONGEST_WAIT`] of these.
    pub wrong: Duration,
}

impl Times {
    const LONGEST_WAIT: u32 = 64;
}

impl Default for Times {
    fn default() -> Times {
        Times {
            drafts: Duration::from_secs(1),
            desk: Duration::from_secs(10),
            signs_in: Duration::from_secs(5),
            password: Duration::from_secs(120),
            ended: Duration::from_secs(3),
            no_session: Duration::from_secs(120),
            others: Duration::from_secs(20),
            wrong: Duration::from_millis(500),
        }
    }
}

/// Who types a password to unlock it. Each has a count of its own, so nobody can hold up the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typer {
    /// The lock screen. PAM has said yes to it already.
    Screen,
    Window,
    Terminal,
}

/// What is in memory while the entries are open.
pub(crate) struct People {
    main: Key,
    pub(crate) open: Open,
    own: Arc<Own>,
}

pub(crate) struct Inside {
    /// The state as long as the entries are closed and nobody is trying a password.
    rest: State,
    opening: usize,
    pub(crate) problem: String,
    pub(crate) travel: Travel,
    slots: Slots,
    last: Slots,
    /// The disk has [`Inside::slots`] just like that.
    is_whole: bool,
    /// A newer Doma has written the slots. They stay as they are.
    is_newer: bool,
    /// The account has this password, and nothing here opens with it yet.
    typed: Option<Stretched>,
    /// Of the last sign-in, for the files of oo7. Whoever tries it takes it.
    pub(crate) password: Option<Secret>,
    pub(crate) people: Option<People>,
    pub(crate) saved: Option<Saved>,
    pub(crate) away: Away,
    /// It is being closed, and this is the number of that.
    closing: Option<u64>,
    turn: u64,
    /// How often the screen was locked. Whoever tries a password meanwhile doesn't leave it open.
    locks: u64,
    /// What somebody has typed is worth one sign-in.
    pub(crate) spent: VecDeque<(i32, u64)>,
    pub(crate) runs: Runs,
    /// What the window got to see in the last minute.
    pub(crate) shown: VecDeque<(Instant, doma_keys::Id)>,
    /// When a program has locked it last.
    locked_by_program: Option<Instant>,
}

pub struct Service {
    pub setup: Setup,
    pub(crate) disk: Disk,
    pub(crate) guard: Asks,
    pub(crate) desk: Desk,
    shelf: Shelf,
    inside: Mutex<Inside>,
    rings: Condvar,
    /// Argon2 takes 64 MB, so one password after the other.
    trying: Mutex<()>,
    /// How many wrong ones in a row, for the window and for the terminal.
    wrong: [Mutex<u32>; 2],
    feeds: Mutex<Vec<Arc<Feed>>>,
    /// It is another state than before, or there is no desk any more. `lock.rs` looks who has a session.
    pub(crate) news: Notify,
    /// Something is allowed behind the locked screen, and `lock.rs` has a clock for that.
    pub(crate) covers: Notify,
    /// For `lock.rs`: connections to the session bus.
    buses: UnboundedSender<OwnedFd>,
    /// How often somebody has signed in or opened it.
    opened: AtomicU64,
    /// The add-on has been here since this has started, or this very one has come with a start of Firefox before.
    pub(crate) has_add_on: AtomicBool,
    /// Keeps it the same as 1Password.
    pub one_password: Part,
    me: Weak<Service>,
}

/// Somebody is trying a password. Whoever wants an entry waits for that.
pub struct Trying {
    service: Arc<Service>,
    /// [`Inside::locks`] when they began.
    locks: u64,
}

impl Drop for Trying {
    fn drop(&mut self) {
        self.service.inside().opening -= 1;
        self.service.rings.notify_all();
    }
}

/// What is on the disk to open it with.
struct Found {
    rest: State,
    slots: Slots,
    last: Slots,
    is_whole: bool,
    is_newer: bool,
    problem: String,
}

fn look(disk: &Disk) -> Found {
    let mut found = Found {
        rest: State::Damaged,
        slots: Slots::default(),
        last: Slots::default(),
        is_whole: false,
        is_newer: false,
        problem: String::new(),
    };
    let read = |name| {
        disk.read(name)
            .map(|bytes| bytes.map(|bytes| Slots::read(&bytes)))
    };
    let there = read(SLOTS).and_then(|first| Ok((first, read(LAST_SLOTS)?, disk.is_untouched()?)));
    match there {
        Err(e) => found.problem = disk::why(&e),
        Ok((_, _, true)) => found.rest = State::New,
        Ok((first, last, false)) => {
            found.last = last.and_then(Result::ok).unwrap_or_default();
            match first {
                Some(Ok(slots)) => {
                    found.slots = slots;
                    found.is_whole = true;
                }
                Some(Err(Unusable::Newer)) => {
                    found.is_newer = true;
                    found.problem = NEWER.into();
                }
                // The last good one is beside it.
                Some(Err(Unusable::Damaged)) | None => {}
            }
            if !(found.slots.is_empty() && found.last.is_empty()) {
                found.rest = State::Locked;
            }
        }
    }
    found
}

pub fn now() -> u64 {
    u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0)
}

fn from_vault(error: doma_vault::Error) -> String {
    match &error {
        doma_vault::Error::Io { error, .. } => disk::why(error),
        _ => error.to_string(),
    }
}

/// The sentence for whoever wanted to change something.
pub(crate) fn refused(error: doma_vault::Error) -> Refusal {
    match error {
        doma_vault::Error::Gone => Refusal::NoSuchEntry,
        error => Refusal::Other(from_vault(error)),
    }
}

impl Service {
    /// `kept` is what systemd has held while no service was there.
    pub fn new(
        setup: Setup,
        guard: Asks,
        shelf: Shelf,
        kept: Vec<(String, OwnedFd)>,
    ) -> std::io::Result<(Arc<Service>, UnboundedReceiver<OwnedFd>)> {
        let disk = Disk::at(&setup.folder)?;
        let found = look(&disk);
        let mark = disk.read(ADD_ON).ok().flatten().unwrap_or_default();
        let has_add_on = !mark.is_empty() && mark == setup.add_on_mark.as_bytes();
        let one_password = Part::new()?;
        let (buses, comes) = unbounded_channel();
        let service = Arc::new_cyclic(|me| Service {
            me: me.clone(),
            opened: AtomicU64::new(0),
            has_add_on: AtomicBool::new(has_add_on),
            one_password,
            buses,
            covers: Notify::new(),
            setup,
            disk,
            guard,
            shelf,
            desk: Desk::default(),
            inside: Mutex::new(Inside {
                rest: found.rest,
                opening: 0,
                problem: found.problem,
                travel: Travel::default(),
                slots: found.slots,
                last: found.last,
                is_whole: found.is_whole,
                is_newer: found.is_newer,
                typed: None,
                password: None,
                people: None,
                saved: None,
                away: Away::default(),
                closing: None,
                turn: 0,
                locks: 0,
                spent: VecDeque::new(),
                runs: Runs::default(),
                shown: VecDeque::new(),
                locked_by_program: None,
            }),
            rings: Condvar::new(),
            trying: Mutex::default(),
            wrong: Default::default(),
            feeds: Mutex::default(),
            news: Notify::new(),
        });
        service.take_up(kept);
        Ok((service, comes))
    }

    /// What the service before this one had open.
    fn take_up(&self, kept: Vec<(String, OwnedFd)>) {
        let key = |bytes: &[u8]| Some(Key::new(bytes.try_into().ok()?));
        let mut inside = self.inside();
        let mut had_desk = false;
        for (name, file) in kept {
            let bytes = match crate::shelf::read(file) {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!("\"{name}\" from the shelf can't be read: {e}");
                    continue;
                }
            };
            match name.as_str() {
                TYPED => {
                    inside.typed = Stretched::from_bytes(&bytes);
                    if inside.rest == State::Locked {
                        inside.rest = State::OtherPassword;
                    }
                }
                NAMES => inside.away.keys = serde_json::from_slice(&bytes).unwrap_or_default(),
                APPS => {
                    if let Some(key) = key(&bytes) {
                        self.open_apps(&mut inside, &key);
                    }
                }
                OPEN | OPEN_WITH_DESK => {
                    had_desk = name == OPEN_WITH_DESK;
                    match key(&bytes).filter(|main| self.is_main(main)) {
                        Some(main) => self.open_all(&mut inside, main, None),
                        // Somebody has put something else into the folder meanwhile.
                        None => self.shelf.take_away(&name),
                    }
                }
                other => {
                    // From a newer Doma. Nobody would ever take it away, and the sign-out has to leave nothing.
                    tracing::warn!("Nobody knows \"{other}\" from the shelf.");
                    self.shelf.take_away(other);
                }
            }
        }
        let is_open = inside.people.is_some();
        drop(inside);
        if is_open {
            tracing::info!("It was open, and it is open again.");
            if had_desk {
                self.waits_for_desk(None);
            }
        }
    }

    fn is_main(&self, main: &Key) -> bool {
        let check = self.disk.read(CHECK).ok().flatten();
        check.is_some_and(|check| unseal(main, CHECK.as_bytes(), &check).is_some())
    }

    /// For what goes on in another thread.
    fn me(&self) -> Arc<Service> {
        self.me.upgrade().expect("somebody has it to call this")
    }

    pub(crate) fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- Who hears of it ----

    pub(crate) fn feeds(&self) -> MutexGuard<'_, Vec<Arc<Feed>>> {
        self.feeds.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn tell(&self, event: &Event) {
        self.feeds().retain(|feed| feed.send(event.clone()));
    }

    /// It has opened, or it closes.
    pub(crate) fn one_password_follows(&self) {
        let own = {
            let inside = self.inside();
            let people = inside.people.as_ref();
            let people = people.filter(|_| inside.closing.is_none());
            people.map(|people| people.own.clone())
        };
        self.one_password.follows(own);
    }

    pub(crate) fn tell_state(&self) {
        self.one_password_follows();
        let status = self.status();
        // It opens as if all were well, and a balloon from before would go and come back with each unlock.
        if status.one_password != Standing::Same || self.one_password.has_looked() {
            self.desk
                .hears_of_1password(&status, || self.one_password.may_tell());
        }
        self.tell(&Event::Status(status));
        self.tell(&Event::Changed);
        self.rings.notify_all();
        self.news.notify_one();
    }

    pub fn status(&self) -> Status {
        let mut status = self.inside().status(&self.setup.computer);
        status.one_password = self.one_password.standing();
        status.add_on = self.add_on();
        if status.problem.is_empty() && self.guard.is_away() {
            status.problem = NO_GUARD.into();
        }
        status
    }

    /// Somebody can have put it into a Firefox that takes others, too.
    pub(crate) fn add_on(&self) -> AddOn {
        match self.setup.add_on {
            AddOn::NotYet if self.has_add_on.load(Ordering::Relaxed) => AddOn::There,
            add_on => add_on,
        }
    }

    /// Firefox has started with it.
    pub(crate) fn keep_add_on(&self) {
        let mark = self.setup.add_on_mark.as_bytes();
        let is_kept = || matches!(self.disk.read(ADD_ON), Ok(Some(kept)) if kept == mark);
        // Alone in the folder, it would look like entries that nobody can open. The next start of Firefox comes.
        if mark.is_empty() || is_kept() || self.disk.is_untouched().unwrap_or(true) {
            return;
        }
        if let Err(why) = self.disk.write(ADD_ON, mark) {
            tracing::warn!("The start of Firefox isn't kept: {why}");
        }
    }

    // ---- Opening ----

    /// From now on, whoever asks waits for the answer. Before [`Service::signed_in`], which takes its time.
    pub fn begins(&self) -> Trying {
        let mut inside = self.inside();
        inside.opening += 1;
        Trying {
            service: self.me(),
            locks: inside.locks,
        }
    }

    /// Somebody has signed in with this password, and PAM says that it is right. Takes about half a second.
    pub fn signed_in(&self, trying: Trying, password: &[u8]) -> State {
        // The session for it is on its way, also if everything was still open from the one before.
        self.opened.fetch_add(1, Ordering::Relaxed);
        self.news.notify_one();
        // With a desktop, or something open from before, this can be SSH, or somebody in front of a locked screen.
        let is_new = !self.desk.is_there() && !self.has_something_open();
        if !self.desk.is_there() {
            self.desk.next_session();
        }
        self.keep_for_old_files(password);
        let state = self.attempt(password, true);
        match state {
            State::Open => {
                if is_new {
                    self.one_password.has_signed_in();
                }
                self.arrives(password);
            }
            // The password is right, and the disk is full. The window says so.
            State::New | State::Locked => self.desk.open_soon(),
            _ => {}
        }
        self.has_tried(state, trying);
        state
    }

    /// The files of oo7 open with the password of the sign-in, and come with the desk.
    fn keep_for_old_files(&self, password: &[u8]) {
        let Ok(text) = std::str::from_utf8(password) else {
            return;
        };
        self.inside().password = Some(Secret::new(text));
        let service = self.me();
        let patience = self.setup.times.password;
        std::thread::spawn(move || {
            std::thread::sleep(patience);
            service.inside().password = None;
        });
    }

    /// They came at a moment when no password was at hand, such as after an update.
    fn open_old_files(&self, password: &[u8]) {
        let mut inside = self.inside();
        if let Some(saved) = inside.saved.as_mut().filter(|saved| saved.old.waits())
            && let Ok(text) = std::str::from_utf8(password)
            && let Err(e) = saved.take_old(Vec::new(), Some(&Secret::new(text)))
        {
            tracing::warn!("What oo7 has can't be taken over: {e}");
        }
    }

    /// The setup of this computer has left something for the first sign-in, because the owner has typed the 24 words there.
    fn arrives(&self, password: &[u8]) {
        let file = match self.disk.read(disk::ARRIVE) {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("What the setup has left can't be read: {e}");
                return;
            }
        };
        let mut inside = self.inside();
        let Some(people) = &mut inside.people else {
            return;
        };
        match travel::arrive(&mut people.open, &file, password) {
            Ok(()) => {
                self.keep_for_the_words(&mut inside);
                inside.has_changed();
                if let Err(e) = self.disk.remove(disk::ARRIVE) {
                    tracing::warn!("What the setup has left stays: {e}");
                }
                tracing::info!("The entries of the other computers have arrived.");
            }
            // Somebody has typed the words here meanwhile, so everything of it comes from the repository. Otherwise each sign-in would say
            // again that it doesn't open.
            Err(e) if matches!(people.open.vault.access(), Ok(Access::Allowed { .. })) => {
                tracing::info!("What the setup has left isn't needed any more: {e}");
                if let Err(e) = self.disk.remove(disk::ARRIVE) {
                    tracing::warn!("What the setup has left stays: {e}");
                }
            }
            // The file stays, and the owner can type the words here.
            Err(e) => {
                tracing::warn!("What the setup has left doesn't open: {e}");
                inside.problem = format!("{e} Type your 24 words under Tools › Computers….");
            }
        }
    }

    /// Somebody has typed it to unlock this. Wrong ones take longer and longer.
    pub fn unlock(&self, typer: Typer, password: &[u8]) -> State {
        let trying = self.begins();
        let count = match typer {
            Typer::Screen => None,
            Typer::Window => Some(&self.wrong[0]),
            Typer::Terminal => Some(&self.wrong[1]),
        };
        let mut wrong = count.map(|count| count.lock().unwrap_or_else(PoisonError::into_inner));
        if let Some(wrong) = &wrong
            && **wrong >= 3
        {
            let times = 1_u32
                .checked_shl(**wrong - 3)
                .unwrap_or(Times::LONGEST_WAIT);
            // Those who only wait for an entry go on meanwhile.
            self.inside().opening -= 1;
            self.rings.notify_all();
            std::thread::sleep(self.setup.times.wrong * times.min(Times::LONGEST_WAIT));
            self.inside().opening += 1;
        }
        let is_first = self.inside().saved.is_none();
        let state = self.attempt(password, typer == Typer::Screen);
        if state == State::Open {
            if is_first {
                self.keep_for_old_files(password);
            }
            self.open_old_files(password);
        }
        if let Some(wrong) = &mut wrong {
            **wrong = match state {
                State::Open => 0,
                _ => wrong.saturating_add(1),
            };
        }
        self.has_tried(state, trying);
        state
    }

    /// The same for the lock screen, and it goes on in another thread. Whoever wants an entry waits from now on.
    pub fn screen_is_unlocked(&self, password: Secret) {
        let trying = self.begins();
        let service = self.me();
        std::thread::spawn(move || {
            let begun = Instant::now();
            let state = service.unlock(Typer::Screen, password.reveal().as_bytes());
            drop(trying);
            tracing::info!(
                "The screen is unlocked: {state:?}, after {} ms",
                begun.elapsed().as_millis()
            );
        });
    }

    fn has_tried(&self, state: State, trying: Trying) {
        // Such as right after they have signed in.
        let was_locked = self.inside().locks != trying.locks;
        drop(trying);
        self.tell_state();
        if state == State::Open {
            self.desk.is_right();
        }
        match state {
            State::Open if was_locked => self.lock(),
            // The other computers may have done something meanwhile.
            State::Open => {
                self.tell(&Event::Look);
                self.old_files_may_go();
            }
            State::OtherPassword | State::Damaged => self.desk.open_soon(),
            _ => {}
        }
    }

    /// `is_certain`: PAM has said yes to it. Otherwise it is what somebody claims, and it makes nothing.
    fn attempt(&self, password: &[u8], is_certain: bool) -> State {
        let _one = self.trying.lock().unwrap_or_else(PoisonError::into_inner);
        let (slots, last, typed, main, rest) = {
            let inside = self.inside();
            let main = inside.people.as_ref().map(|people| people.main.clone());
            (
                inside.slots.clone(),
                inside.last.clone(),
                inside.typed.clone(),
                main,
                inside.rest,
            )
        };
        if main.is_none() && rest == State::New {
            return match is_certain {
                true => self.make(Stretched::new(password)),
                false => State::New,
            };
        }
        let found = slots.open(password).map(|(key, at)| (key, at, false));
        let found = found.or_else(|| {
            let (key, at) = last.open(password)?;
            Some((key, at, true))
        });
        let Some((key, mut at, is_earlier)) = found else {
            if !is_certain {
                return self.inside().state_after();
            }
            // The account has another password than this. While it is open, that is all there is to know.
            let typed = Stretched::new(password);
            let mut inside = self.inside();
            return match main.filter(|_| inside.people.is_some()) {
                Some(main) => {
                    self.keep_new(&mut inside, typed, &main);
                    inside.closing = None;
                    State::Open
                }
                None => {
                    self.waits(&mut inside, typed);
                    inside.rest
                }
            };
        };
        let mut new = slots.clone();
        if slots.is_empty() {
            // The file is gone or broken, and the last good one takes its place.
            new = last;
        } else if is_earlier && is_certain {
            new.take_over(&last, at);
            at = 0;
        }
        // The one that was changed while this was closed. It gets a slot of its own now.
        let typed = typed.filter(|_| !is_certain);
        match (&typed, is_certain) {
            (Some(typed), _) => new.add(typed, &key, &self.setup.boot),
            (None, true) => new.settle(at, &self.setup.boot),
            (None, false) => {}
        }
        let mut inside = self.inside();
        inside.problem.clear();
        if new != slots || !inside.is_whole {
            if self.write_slots(&mut inside, new) {
                inside.typed = None;
                self.shelf.take_away(TYPED);
            }
        } else if inside.typed.take().is_some() {
            self.shelf.take_away(TYPED);
        }
        if is_certain && inside.is_whole && inside.last != inside.slots {
            let bytes = inside.slots.to_bytes();
            match self.disk.write(LAST_SLOTS, &bytes) {
                Ok(()) => inside.last = inside.slots.clone(),
                Err(e) => inside.problem = disk::why(&e),
            }
        }
        inside.closing = None;
        if inside.people.is_none() {
            self.open_all(&mut inside, key, None);
        }
        inside.state_after()
    }

    /// `false` if the disk hasn't got it. In memory it counts anyway.
    fn write_slots(&self, inside: &mut Inside, new: Slots) -> bool {
        let written = match inside.is_newer {
            true => Err(std::io::Error::other(NEWER)),
            false => self.disk.write(SLOTS, &new.to_bytes()),
        };
        inside.is_whole = written.is_ok();
        inside.slots = new;
        if let Err(e) = &written {
            tracing::warn!("What opens Doma Keys can't be written: {e}");
            inside.problem = match inside.is_newer {
                true => NEWER.into(),
                false => disk::why(e),
            };
        }
        written.is_ok()
    }

    /// Another slot for a password of the account.
    fn keep_new(&self, inside: &mut Inside, typed: Stretched, main: &Key) {
        let mut new = inside.slots.clone();
        new.add(&typed, main, &self.setup.boot);
        match self.write_slots(inside, new) {
            true => {
                inside.problem.clear();
                inside.typed = None;
                self.shelf.take_away(TYPED);
            }
            // It gets another chance when the screen locks, or once somebody unlocks this.
            false => self.waits(inside, typed),
        }
    }

    fn waits(&self, inside: &mut Inside, typed: Stretched) {
        self.shelf.put(TYPED, &typed.to_bytes());
        inside.typed = Some(typed);
        // Its session is on its way, too.
        self.opened.fetch_add(1, Ordering::Relaxed);
        if inside.rest == State::Locked {
            inside.rest = State::OtherPassword;
        }
    }

    /// The first one of this computer. **`slots.json` is on the disk before anything is sealed with this key.** Otherwise a full disk or a
    /// power cut would leave passwords of apps that nobody can ever open.
    fn make(&self, typed: Stretched) -> State {
        let main = Key::new(random());
        let mut slots = Slots::default();
        slots.add(&typed, &main, &self.setup.boot);
        let mut inside = self.inside();
        // Whatever has come in since the start of the service.
        let is_untouched = self.disk.is_untouched();
        if !is_untouched.as_ref().is_ok_and(|untouched| *untouched) {
            inside.rest = State::Damaged;
            inside.problem = is_untouched
                .err()
                .map(|e| disk::why(&e))
                .unwrap_or_default();
            return inside.rest;
        }
        inside.problem.clear();
        // Nor may the disk get full after the first of its files.
        if let Err(e) = self.disk.has_room() {
            inside.problem = disk::why(&e);
            return inside.rest;
        }
        if !self.write_slots(&mut inside, slots) {
            inside.slots = Slots::default();
            return inside.rest;
        }
        inside.rest = State::Locked;
        inside.typed = None;
        self.shelf.take_away(TYPED);
        let last = inside.slots.to_bytes();
        if self.disk.write(LAST_SLOTS, &last).is_ok() {
            inside.last = inside.slots.clone();
        }
        self.open_all(&mut inside, main, None);
        tracing::info!("Doma Keys is new here.");
        inside.state_after()
    }

    /// Opens both halves. What doesn't open is in the state afterwards.
    ///
    /// With the 24 words, the entries open also if their key is lost.
    fn open_all(&self, inside: &mut Inside, main: Key, words: Option<&RecoveryKey>) {
        let halves = Halves::of(&main);
        if !self.is_main(&main)
            && let Err(e) = self.disk.write(CHECK, &seal(&main, CHECK.as_bytes(), b""))
        {
            inside.problem = disk::why(&e);
        }
        if inside.saved.is_none() {
            self.open_apps(inside, &halves.apps);
        }
        let own = Arc::new(Own::new(self.disk.clone(), &halves.people));
        match self.open_people(&own, words) {
            Ok(mut open) => {
                let away = std::mem::take(&mut inside.away);
                open.comes_back(away);
                inside.travel = travel::status(&open);
                inside.rest = State::Locked;
                let mut people = People { main, open, own };
                if let Err(e) = people.write_here() {
                    inside.problem = disk::why(&e);
                }
                self.keep_open(&people);
                self.opened.fetch_add(1, Ordering::Relaxed);
                if !twice::are_same(self.disk.folder(), FOR_THE_WORDS) {
                    // The words would find out years later.
                    people.open.here.for_the_words.clear();
                }
                inside.people = Some(people);
                self.keep_for_the_words(inside);
            }
            Err(problem) => {
                tracing::error!("The entries can't be opened: {problem}");
                // Nobody has to type 24 words because a disk is full.
                (inside.rest, inside.problem) = match self.disk.has_room() {
                    Ok(()) => (State::Damaged, problem),
                    Err(e) => (State::Locked, disk::why(&e)),
                };
                self.shelf.put(APPS, halves.apps.as_slice());
            }
        }
        self.shelf.take_away(NAMES);
    }

    /// On the shelf, so that nobody has to type anything after an update of the service or after a crash.
    fn keep_open(&self, people: &People) {
        let (name, other) = match self.desk.is_there() {
            true => (OPEN_WITH_DESK, OPEN),
            false => (OPEN, OPEN_WITH_DESK),
        };
        self.shelf.put(name, people.main.as_slice());
        self.shelf.take_away(other);
        self.shelf.take_away(APPS);
    }

    fn open_apps(&self, inside: &mut Inside, key: &Key) {
        let key = VaultKey::from_bytes(key.clone());
        match Saved::open(self.disk.folder(), key, &self.setup.computer) {
            Ok(saved) => inside.saved = Some(saved),
            Err(e) => {
                tracing::error!("The passwords of apps can't be opened: {e}");
                inside.problem = disk::why(&e);
            }
        }
    }

    fn open_people(&self, own: &Arc<Own>, words: Option<&RecoveryKey>) -> Result<Open, String> {
        let set = self.disk.path(SET);
        let (drawer, computer): (Arc<dyn Drawer>, _) = (own.clone(), &self.setup.computer);
        // A power cut right after `slots.json` leaves nothing else, and then this makes the rest now.
        let vault = match (Vault::begin(&set, drawer.clone(), computer), words) {
            (Err(_), Some(words)) => Vault::again(&set, drawer, computer, words, now()),
            (vault, _) => vault,
        };
        let vault = vault.map_err(from_vault)?;
        let here = own.read(HERE).unwrap_or_else(|e| {
            // When something was used last isn't worth a closed vault.
            tracing::warn!("What only this computer knows is lost: {e}");
            None
        });
        let here: Option<Here> = here.and_then(|text| serde_json::from_slice(&text).ok());
        let mut open = Open {
            vault,
            here: here.unwrap_or_default(),
        };
        travel::tidy(&mut open, now());
        Ok(open)
    }

    /// The account has another password. Only root says that.
    pub fn changed(&self, password: &[u8]) {
        {
            let _one = self.trying.lock().unwrap_or_else(PoisonError::into_inner);
            let slots = self.inside().slots.clone();
            // The same one again would push out the one before.
            let is_known = slots.open(password).is_some_and(|(_, at)| at == 0);
            let is_new = self.inside().rest == State::New;
            if is_known {
                // Somebody has changed it back. What the account had meanwhile must not open this.
                let mut inside = self.inside();
                // Otherwise the disk was full, and this is the very one that still has to get there.
                if inside.is_whole && inside.typed.take().is_some() {
                    self.shelf.take_away(TYPED);
                }
                if inside.rest == State::OtherPassword {
                    inside.rest = State::Locked;
                }
            } else if !is_new {
                let typed = Stretched::new(password);
                let mut inside = self.inside();
                let main = inside.people.as_ref().map(|people| people.main.clone());
                match main {
                    Some(main) => self.keep_new(&mut inside, typed, &main),
                    None => self.waits(&mut inside, typed),
                }
            }
        }
        self.tell_state();
    }

    // ---- Closing ----

    /// The screen is locked. With `keys.close-with-screen = false`, that is nobody's business here.
    pub fn screen_is_locked(&self) {
        if self.setup.closes_with_screen {
            self.lock();
        }
    }

    /// Closes the entries, and leaves the passwords of apps and what a permission still covers. Takes a second, and more if the guard
    /// doesn't answer.
    pub fn lock(&self) {
        let turn = {
            let mut inside = self.inside();
            inside.locks += 1;
            if inside.people.is_none() || inside.closing.is_some() {
                return;
            }
            inside.turn += 1;
            inside.closing = Some(inside.turn);
            inside.turn
        };
        // Before anything else, because there is a password in the memory of another program, too.
        self.one_password_follows();
        self.desk.close_all();
        if !self.feeds().is_empty() {
            self.tell(&Event::Closing);
            std::thread::sleep(self.setup.times.drafts);
        }
        let allowed = self.guard.allowed().unwrap_or_else(|e| {
            tracing::warn!("Nobody knows what is allowed, so everything closes: {e}");
            Vec::new()
        });
        {
            let mut inside = self.inside();
            // Somebody has unlocked it again.
            if inside.closing != Some(turn) {
                return;
            }
            inside.closing = None;
            let Some(mut people) = inside.people.take() else {
                return;
            };
            if let Some(typed) = inside.typed.clone() {
                self.keep_new(&mut inside, typed, &people.main);
            }
            inside.away = Away::of(&people.open, &allowed);
            inside.away.travel = travel::closing(&mut people.open);
            let halves = Halves::of(&people.main);
            if inside.saved.is_some() {
                self.shelf.put(APPS, halves.apps.as_slice());
            }
            self.shelf.put(NAMES, &away::names(&inside.away.keys));
            self.shelf.take_away(OPEN);
            self.shelf.take_away(OPEN_WITH_DESK);
            inside.runs.clear();
            inside.password = None;
            inside.rest = match inside.typed.is_some() {
                true => State::OtherPassword,
                false => State::Locked,
            };
        }
        tracing::info!("Locked");
        self.tell_state();
        self.covers.notify_one();
    }

    /// A program may do that, but not again and again, or nobody could work.
    pub fn locked_by_program(&self) -> Result<(), Refusal> {
        const NOT_AGAIN: Duration = Duration::from_secs(10 * 60);
        let mut inside = self.inside();
        let last = inside.locked_by_program;
        if last.is_some_and(|last| last.elapsed() < NOT_AGAIN) {
            return Err(Refusal::TooOften);
        }
        inside.locked_by_program = Some(Instant::now());
        drop(inside);
        self.lock();
        Ok(())
    }

    /// The last session of the owner has ended. Nothing stays, not even what apps have saved.
    pub fn signed_out(&self) {
        {
            let mut inside = self.inside();
            inside.people = None;
            inside.saved = None;
            inside.away = Away::default();
            inside.typed = None;
            inside.password = None;
            inside.closing = None;
            inside.spent.clear();
            inside.runs.clear();
            inside.shown.clear();
            if inside.rest == State::OtherPassword {
                inside.rest = State::Locked;
            }
        }
        for name in [OPEN, OPEN_WITH_DESK, APPS, NAMES, TYPED] {
            self.shelf.take_away(name);
        }
        self.desk.close_all();
        self.desk.next_session();
        tracing::info!("Signed out");
        self.tell_state();
    }

    /// Another number as soon as somebody has opened it again.
    pub fn times_opened(&self) -> u64 {
        self.opened.load(Ordering::Relaxed)
    }

    /// Whether anything here is worth closing at the sign-out.
    pub fn has_something_open(&self) -> bool {
        let inside = self.inside();
        inside.people.is_some() || inside.saved.is_some() || inside.typed.is_some()
    }

    /// The part on the desktop has come, with one or two connections to the session bus and then the files of oo7.
    pub(crate) fn desk_comes(&self, mut files: Vec<OwnedFd>) -> Arc<Feed> {
        let is_bus = |file: &OwnedFd| {
            let kind = rustix::fs::fstat(file).map(|stat| FileType::from_raw_mode(stat.st_mode));
            kind.is_ok_and(|kind| kind == FileType::Socket)
        };
        // The first one is for the Secret Service, and one connection is only good for one of us.
        if files.len() > 1 && is_bus(&files[1]) {
            let _ = self.buses.send(files.remove(1));
        }
        let feed = self.desk.comes(files);
        if let Some(people) = &self.inside().people {
            // The name on the shelf says that there was a desk.
            self.keep_open(people);
        }
        self.waits_for_desk(Some(feed.clone()));
        self.old_files_may_go();
        self.asks_who_has_no_password();
        feed
    }

    /// Somebody has signed in without their password, such as with a fingerprint. Then nothing has opened this, and every app that wants its
    /// password gets an error. So the window asks for it once.
    fn asks_who_has_no_password(&self) {
        let is_closed = |inside: &Inside| inside.rest == State::Locked && inside.saved.is_none();
        if !is_closed(&self.inside()) {
            return;
        }
        let service = self.me();
        std::thread::spawn(move || {
            let is_open = service.wait_open(true, service.setup.times.signs_in);
            if !is_open && is_closed(&service.inside()) {
                service.desk.open_soon();
            }
        });
    }

    /// What oo7 had is here for a month, and the 24 words are typed. So the desk can take it out of the home folder.
    fn old_files_may_go(&self) {
        let files = {
            let inside = self.inside();
            let may_go = inside.status("").files_may_go();
            let saved = inside.saved.as_ref().filter(|_| may_go);
            saved.map(|saved| saved.old_may_go()).unwrap_or_default()
        };
        if !files.is_empty() {
            self.desk.tell(Event::OldMayGo { files });
        }
    }

    /// Once this one has gone, the next has to come soon. Otherwise nobody would say any more that the screen is locked. `None` if the
    /// service before this one has had it.
    fn waits_for_desk(&self, feed: Option<Arc<Feed>>) {
        let service = self.me();
        let session = self.desk.session();
        std::thread::spawn(move || {
            if let Some(feed) = &feed {
                feed.wait_closed();
            }
            let patience = service.setup.times.desk;
            if service.desk.stays_away(feed.as_ref(), session, patience) {
                tracing::info!("There is no desktop any more.");
                service.screen_is_locked();
                service.news.notify_one();
            }
        });
    }

    /// The service is about to end. systemd keeps what it needs.
    pub fn ends(&self) {
        self.desk.end();
    }

    // ---- While it is locked ----

    /// When the first permission ends.
    pub(crate) fn next_end(&self) -> Option<Timestamp> {
        self.inside().away.next_end()
    }

    /// Lets go of what isn't allowed any more.
    pub(crate) fn look_at_permissions(&self) {
        let allowed = self.guard.allowed().unwrap_or_default();
        self.inside().away.only(&allowed);
        self.tell(&Event::Changed);
    }

    // ---- What no password opens any more ----

    /// The 24 words open the main key, too, in a file that never leaves this computer. If that one is gone as well, they still open the set for
    /// the repository, and only the passwords of apps are lost.
    pub(crate) fn repair(&self, words: &Secret) -> Result<(), Refusal> {
        let _one = self.trying.lock().unwrap_or_else(PoisonError::into_inner);
        // It says which word is wrong, and never what somebody has typed.
        let words = RecoveryKey::parse(words.reveal());
        let words = words.map_err(|e| Refusal::Other(e.to_string()))?;
        let main = twice::look(self.disk.folder(), FOR_THE_WORDS, |sealed| {
            let opened = words.open(sealed).ok()?;
            let main: [u8; 32] = opened.as_slice().try_into().ok()?;
            Some(Key::new(main))
        });
        // One that doesn't open is damaged, or these are other words. [`Service::begin_with_the_set`] knows.
        let were_typed = !matches!(main, Ok(None));
        let main = main.ok().flatten().map(|whole| whole.content);
        let mut inside = self.inside();
        // Somebody has opened it another way in this moment.
        if inside.people.is_some() {
            return Ok(());
        }
        let main = match main {
            Some(main) => main,
            None => self.begin_with_the_set(&mut inside, &words, were_typed)?,
        };
        inside.problem.clear();
        self.open_all(&mut inside, main.clone(), Some(&words));
        // The password below can be written down all the same, and that is no answer to why the entries are closed.
        let problem = inside.problem.clone();
        if let Some(typed) = inside.typed.clone() {
            self.keep_new(&mut inside, typed, &main);
        }
        self.keep_for_the_words(&mut inside);
        match inside.people.is_some() {
            true => Ok(()),
            false => {
                inside.problem = problem.clone();
                Err(Refusal::Other(problem))
            }
        }
    }

    /// A new main key around the set that is here. Everything else is put aside, because the new key opens none of it.
    fn begin_with_the_set(
        &self,
        inside: &mut Inside,
        words: &RecoveryKey,
        were_typed: bool,
    ) -> Result<Key, Refusal> {
        let files = Vault::files_here(&self.disk.path(SET), words);
        // Before anything is changed.
        match files.and_then(|files| Set::open(&files, words)) {
            Ok(_) => {}
            Err(doma_vault::Error::NothingThere) if !were_typed => {
                let why =
                    "The 24 words were never typed on this computer, so they open nothing here.";
                return Err(Refusal::Other(why.into()));
            }
            Err(_) => return Err(Refusal::WrongWords),
        }
        // The set stays where it is. With an empty folder, a power cut now would look like a computer that never had anything.
        let aside = self.disk.put_aside_but(SET, Timestamp::now().as_second());
        let aside = aside.map_err(|e| Refusal::Other(disk::why(&e)))?;
        tracing::info!("What no key opens any more is in {}", aside.display());
        inside.saved = None;
        inside.slots = Slots::default();
        inside.last = Slots::default();
        inside.is_whole = false;
        inside.is_newer = false;
        // Until a password of the account has a slot, only the words open it.
        Ok(Key::new(random()))
    }

    /// Puts everything aside and begins with nothing.
    pub(crate) fn start_anew(&self) -> Result<(), Refusal> {
        let _one = self.trying.lock().unwrap_or_else(PoisonError::into_inner);
        let typed = {
            let mut inside = self.inside();
            // The owner can have answered minutes later, and somebody has typed the password from before meanwhile.
            if !inside.is_stuck() {
                let why =
                    "Your password opens Doma Keys again, so everything has stayed as it was.";
                return Err(Refusal::Other(why.into()));
            }
            inside.saved = None;
            inside.away = Away::default();
            let aside = self.disk.put_aside(Timestamp::now().as_second());
            let aside = aside.map_err(|e| Refusal::Other(disk::why(&e)))?;
            tracing::info!("What nobody could open is in {}", aside.display());
            inside.slots = Slots::default();
            inside.last = Slots::default();
            inside.is_whole = false;
            inside.is_newer = false;
            inside.rest = State::New;
            inside.problem.clear();
            inside.typed.clone()
        };
        for name in [APPS, NAMES] {
            self.shelf.take_away(name);
        }
        // Without a password of the account, the next sign-in makes it.
        if let Some(typed) = typed {
            self.make(typed);
        }
        Ok(())
    }

    /// As soon as there is a recovery key, it opens the main key, too. Also on a computer that another one has let in.
    pub(crate) fn keep_for_the_words(&self, inside: &mut Inside) {
        let Some(people) = &inside.people else {
            return;
        };
        let recovery = match people.open.vault.recovery_id() {
            Ok(Some(recovery)) if people.open.here.for_the_words != recovery => recovery,
            _ => return,
        };
        let sealed = people.open.vault.for_recovery(people.main.as_slice());
        // `None` while this computer waits for a yes: these are the words of the others.
        let Some(sealed) = sealed.map_err(from_vault).transpose() else {
            return;
        };
        let written = sealed.and_then(|sealed| {
            let written = twice::write(self.disk.folder(), FOR_THE_WORDS, &sealed, |_| true);
            written.map_err(|e| disk::why(&e))
        });
        match written {
            Ok(()) => {
                let people = inside.people.as_mut().expect("it was there");
                people.open.here.for_the_words = recovery;
            }
            Err(e) => inside.problem = e,
        }
    }

    // ---- For the Secret Service ----

    /// Waits while somebody signs in. With `apps`, also until somebody does.
    pub fn wait_open(&self, apps: bool, patience: Duration) -> bool {
        let until = Instant::now() + patience;
        let mut inside = self.inside();
        loop {
            if inside.people.is_some() || apps && inside.saved.is_some() {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            // An app starts with the session and can be faster than the password. A window that is told *locked* has a button for that.
            if left.is_zero() || !apps && inside.opening == 0 {
                return false;
            }
            let waited = self.rings.wait_timeout(inside, left);
            inside = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl People {
    pub(crate) fn write_here(&mut self) -> std::io::Result<()> {
        self.open.here.twice = true;
        // Enough for most of them, so that it seldom moves.
        let mut text = Zeroizing::new(Vec::with_capacity(64 * 1024));
        serde_json::to_writer(&mut *text, &self.open.here)?;
        self.own.write(HERE, &text)
    }
}

impl Inside {
    fn state(&self) -> State {
        match self.people {
            Some(_) => State::Open,
            None if self.opening > 0 => State::Opening,
            None => self.rest,
        }
    }

    /// Without those who are still trying.
    fn state_after(&self) -> State {
        match self.people {
            Some(_) => State::Open,
            None => self.rest,
        }
    }

    /// Also while somebody else tries a password.
    fn is_stuck(&self) -> bool {
        matches!(self.state_after(), State::OtherPassword | State::Damaged)
    }

    pub(crate) fn status(&self, computer: &str) -> Status {
        // As the others see it, which can be the name from before.
        let listed = self
            .people
            .as_ref()
            .map(|people| people.open.vault.computer());
        Status {
            state: self.state(),
            apps_open: self.saved.is_some(),
            computer: listed.unwrap_or(computer).into(),
            travel: self.travel.clone(),
            problem: self.problem.clone(),
            ..Status::default()
        }
    }
}
