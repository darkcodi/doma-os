//! Keeps Doma Keys and 1Password the same: when it looks, and what the window sees of it. How two sides become one is in
//! `crates/one-password`, and what goes over the network does `doma-keys-1password`.
//!
//! [`serve`] is one thread, for as long as the service runs. It sleeps for `doma_one_password::When::next`, or until there is a reason:
//!
//! | Reason | From |
//! | --- | --- |
//! | It has opened, or it closes | [`Part::follows`], from `service.rs`. **Closing hangs up at once,** and the look stops where it is |
//! | Somebody is at a field | `Core::looks_elsewhere` and `Core::offer` |
//! | An entry is another one | `Service::tell_change`. **What came from 1Password is no reason,** or it would go round and round |
//! | The entries of the other computers have come | `Request::Exchange`, if something waited for them |
//! | Nobody is there any more, or somebody is again | `IdleHint` of the session, from logind |
//! | The network is back | `Line::has_network` |
//! | Something from the window | [`more`] |
//!
//! **No lock of the service is held while something goes over the network.** [`Entries`] takes it for each step. Whoever holds the lock of the
//! service may take that of [`Part`], and never the other way round.
//!
//! On the disk are two files beside `here.sealed`, sealed like it: the sign-in, and `doma_one_password::Known`. Neither ever gets into the set for
//! the repository. The first one also says when 1Password has asked last, see [`Asking`]. **Losing the second one loses nothing:** the next look reads everything once more, and asks the owner once more.

use crate::checks;
use crate::core::{Open, id, path};
use crate::disk;
use crate::own::Own;
use crate::service::Service;
use crate::travel;
use doma_guard::Who;
use doma_keys::link::Link;
use doma_keys::one_password::{
    AtApp, Changes, Fate, Got, Item, Key, List, Now, OnePassword, SignIn, Standing, Trouble, Wish,
    Write,
};
use doma_keys::{Event, Id, Kind, Refusal, Secret, field};
use doma_one_password::app::{Asked, Asking, OnceADay, is_1password};
use doma_one_password::{
    Applied, Common, Entry, Field, Helps, Here, Instead, Kept, Known, Line, Outcome, Reason, Short,
    SignedIn, State as Where, Step, There, When, look,
};
use doma_vault::{Drawer, Error, Stamp};
use jiff::{SignedDuration, Timestamp};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The sign-in.
const WAY: &str = "one-password.sealed";
const KNOWN: &str = "one-password-known.sealed";
/// So long, the window waits for what comes of a sign-in. After that, the state says it.
const DECIDED: Duration = Duration::from_secs(20);
/// So often, somebody waits for the entries of the other computers.
const OTHERS_AGAIN: Duration = Duration::from_secs(60 * 60);
/// While many entries come, the windows hear of it so often.
const OFTEN: Duration = Duration::from_millis(300);

const NOBODY_THERE: &str = "The part of Doma that talks to 1Password isn’t there.";
const HAS_STOPPED: &str =
    "The part of Doma that talks to 1Password has stopped. It starts again with the next look.";

/// Which way to 1Password the owner has chosen. **Only add fields.**
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Way {
    /// `None`: it is off.
    sign_in: Option<SignIn>,
    /// **Stay signed in.** Without it, the password never gets here.
    keeps: bool,
    asked: Asked,
    /// The balloon **1Password needs you**.
    told: OnceADay,
}

impl Way {
    fn is_on(&self) -> bool {
        self.sign_in.is_some()
    }

    fn is_app(&self) -> bool {
        self.sign_in
            .as_ref()
            .is_some_and(|sign_in| sign_in.app.is_some())
    }

    /// Whose it is, as far as anybody can compare that.
    fn whose(&self) -> Option<(&str, &str, bool)> {
        let sign_in = self.sign_in.as_ref()?;
        Some(match &sign_in.app {
            Some(app) => (app.account.as_str(), "", true),
            None => (&sign_in.address, &sign_in.email, false),
        })
    }
}

/// What the thread does for the window. It answers at the other end once it is decided.
enum Todo {
    SignIn(Box<SignIn>, bool, Answer),
    Code(Secret, Answer),
    Password(Secret, Answer),
    Begin,
    LeaveOut(BTreeSet<String>),
    GoOn(Now),
    Changes(Changes),
    SignOut,
}

type Answer = Sender<Result<(), Refusal>>;

#[derive(Default)]
struct State {
    /// Another number with each opening and closing.
    turn: u64,
    is_open: bool,
    own: Option<Arc<Own>>,
    /// The same, for [`State::writes_way`].
    seals: Option<Arc<Own>>,
    /// As it was on the disk, for the thread.
    known: Known,
    /// Somebody uses the computer.
    is_there: bool,
    way: Way,
    /// The owner has seen what will happen and has said yes.
    has_begun: bool,
    /// What 1Password knows this computer by, from the last sign-in.
    device: Option<Secret>,
    when: When,
    asking: Asking,
    /// Somebody has signed in to the computer, and [`Part::follows`] comes soon.
    is_sign_in: bool,
    /// Before that, nobody knows whether it is the same.
    has_looked: bool,
    link: Option<Arc<Link>>,
    shown: OnePassword,
    /// Somebody waits for the end of a look, which goes on or is about to begin.
    looks: bool,
    /// They came in the middle of one, which may have its list already. So they wait for the one behind it.
    looks_again: bool,
    /// `Known::settled` after the last look: with these entries, nothing was left to do.
    settled: Arc<BTreeMap<Id, u64>>,
    /// Tries everything again, see [`Reason::is_eager`].
    is_eager: bool,
    /// The set of the other computers was here.
    has_others: bool,
    todo: VecDeque<Todo>,
    /// Who waits for what is being done.
    answer: Option<Answer>,
    /// The other end of the connection, to hang up. `None` if somebody has done that.
    line: Option<UnixStream>,
    /// The program works for us right now.
    is_busy: bool,
    /// 1Password doesn't take the password that is kept. Nobody tries it again and again.
    is_refused: bool,
}

/// In the service, beside everything else.
pub struct Part {
    state: Mutex<State>,
    /// Wakes the thread up, also while it waits for the program.
    bell: OwnedFd,
    /// Where the program with the network answers. Without it, this is off.
    place: Mutex<Option<PathBuf>>,
    /// Whether whoever listens in place of the app of 1Password is that app, and otherwise what it is called.
    is_app: Mutex<IsApp>,
    /// For tests: so far, its clock is ahead.
    ahead: Mutex<SignedDuration>,
}

type IsApp = fn(&Who) -> Result<(), String>;

impl Part {
    pub fn new() -> io::Result<Part> {
        Ok(Part {
            state: Mutex::default(),
            bell: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            place: Mutex::default(),
            is_app: Mutex::new(is_1password),
            ahead: Mutex::default(),
        })
    }

    /// For tests, which have a made-up app. No finished build has this.
    #[cfg(debug_assertions)]
    pub fn takes_for_app(&self, is_app: IsApp) {
        *self.is_app.lock().unwrap_or_else(PoisonError::into_inner) = is_app;
    }

    /// For tests, which have no days to wait.
    #[cfg(debug_assertions)]
    pub fn is_ahead(&self, ahead: SignedDuration) {
        *self.ahead.lock().unwrap_or_else(PoisonError::into_inner) = ahead;
    }

    /// Only for what happens once a day.
    fn now(&self) -> Timestamp {
        let ahead = *self.ahead.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Timestamp::now();
        now.checked_add(ahead).unwrap_or(now)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn rings(&self) {
        // It is full only if it rings already.
        let _ = rustix::io::write(&self.bell, &1_u64.to_ne_bytes());
    }

    /// Whether Doma Keys is open now, and then what seals its files. Hangs up at once if it isn't any more.
    pub(crate) fn follows(&self, own: Option<Arc<Own>>) {
        if own.is_none() {
            self.state().is_sign_in = false;
        }
        // `security.doma-keys = false` takes the program away, and then this is off.
        let own = own.filter(|_| self.place().is_some_and(|place| place.exists()));
        let is_open = own.is_some();
        let mut state = self.state();
        if state.is_open == is_open {
            return;
        }
        let turn = state.turn + 1;
        let link = state.link.take();
        let is_sign_in = is_open && state.is_sign_in;
        // It has no secret in it, only what was asked and when.
        let mut asking = std::mem::take(&mut state.asking);
        if !is_open {
            asking.closes(self.now());
        }
        if let Some(line) = state.line.take() {
            let _ = line.shutdown(Shutdown::Both);
        }
        for answer in state.answers() {
            let _ = answer.send(Err(Refusal::Locked));
        }
        // Nothing of the sign-in stays in memory.
        *state = State {
            turn,
            is_open,
            is_there: true,
            is_sign_in,
            asking,
            link,
            ..State::default()
        };
        if let Some(own) = own {
            // Now and not in the thread, or a window that opens at once would see for a moment that it is off.
            state.opens(
                read(&own, WAY).unwrap_or_default(),
                read(&own, KNOWN).unwrap_or_default(),
            );
            state.seals = Some(own.clone());
            state.own = Some(own);
        }
        drop(state);
        self.rings();
    }

    /// Somebody has signed in to the computer, and that has opened Doma Keys. **Nothing else may call this,** because it lets 1Password ask.
    pub(crate) fn has_signed_in(&self) {
        let mut state = self.state();
        match state.is_open {
            true => state.asking.has_signed_in(),
            // `serve` has only just begun.
            false => state.is_sign_in = true,
        }
    }

    /// Whether [`Part::standing`] is more than a hope.
    pub(crate) fn has_looked(&self) -> bool {
        self.state().has_looked
    }

    /// Whether a balloon may say that 1Password needs the owner. A yes counts for one.
    pub(crate) fn may_tell(&self) -> bool {
        let now = self.now();
        let mut state = self.state();
        if matches!(state.shown.now, Now::First(_)) {
            // They are at it right now, in the window.
            return true;
        }
        let may = state.way.told.is_over(now);
        if may {
            state.way.told.happens(now);
        }
        let _ = state.writes_way();
        may
    }

    /// For [`doma_keys::Status::one_password`].
    pub(crate) fn standing(&self) -> Standing {
        let state = self.state();
        match state.looks {
            true => Standing::Looks,
            false => state.shown.now.standing(),
        }
    }

    fn wants(&self, reason: Reason) {
        let mut state = self.state();
        // The window asks how things are while the first look goes on. That one is as good as another.
        let is_there_already = state.is_busy && reason == Reason::Here;
        if state.is_open && state.way.is_on() && !is_there_already {
            state.is_eager |= reason.is_eager();
            state.when.wants(reason, Instant::now());
            drop(state);
            self.rings();
        }
    }

    /// Something is another one than before, and it wasn't 1Password.
    pub(crate) fn has_changed(&self) {
        self.wants(Reason::Changed);
    }

    /// The set in the repository was here, with everything that the other computers have sent.
    pub(crate) fn others_have_come(&self) {
        let mut state = self.state();
        state.has_others = true;
        let holds = state.shown.holds > 0;
        drop(state);
        match holds {
            true => self.wants(Reason::Others),
            false => self.rings(),
        }
    }

    /// Somebody uses the computer, or nobody does any more. A locked screen counts as nobody.
    pub fn somebody_is_there(&self, yes: bool) {
        let mut state = self.state();
        if state.is_there == yes {
            return;
        }
        state.is_there = yes;
        state.when.somebody_is_there(yes, Instant::now());
        drop(state);
        self.rings();
    }

    /// What [`Part::somebody_is_there`] has heard last.
    pub fn has_somebody(&self) -> bool {
        self.state().is_there
    }

    /// The computer was asleep.
    pub fn wakes_up(&self) {
        self.state().when.wakes_up(Instant::now());
        self.rings();
    }

    pub(crate) fn link(&self, link: Link) {
        let mut state = self.state();
        state.link = Some(Arc::new(link));
        tracing::info!("The way to the app of 1Password is there.");
        let waits = matches!(
            state.shown.now,
            Now::Trouble(Trouble::App(AtApp::NotYet)) | Now::Begins { .. }
        );
        drop(state);
        // At a sign-in, the first look is there before the desktop.
        if waits {
            self.wants(Reason::Others);
        }
    }

    /// Somebody is at a field of a site where a login fits already.
    pub(crate) fn at_field(&self) {
        // Nothing comes of a look then, and this click is no reason for a question.
        if matches!(self.state().shown.now, Now::Trouble(Trouble::App(_))) {
            return;
        }
        self.wants(Reason::Field { fits: true });
    }

    /// Somebody is at a field, and nothing fits. Whether there will be a look for them.
    pub(crate) fn looks_for_field(&self) -> bool {
        let mut state = self.state();
        if !(state.is_open && state.has_begun && state.when.has_network()) {
            return false;
        }
        let can = match state.shown.now.clone() {
            Now::Same | Now::Looks | Now::Asks(_) => {
                // 1Password can have locked since the last look.
                state.asking.is_at_field();
                true
            }
            Now::Trouble(Trouble::App(AtApp::RanOut | AtApp::Silent)) => state.asking.is_at_field(),
            Now::Trouble(why) => matches!(why, Trouble::ChangedMore | Trouble::Other(_)),
            _ => false,
        };
        if !can {
            return false;
        }
        state.is_awaited();
        drop(state);
        self.wants(Reason::Field { fits: false });
        true
    }

    /// How things are, for the window.
    fn shows(&self) -> OnePassword {
        let state = self.state();
        let mut shown = state.shown.clone();
        shown.has_begun = state.has_begun;
        // What waits for a click stays to be seen.
        if state.looks && !matches!(shown.now, Now::Asks(_) | Now::First(_) | Now::Begins { .. }) {
            shown.now = Now::Looks;
        }
        shown
    }

    fn does(&self, todo: Todo) {
        let mut state = self.state();
        // These don't wait for the end of a long look.
        if matches!(todo, Todo::SignIn(..) | Todo::SignOut)
            && state.is_busy
            && let Some(line) = state.line.take()
        {
            let _ = line.shutdown(Shutdown::Both);
        }
        state.todo.push_back(todo);
        drop(state);
        self.rings();
    }
}

impl State {
    fn opens(&mut self, way: Way, known: Known) {
        let is_sign_in = std::mem::take(&mut self.is_sign_in);
        self.has_begun = known.has_begun;
        self.settled = Arc::new(known.settled.clone());
        self.known = known;
        self.way = way;
        self.shows_way();
        if !self.way.is_on() {
            self.asking = Asking::default();
            return;
        }
        self.shown.now = match self.has_begun {
            true => Now::Same,
            false => Now::Begins { done: 0, all: 0 },
        };
        self.asking.opens(self.way.asked, is_sign_in);
        self.when.somebody_is_there(true, Instant::now());
    }

    /// Keeps when 1Password has asked.
    fn writes_asked(&mut self) {
        if self.way.asked != self.asking.asked() {
            let _ = self.writes_way();
        }
    }

    /// The lock of the state is held until it is on the disk, or somebody could write an older one over it.
    fn writes_way(&mut self) -> io::Result<()> {
        self.way.asked = self.asking.asked();
        let Some(own) = self.seals.as_ref().filter(|_| self.way.is_on()) else {
            return Ok(());
        };
        let mut text = Zeroizing::new(Vec::with_capacity(16 * 1024));
        let written = serde_json::to_writer(&mut *text, &self.way).map_err(io::Error::from);
        let written = written.and_then(|()| own.write(WAY, &text));
        written.inspect_err(|why| tracing::warn!("\"{WAY}\" can't be written: {why}"))
    }

    /// A look begins, and it is for everybody who waits by now.
    fn begins(&mut self) {
        self.when.begins();
        self.looks_again = false;
    }

    /// From now on, somebody waits for what a look brings.
    fn is_awaited(&mut self) {
        self.looks_again |= self.is_busy;
        self.looks = true;
    }

    /// Everybody who still waits.
    fn answers(&mut self) -> Vec<Answer> {
        let mut answers: Vec<Answer> = self.answer.take().into_iter().collect();
        answers.extend(self.todo.drain(..).filter_map(|todo| match todo {
            Todo::SignIn(_, _, answer) | Todo::Code(_, answer) | Todo::Password(_, answer) => {
                Some(answer)
            }
            _ => None,
        }));
        answers
    }

    /// Whoever has typed a password sees from now on what the state says.
    fn is_decided(&mut self, what: Result<(), Refusal>) -> bool {
        let answer = self.answer.take();
        answer.is_some_and(|answer| answer.send(what).is_ok())
    }

    /// The way that counts, as the window shows it.
    fn shows_way(&mut self) {
        let (way, shown) = (&self.way, &mut self.shown);
        let none = SignIn::default();
        let sign_in = way.sign_in.as_ref().unwrap_or(&none);
        shown.app = sign_in.app.clone();
        shown.address = sign_in.address.clone();
        shown.email = sign_in.email.clone();
        shown.keeps_password = way.keeps && way.is_on() && !way.is_app();
        let is_service = sign_in.token.is_some();
        self.when.is_service_account(is_service);
    }
}

/// What the window asks for. [`crate::core`] has asked the guard already if it had to.
pub fn more(service: &Service, wish: Wish) -> Result<OnePassword, Refusal> {
    let part = &service.one_password;
    if wish != Wish::State && part.place().is_none() {
        return Err(Refusal::Other(NOBODY_THERE.into()));
    }
    let is_on = part.state().way.is_on();
    let (answer, decided) = channel();
    let mut waits = false;
    match wish {
        Wish::State => part.wants(Reason::Here),
        Wish::SignIn { sign_in, keeps } => {
            waits = true;
            part.does(Todo::SignIn(Box::new(sign_in), keeps, answer));
        }
        _ if !is_on && !matches!(wish, Wish::Code { .. }) => {
            return Err(Refusal::Other("Nobody has signed in to 1Password.".into()));
        }
        Wish::Code { code } => {
            waits = true;
            part.does(Todo::Code(code, answer));
        }
        Wish::Password { password } => {
            waits = true;
            part.does(Todo::Password(password, answer));
        }
        Wish::Begin => {
            {
                let mut state = part.state();
                state.looks = true;
                state.shown.now = Now::Looks;
            }
            part.does(Todo::Begin);
        }
        Wish::GoOn => {
            let now = {
                let mut state = part.state();
                state.looks = true;
                std::mem::replace(&mut state.shown.now, Now::Looks)
            };
            part.does(Todo::GoOn(now));
        }
        Wish::LeaveOut { vaults } => {
            {
                let mut state = part.state();
                state.looks = true;
                for vault in &mut state.shown.vaults {
                    vault.is_left_out = vaults.contains(&vault.id);
                }
            }
            part.does(Todo::LeaveOut(vaults.into_iter().collect()));
        }
        Wish::Changes { changes } => {
            {
                let mut state = part.state();
                let app = state.shown.app.as_mut().ok_or(Refusal::NotKnown)?;
                app.changes = changes;
                state.looks = true;
            }
            part.does(Todo::Changes(changes));
        }
        Wish::Look => {
            {
                let mut state = part.state();
                state.asking.is_wanted();
                state.is_awaited();
            }
            part.wants(Reason::Asked);
        }
        Wish::SignOut => {
            part.state().shown = OnePassword::default();
            part.does(Todo::SignOut);
        }
    }
    if waits && let Ok(Err(why)) = decided.recv_timeout(DECIDED) {
        return Err(why);
    }
    Ok(with_waiting(service, part.shows()))
}

/// How many changes wait here, as long as 1Password can't be reached. Otherwise the last look has counted them.
fn with_waiting(service: &Service, mut shown: OnePassword) -> OnePassword {
    let part = &service.one_password;
    if !shown.has_begun || !matches!(shown.now, Now::Trouble(_)) {
        return shown;
    }
    let mut inside = service.inside();
    let Ok(open) = inside.open() else {
        return shown;
    };
    let settled = part.state().settled.clone();
    let waits = |path: &str, entry: &doma_vault::Entry| {
        let is_settled = id(path).is_some_and(|id| settled.get(&id) == Some(&state_of(entry)));
        let common = common(entry);
        let is_there = common.item.is_some() && common.state == Where::There;
        let is_login = Kind::parse(&entry.kind) == Kind::Login;
        let is_new = is_login && entry.deleted().is_none() && Instead::of(entry.names()).is_none();
        !is_settled && (is_there || is_new)
    };
    let entries = open.vault.entries();
    shown.waits = entries.filter(|(path, entry)| waits(path, entry)).count();
    shown
}

// ---- The thread ----

/// Until the service ends. `place` is the socket of `doma-keys-1password`, which systemd starts with the connection.
pub fn serve(service: &Arc<Service>, place: &Path) {
    let part = &service.one_password;
    *part.place.lock().unwrap_or_else(PoisonError::into_inner) = Some(place.into());
    service.one_password_follows();
    loop {
        let begins = {
            let mut state = part.state();
            let own = state.own.take();
            own.map(|own| (own, state.turn, std::mem::take(&mut state.known)))
        };
        match begins {
            Some((own, turn, known)) => Visit::new(service, own, turn, place, known).goes_on(),
            None => part.waits(None, None),
        }
    }
}

impl Part {
    fn place(&self) -> Option<PathBuf> {
        let place = self.place.lock().unwrap_or_else(PoisonError::into_inner);
        place.clone()
    }

    /// Until the bell rings, something comes on this connection, or the time is over.
    fn waits(&self, stream: Option<&UnixStream>, left: Option<Duration>) {
        let left = left.map(|left| Timespec {
            tv_sec: left.as_secs() as i64,
            tv_nsec: i64::from(left.subsec_nanos()),
        });
        let mut ends = vec![PollFd::new(&self.bell, PollFlags::IN)];
        ends.extend(stream.map(|stream| PollFd::new(stream, PollFlags::IN)));
        if let Err(why) = poll(&mut ends, left.as_ref())
            && why != rustix::io::Errno::INTR
        {
            tracing::error!("Nobody can wait any more for 1Password: {why}");
            std::thread::sleep(DECIDED);
        }
        let _ = rustix::io::read(&self.bell, &mut [0_u8; 8][..]);
    }
}

/// What comes next.
enum Next {
    /// Doma Keys has closed.
    Closed,
    Does(Todo),
    Look,
    /// The program says something that nobody has asked for just now.
    Heard,
}

#[derive(PartialEq)]
enum Flow {
    Goes,
    /// This connection is no good any more.
    HangsUp,
}

/// A sign-in that waits for the code.
struct Waits {
    sign_in: SignIn,
    keeps: bool,
    /// `op` still asks for it. Otherwise it has to begin anew.
    is_asked: bool,
}

/// From an opening to the next closing.
struct Visit<'a> {
    service: &'a Service,
    own: Arc<Own>,
    turn: u64,
    place: &'a Path,
    known: Known,
    kept: Kept,
    /// The checksum of [`KNOWN`] as it is on the disk.
    written: Option<[u8; 32]>,
    waits: Option<Waits>,
    /// The program says when there is a network.
    waits_for_network: bool,
    asked_others: Option<Instant>,
}

impl<'a> Visit<'a> {
    fn new(
        service: &'a Service,
        own: Arc<Own>,
        turn: u64,
        place: &'a Path,
        known: Known,
    ) -> Visit<'a> {
        Visit {
            service,
            own,
            turn,
            place,
            known,
            kept: Kept::new(),
            written: None,
            waits: None,
            waits_for_network: false,
            asked_others: None,
        }
    }

    fn part(&self) -> &'a Part {
        &self.service.one_password
    }

    /// `None` if Doma Keys has closed meanwhile.
    fn state(&self) -> Option<MutexGuard<'a, State>> {
        let state = self.part().state();
        (state.turn == self.turn).then_some(state)
    }

    fn goes_on(mut self) {
        'connection: loop {
            // Nothing runs and nothing is connected while there is nothing to do.
            let mut next = match self.next(None) {
                Next::Closed => return,
                Next::Heard => continue,
                next => next,
            };
            if let Next::Does(Todo::SignOut) = next {
                self.signs_out();
                continue;
            }
            let stream = match self.connects() {
                Ok(stream) => stream,
                Err(why) => {
                    tracing::error!("{NOBODY_THERE} {why}");
                    self.has_failed(next, Trouble::Other(NOBODY_THERE.into()));
                    continue;
                }
            };
            let mut helps = Assists {
                service: self.service,
                turn: self.turn,
            };
            let mut line = Line::new(stream, &mut helps);
            self.waits_for_network = false;
            loop {
                let flow = match next {
                    Next::Closed => return,
                    Next::Look => self.looks(&mut line),
                    Next::Does(todo) => self.does(&mut line, todo),
                    Next::Heard => self.hears(&mut line),
                };
                if flow == Flow::HangsUp {
                    if let Some(mut state) = self.state() {
                        state.line = None;
                    }
                    if let Some(waits) = &mut self.waits {
                        waits.is_asked = false;
                    }
                    continue 'connection;
                }
                next = self.next(Some(line.stream()));
            }
        }
    }

    fn connects(&self) -> io::Result<UnixStream> {
        let stream = UnixStream::connect(self.place)?;
        let other = stream.try_clone()?;
        match self.state() {
            Some(mut state) => state.line = Some(other),
            // It has closed just now, and then nobody hangs up for us.
            None => stream.shutdown(Shutdown::Both)?,
        }
        Ok(stream)
    }

    fn next(&self, stream: Option<&UnixStream>) -> Next {
        loop {
            let left = {
                let Some(mut state) = self.state() else {
                    return Next::Closed;
                };
                state.is_busy = false;
                if stream.is_some() && state.line.is_none() {
                    return Next::Heard;
                }
                if let Some(todo) = state.todo.pop_front() {
                    state.is_busy = true;
                    return Next::Does(todo);
                }
                let next = state.when.next(Instant::now());
                match next.filter(|_| state.way.is_on()) {
                    Some(Duration::ZERO) => {
                        state.is_busy = true;
                        return Next::Look;
                    }
                    left => left,
                }
            };
            if let Some(stream) = stream
                && is_readable(stream)
            {
                return Next::Heard;
            }
            self.part().waits(stream, left);
        }
    }

    /// The network is there, or the program is gone.
    fn hears(&mut self, line: &mut Line<'_>) -> Flow {
        let has_network = self.waits_for_network && line.has_network().is_ok();
        self.waits_for_network = false;
        if has_network {
            self.part().wants(Reason::Network);
            return Flow::Goes;
        }
        Flow::HangsUp
    }

    // ---- What the window wants ----

    fn tells(&self) {
        if self.state().is_some() {
            self.service.tell_state();
        }
    }

    /// It couldn't even begin.
    fn has_failed(&self, next: Next, why: Trouble) {
        if let Some(mut state) = self.state() {
            if let Next::Does(
                Todo::SignIn(_, _, answer) | Todo::Code(_, answer) | Todo::Password(_, answer),
            ) = next
            {
                let _ = answer.send(Err(Refusal::Other(why.to_string())));
            }
            state.looks = false;
            state.has_looked = true;
            state.asking.has_looked(false);
            if state.way.is_on() {
                state.shown.now = Now::Trouble(why.clone());
            }
            state.begins();
            state.when.ends(Some(&why), Instant::now());
        }
        self.tells();
    }

    fn does(&mut self, line: &mut Line<'_>, todo: Todo) -> Flow {
        self.waits_for_network = false;
        match todo {
            Todo::SignIn(sign_in, keeps, answer) => {
                return self.signs_in(line, *sign_in, keeps, answer);
            }
            Todo::Password(password, answer) => {
                let Some((way, before)) = self.begins_sign_in(answer) else {
                    return Flow::HangsUp;
                };
                let Some(sign_in) = way.sign_in else {
                    return Flow::Goes;
                };
                let sign_in = SignIn {
                    password,
                    ..sign_in
                };
                let said = line.sign_in(sign_in.clone());
                return self.is_in(said, sign_in, way.keeps, before);
            }
            Todo::Code(code, answer) => return self.has_code(line, code, answer),
            Todo::Begin => {
                self.known.has_begun = true;
                self.writes_known();
                if let Some(mut state) = self.state() {
                    state.has_begun = true;
                    state.shown.now = Now::Looks;
                }
            }
            Todo::LeaveOut(vaults) => {
                self.known.left_out = vaults;
                self.writes_known();
            }
            Todo::GoOn(now) => match now {
                Now::Asks(many) => self.known.agreed.extend(many.all().cloned()),
                Now::Trouble(Trouble::ChangedMore) => self.known.is_stopped = false,
                Now::Trouble(Trouble::AnotherAccount) => {
                    // Everything has other numbers there. So it is the first time again, and the owner sees first what will happen.
                    self.known = Known::default();
                    self.kept.clear();
                    if let Some(mut state) = self.state() {
                        state.has_begun = false;
                    }
                }
                _ => {}
            },
            Todo::Changes(changes) => return self.changes(line, changes),
            Todo::SignOut => {
                self.signs_out();
                return Flow::HangsUp;
            }
        }
        self.part().wants(Reason::Asked);
        Flow::Goes
    }

    /// Whoever has typed something waits from now on, and the state from before comes back if it was wrong.
    fn begins_sign_in(&self, answer: Answer) -> Option<(Way, Now)> {
        let (way, before) = {
            let mut state = self.state()?;
            state.answer = Some(answer);
            let now = Now::Begins { done: 0, all: 0 };
            let before = std::mem::replace(&mut state.shown.now, now);
            (state.way.clone(), before)
        };
        self.tells();
        Some((way, before))
    }

    fn signs_in(
        &mut self,
        line: &mut Line<'_>,
        sign_in: SignIn,
        keeps: bool,
        answer: Answer,
    ) -> Flow {
        let Some((_, before)) = self.begins_sign_in(answer) else {
            return Flow::HangsUp;
        };
        self.waits = None;
        if sign_in.app.is_none() {
            let said = line.sign_in(sign_in.clone());
            return self.is_in(said, sign_in, keeps, before);
        }
        // Whatever the app says now, this is the way from now on. It goes on by itself once the app is open.
        self.takes(sign_in.clone(), true);
        self.asks_app(line, sign_in)
    }

    /// Now, and not with the next look: what the program has open can be another way or another account. The owner has just clicked, so 1Password
    /// may ask them.
    fn asks_app(&mut self, line: &mut Line<'_>, sign_in: SignIn) -> Flow {
        let before = {
            let Some(mut state) = self.state() else {
                return Flow::HangsUp;
            };
            state.asking.is_wanted();
            state.asking.takes(self.part().now());
            state.begins();
            state.shown.now.standing()
        };
        match line.sign_in(sign_in) {
            Ok(_) => self.looks(line),
            Err(why) => self.has_looked(line, Err(why), before, false),
        }
    }

    /// What came of a sign-in with `op`.
    fn is_in(
        &mut self,
        said: Result<SignedIn, Trouble>,
        sign_in: SignIn,
        keeps: bool,
        before: Now,
    ) -> Flow {
        match said {
            Ok(SignedIn::Yes) => {
                self.waits = None;
                self.takes(sign_in, keeps);
                if let Some(mut state) = self.state() {
                    state.is_decided(Ok(()));
                }
                self.part().wants(Reason::Asked);
                self.tells();
                Flow::Goes
            }
            Ok(SignedIn::WantsCode) => {
                self.waits = Some(Waits {
                    sign_in,
                    keeps,
                    is_asked: true,
                });
                if let Some(mut state) = self.state() {
                    state.shown.now = Now::WantsCode;
                    state.is_decided(Ok(()));
                }
                self.tells();
                Flow::Goes
            }
            Err(why) => {
                let is_over = self.is_broken(&why);
                let why = match why {
                    Trouble::Stopped => Trouble::Other(HAS_STOPPED.into()),
                    why => why,
                };
                if let Some(mut state) = self.state() {
                    let hears = state.is_decided(Err(Refusal::Other(why.to_string())));
                    // Whoever has typed it still sees the page. If they have stopped waiting, the state says it.
                    state.shown.now = match hears {
                        true => before,
                        false => Now::Trouble(why),
                    };
                }
                self.tells();
                match is_over {
                    true => Flow::HangsUp,
                    false => Flow::Goes,
                }
            }
        }
    }

    fn has_code(&mut self, line: &mut Line<'_>, code: Secret, answer: Answer) -> Flow {
        let Some((way, _)) = self.begins_sign_in(answer) else {
            return Flow::HangsUp;
        };
        let waits = self.waits.take().or_else(|| {
            Some(Waits {
                sign_in: way.sign_in?,
                keeps: way.keeps,
                is_asked: false,
            })
        });
        let Some(Waits {
            sign_in,
            keeps,
            is_asked,
        }) = waits
        else {
            return self.is_in(Err(Trouble::WrongCode), SignIn::default(), false, Now::Off);
        };
        let asked = match is_asked {
            true => Ok(SignedIn::WantsCode),
            // A code counts once, and `op` waits for it only for so long.
            false => line.sign_in(sign_in.clone()),
        };
        let said = match asked {
            Ok(SignedIn::WantsCode) => line.code(code),
            said => said,
        };
        if said.is_err() {
            self.waits = Some(Waits {
                sign_in: sign_in.clone(),
                keeps,
                is_asked: false,
            });
        }
        self.is_in(said, sign_in, keeps, Now::WantsCode)
    }

    /// The way that counts from now on. **It is on the disk before anything comes or goes,** and never with a password that nobody wanted to be
    /// kept.
    fn takes(&mut self, mut sign_in: SignIn, keeps: bool) {
        let Some(mut state) = self.state() else {
            return;
        };
        sign_in.device = state.device.take().or(sign_in.device);
        if !keeps {
            sign_in.password = Secret::default();
        }
        let new = Way {
            sign_in: Some(sign_in),
            keeps,
            asked: state.asking.asked(),
            told: state.way.told,
        };
        let is_other = state.way.whose() != new.whose();
        let changes_all = |way: &Way| {
            let app = way.sign_in.as_ref().and_then(|own| own.app.as_ref());
            app.is_some_and(|app| app.changes == Changes::All)
        };
        let tries = changes_all(&new) && !changes_all(&state.way);
        state.way = new;
        state.is_refused = false;
        state.shows_way();
        let is_there = state.is_there;
        state.when.somebody_is_there(is_there, Instant::now());
        let written = state.writes_way();
        drop(state);
        if let Err(why) = written {
            self.service.inside().problem = disk::why(&why);
        }
        if is_other {
            // Another way can call everything otherwise. Whether it is the same account says the next list, and until then nothing is known but
            // that the owner has said yes to it.
            let before = std::mem::take(&mut self.known);
            self.known = Known {
                account: before.account,
                has_begun: before.has_begun,
                left_out: before.left_out,
                vaults: before.vaults,
                ..Known::default()
            };
            self.kept.clear();
        }
        if tries {
            self.known.tries_changes();
        }
        self.writes_known();
    }

    /// The box **Change passwords in 1Password, too**.
    fn changes(&mut self, line: &mut Line<'_>, changes: Changes) -> Flow {
        let sign_in = {
            let Some(state) = self.state() else {
                return Flow::HangsUp;
            };
            let Some(mut sign_in) = state.way.sign_in.clone() else {
                return Flow::Goes;
            };
            let Some(app) = &mut sign_in.app else {
                return Flow::Goes;
            };
            app.changes = changes;
            sign_in
        };
        self.takes(sign_in.clone(), true);
        self.asks_app(line, sign_in)
    }

    fn signs_out(&mut self) {
        self.known = Known::default();
        self.kept.clear();
        self.waits = None;
        // Before the files go, or somebody could write one of them anew.
        if let Some(mut state) = self.state() {
            state.way = Way::default();
            state.asking = Asking::default();
        }
        for name in [WAY, KNOWN] {
            if let Err(why) = self.service.disk.remove(name) {
                tracing::warn!("\"{name}\" stays on the disk: {why}");
                // Then it says nothing any more.
                self.writes(name, &Way::default());
            }
        }
        self.written = None;
        if let Some(mut state) = self.state() {
            state.has_begun = false;
            state.looks = false;
            state.device = None;
            state.when = When::default();
            state.shown = OnePassword::default();
        }
        self.tells();
    }

    // ---- A look ----

    /// The connection has ended, and it wasn't us.
    fn is_broken(&self, why: &Trouble) -> bool {
        *why == Trouble::Stopped
    }

    /// Another computer can have changed an entry that this one has never seen, and 1Password doesn't know it. So whoever has been away asks the
    /// repository first.
    fn waits_for_others(&mut self, is_eager: bool) {
        let is_behind = {
            let mut inside = self.service.inside();
            let Ok(open) = inside.open() else { return };
            travel::is_behind(open, Timestamp::now())
        };
        let is_too_soon = self
            .asked_others
            .is_some_and(|asked| asked.elapsed() < OTHERS_AGAIN);
        if !is_behind || is_too_soon || is_eager && self.known.has_begun {
            return;
        }
        self.asked_others = Some(Instant::now());
        if let Some(mut state) = self.state() {
            state.has_others = false;
        }
        self.service.tell(&Event::Look);
        let until = Instant::now() + self.service.setup.times.others;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let Some(state) = self.state() else { return };
            if state.has_others || left.is_zero() || !state.todo.is_empty() {
                return;
            }
            drop(state);
            self.part().waits(None, Some(left));
        }
    }

    fn looks(&mut self, line: &mut Line<'_>) -> Flow {
        self.waits_for_network = false;
        let (is_eager, was_awaited, standing) = {
            let Some(mut state) = self.state() else {
                return Flow::HangsUp;
            };
            state.begins();
            let is_eager = std::mem::take(&mut state.is_eager);
            let standing = state.shown.now.standing();
            if !self.known.has_begun && !matches!(state.shown.now, Now::First(_)) {
                state.shown.now = Now::Begins { done: 0, all: 0 };
            }
            (is_eager, state.looks, standing)
        };
        if was_awaited || !self.known.has_begun {
            self.tells();
        }
        self.waits_for_others(is_eager);
        if is_eager {
            self.known.try_everything();
        }
        let mut here = Entries {
            service: self.service,
            turn: self.turn,
            has_changed: false,
            told: None,
        };
        let mut there = Counts {
            line,
            service: self.service,
            turn: self.turn,
            shows: !self.known.has_begun,
            done: 0,
            all: 0,
        };
        let done = look(
            &mut here,
            &mut there,
            &mut self.known,
            &mut self.kept,
            Timestamp::now(),
        );
        let has_changed = here.has_changed;
        // The entries are on the disk, so this may say what has come of them.
        self.writes_known();
        if has_changed {
            self.service.entries_have_come();
        }
        self.has_looked(line, done, standing, has_changed)
    }

    /// What came of it gets into the state.
    fn has_looked(
        &mut self,
        line: &mut Line<'_>,
        done: Result<Outcome, Trouble>,
        before: Standing,
        has_changed: bool,
    ) -> Flow {
        let is_app = self.state().is_some_and(|state| state.way.is_app());
        let (outcome, trouble) = match done {
            Ok(outcome) => {
                let trouble = outcome.trouble.clone();
                (Some(outcome), trouble)
            }
            Err(why) => (None, Some(why)),
        };
        let has_stopped = trouble == Some(Trouble::Stopped);
        let now = Instant::now();
        let is_told = {
            let Some(mut state) = self.state() else {
                // It closes, and everything is as it should be.
                return Flow::HangsUp;
            };
            if has_stopped && !state.todo.is_empty() {
                // Somebody wants something else, and the thread has hung up for that.
                return Flow::HangsUp;
            }
            let trouble = match trouble {
                Some(Trouble::Stopped) => Some(Trouble::Other(HAS_STOPPED.into())),
                trouble => trouble,
            };
            // The app has a network of its own, and nobody here hears of that.
            let paced = trouble
                .as_ref()
                .filter(|why| !(is_app && **why == Trouble::NoNetwork));
            state.when.ends(paced, now);
            if *state.settled != self.known.settled {
                state.settled = Arc::new(self.known.settled.clone());
            }
            let mut has_news = false;
            if let Some(outcome) = &outcome {
                let shown = &mut state.shown;
                // Such as a password that was changed here and doesn't go there. Its entry says so right away.
                has_news = outcome.first.is_none()
                    && (shown.waits, &shown.stays) != (outcome.waits, &outcome.stays)
                    || shown.holds != outcome.holds;
                shown.vaults.clone_from(&outcome.vaults);
                shown.same = outcome.same;
                shown.holds = outcome.holds;
                if outcome.first.is_none() {
                    shown.waits = outcome.waits;
                    shown.stays.clone_from(&outcome.stays);
                }
            }
            let next = match (&trouble, outcome) {
                (Some(Trouble::WrongSignIn), _) if !is_app => {
                    state.is_refused = true;
                    Now::WantsPassword
                }
                (Some(Trouble::WrongCode), _) if !is_app => Now::WantsCode,
                (Some(why), _) => Now::Trouble(why.clone()),
                (
                    None,
                    Some(Outcome {
                        first: Some(first), ..
                    }),
                ) => Now::First(first),
                (None, Some(outcome)) if !outcome.asks.is_empty() => Now::Asks(outcome.asks),
                (None, _) => Now::Same,
            };
            let mut is_first = false;
            if trouble.is_none() && self.known.has_begun {
                let last = state.shown.last.replace(Timestamp::now());
                is_first = last.is_none();
            }
            if rests(&next) {
                state.when.rests();
            }
            // The owner has said something since, and the next look is about that.
            let is_answered = !state.todo.is_empty();
            let next = match next {
                Now::First(_) | Now::Asks(_) if is_answered => Now::Looks,
                next => next,
            };
            let last = std::mem::replace(&mut state.shown.now, next).standing();
            let is_other =
                last != state.shown.now.standing() || state.shown.now.standing() != before;
            let was_awaited = state.looks;
            let again = std::mem::take(&mut state.looks_again)
                && (trouble.is_none() || state.asking.is_awaited());
            if !again {
                state.asking.has_looked(trouble.is_none());
            }
            state.has_looked = true;
            state.looks &= is_answered || again;
            state.is_decided(Ok(()));
            // Those in between without news are nobody's business.
            let is_news = is_other || is_first || has_changed || has_news;
            was_awaited || is_news || !self.known.has_begun
        };
        if is_told {
            self.tells();
        }
        if has_stopped {
            return Flow::HangsUp;
        }
        let has_no_network = self.state().is_some_and(|state| !state.when.has_network());
        if has_no_network && !is_app {
            self.waits_for_network = line.waits_for_network().is_ok();
        }
        Flow::Goes
    }

    // ---- The disk ----

    fn writes<T: Serialize>(&self, name: &str, what: &T) {
        let mut text = Zeroizing::new(Vec::with_capacity(16 * 1024));
        let written = serde_json::to_writer(&mut *text, what).map_err(io::Error::from);
        if let Err(why) = written.and_then(|()| self.own.write(name, &text)) {
            tracing::warn!("\"{name}\" can't be written: {why}");
            self.service.inside().problem = disk::why(&why);
        }
    }

    /// Only if it is another one than before. A look every two minutes mustn't keep the disk busy.
    fn writes_known(&mut self) {
        if !self.state().is_some_and(|state| state.way.is_on()) && self.written.is_none() {
            return;
        }
        let mut text = Zeroizing::new(Vec::with_capacity(64 * 1024));
        if let Err(why) = serde_json::to_writer(&mut *text, &self.known) {
            tracing::error!("What is known about 1Password can't be written: {why}");
            return;
        }
        let sum: [u8; 32] = Sha256::digest(&*text).into();
        if self.written == Some(sum) {
            return;
        }
        match self.own.write(KNOWN, &text) {
            Ok(()) => self.written = Some(sum),
            Err(why) => tracing::warn!("\"{KNOWN}\" can't be written: {why}"),
        }
    }
}

fn read<T: for<'a> Deserialize<'a>>(own: &Own, name: &str) -> Option<T> {
    let text = own.read(name).unwrap_or_else(|why| {
        tracing::warn!("\"{name}\" is lost: {why}");
        None
    });
    serde_json::from_slice(&text?).ok()
}

fn is_readable(stream: &UnixStream) -> bool {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut ends = [PollFd::new(stream, PollFlags::IN)];
    poll(&mut ends, Some(&now)).is_ok_and(|ready| ready > 0)
}

/// Whether only the owner can say how it goes on. Then nothing asks every two minutes.
fn rests(now: &Now) -> bool {
    match now {
        Now::First(_) | Now::WantsCode | Now::WantsPassword => true,
        Now::Trouble(why) => matches!(
            why,
            Trouble::AnotherAccount
                | Trouble::OtherSignIn
                | Trouble::NoProgram
                | Trouble::App(
                    AtApp::SaidNo
                        | AtApp::RanOut
                        | AtApp::Silent
                        | AtApp::NoSuchAccount
                        | AtApp::NotUnderstood
                )
        ),
        _ => false,
    }
}

// ---- What the service says in between ----

struct Assists<'a> {
    service: &'a Service,
    turn: u64,
}

impl Assists<'_> {
    fn state(&self) -> Option<MutexGuard<'_, State>> {
        let state = self.service.one_password.state();
        (state.turn == self.turn).then_some(state)
    }

    fn shows(&self, now: Now) {
        let is_other = self.state().is_some_and(|mut state| {
            let is_other = state.shown.now != now;
            state.shown.now = now;
            // Whoever has clicked on **Sign In** should see that now.
            state.is_decided(Ok(()));
            is_other
        });
        if is_other {
            self.service.tell_state();
        }
    }
}

impl Helps for Assists<'_> {
    fn sign_in(&mut self) -> Option<SignIn> {
        let mut state = self.state()?;
        let sign_in = state.way.sign_in.clone()?;
        if sign_in.app.is_some() {
            let may = state.asking.takes(self.service.one_password.now());
            state.writes_asked();
            return may.then_some(sign_in);
        }
        // The password isn't kept, or 1Password doesn't take it any more.
        let has_word = !sign_in.password.is_empty() || sign_in.token.is_some();
        (has_word && !state.is_refused).then_some(sign_in)
    }

    fn signed_in(&mut self, _: &str, device: Secret) {
        let Some(mut state) = self.state() else {
            return;
        };
        state.asking.ends(None, self.service.one_password.now());
        state.writes_asked();
        state.device = Some(device.clone()).filter(|device| !device.is_empty());
        if state.shown.now == Now::Trouble(Trouble::App(AtApp::WaitsForClick)) {
            state.shown.now = match state.has_begun {
                true => Now::Looks,
                false => Now::Begins { done: 0, all: 0 },
            };
        }
        let Some(sign_in) = &mut state.way.sign_in else {
            return;
        };
        if device.is_empty() || sign_in.device.as_ref() == Some(&device) {
            return;
        }
        // At once. Without it, the next sign-in would look like another computer and ask for the second factor.
        sign_in.device = Some(device);
        let _ = state.writes_way();
    }

    fn is_not_in(&mut self, why: &Trouble) {
        if let Some(mut state) = self.state() {
            state
                .asking
                .ends(Some(why), self.service.one_password.now());
            state.writes_asked();
        }
    }

    fn why_not(&self) -> Trouble {
        match self.state() {
            Some(state) if state.way.is_app() => state.asking.why_not(),
            Some(_) => Trouble::WrongSignIn,
            None => Trouble::Stopped,
        }
    }

    fn connect(&mut self) -> Result<OwnedFd, Trouble> {
        let not_yet = Trouble::App(AtApp::NotYet);
        let link = self.state().and_then(|state| state.link.clone());
        let app = link.ok_or(not_yet)?.connect(|peer| {
            // The guard looks at whoever listens there, before a word is said.
            let who = self.service.guard.who(&peer.process());
            let is_app = &self.service.one_password.is_app;
            let is_app = *is_app.lock().unwrap_or_else(PoisonError::into_inner);
            is_app(&who.ok_or("Another program")?)
        })?;
        if let Some(mut state) = self.state() {
            state.asking.is_at_app();
        }
        Ok(app)
    }

    fn waits_for_click(&mut self) {
        if let Some(mut state) = self.state() {
            // Now, because the computer can be off before somebody clicks.
            state.asking.comes_up(self.service.one_password.now());
            state.writes_asked();
        }
        self.shows(Now::Trouble(Trouble::App(AtApp::WaitsForClick)));
    }

    fn fetches(&mut self, done: u64, all: u64) {
        self.shows(Now::Fetches { done, all });
    }
}

/// Counts what comes the first time, because somebody watches.
struct Counts<'a, 'b> {
    line: &'a mut Line<'b>,
    service: &'a Service,
    turn: u64,
    shows: bool,
    done: usize,
    all: usize,
}

impl Counts<'_, '_> {
    fn shows(&self) {
        if !self.shows {
            return;
        }
        {
            let mut state = self.service.one_password.state();
            if state.turn != self.turn || matches!(state.shown.now, Now::First(_)) {
                return;
            }
            let (done, all) = (self.done, self.all);
            state.shown.now = Now::Begins { done, all };
            state.is_decided(Ok(()));
        }
        self.service.tell_state();
    }
}

impl There for Counts<'_, '_> {
    fn list(&mut self) -> Result<List, Trouble> {
        let list = self.line.list()?;
        self.all = list.lines.len();
        self.shows();
        Ok(list)
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        let got = self.line.get(keys)?;
        self.done += keys.len();
        self.shows();
        Ok(got)
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.line.check(keys)
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.line.write(write)
    }
}

// ---- The entries ----

/// The entries of Doma Keys for one look. Each call takes the lock of the service for itself, and **after Doma Keys has begun to close, none
/// does anything any more.**
struct Entries<'a> {
    service: &'a Service,
    turn: u64,
    has_changed: bool,
    told: Option<Instant>,
}

fn time(at: &Stamp) -> Timestamp {
    let time = i64::try_from(at.time).ok();
    let time = time.and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or(Timestamp::MAX)
}

/// What an entry has in common with its item.
pub(crate) fn common(entry: &doma_vault::Entry) -> Common {
    Common::read(
        entry
            .all_elsewhere()
            .map(|(name, note)| (name, note.text.as_str())),
    )
}

/// [`Short::state`]: a checksum of the times of all values that count.
fn state_of(entry: &doma_vault::Entry) -> u64 {
    let mut sum = Sha256::new();
    let mut add = |name: &str, at: Option<&Stamp>| {
        let (time, by) = at.map_or((0, ""), |at| (at.time, at.by.as_str()));
        for text in [name.as_bytes(), by.as_bytes()] {
            sum.update((text.len() as u64).to_ne_bytes());
            sum.update(text);
        }
        sum.update(time.to_ne_bytes());
    };
    for (name, values) in entry.fields() {
        add(name, values.first().map(|value| &value.at));
    }
    add("", entry.deleted());
    let sum = sum.finalize();
    sum.iter()
        .take(8)
        .fold(0, |all, byte| all << 8 | u64::from(*byte))
}

fn short(id: Id, entry: &doma_vault::Entry, computer: &str) -> Short {
    let common = common(entry);
    let text = |name: &str| entry.get(name).unwrap_or_default().to_owned();
    let websites = entry
        .names()
        .filter(|name| name.starts_with(field::WEBSITE));
    Short {
        id,
        kind: Kind::parse(&entry.kind),
        title: text(field::TITLE),
        from: text(field::FROM),
        user: text(field::USER),
        websites: websites.map(text).collect(),
        item: common.item,
        before: common.before,
        item_state: common.state,
        state: state_of(entry),
        made: time(&entry.made),
        is_own: entry.made.by == computer,
        is_deleted: entry.deleted().is_some(),
        instead: Instead::of(entry.names()),
    }
}

fn whole(id: &Id, entry: &doma_vault::Entry) -> Entry {
    let fields = entry.fields().filter_map(|(name, values)| {
        let (now, earlier) = values.split_first()?;
        let earlier = earlier.iter().filter_map(|value| value.text.as_deref());
        let field = Field {
            text: now.text.as_deref().map(Secret::new),
            since: time(&now.at),
            earlier: earlier.map(Secret::new).collect(),
            is_typed: ![Step::BY, "import"].contains(&now.at.by.as_str()),
            has_forgotten: entry.has_forgotten(name),
        };
        Some((name.to_owned(), field))
    });
    Entry {
        id: id.clone(),
        kind: Kind::parse(&entry.kind),
        fields: fields.collect(),
        deleted: entry.deleted().map(time),
        common: common(entry),
        state: state_of(entry),
    }
}

/// Somebody takes the entry out of **Deleted**.
pub(crate) fn brings_back(entry: &mut doma_vault::Entry, at: Stamp) {
    let is_deleted = entry.deleted().is_some();
    if let Some((name, text)) = common(entry).note_when_back().filter(|_| is_deleted) {
        let last = entry.elsewhere(&name).map_or(0, |note| note.version);
        entry.note_elsewhere(&name, at.time.max(last.saturating_add(1)), &text);
    }
    entry.bring_back(at);
}

/// The entry as it is after this step. `None` if there is none to begin with.
fn after(was: Option<&doma_vault::Entry>, step: &Step) -> Option<doma_vault::Entry> {
    let stamp = |last: Option<u64>| Stamp {
        time: step.stamp(last),
        by: Step::BY.into(),
    };
    let mut entry = match (was, &step.new) {
        (Some(was), _) => was.clone(),
        (None, Some((kind, made))) => {
            let made = Stamp {
                time: u64::try_from(made.as_millisecond()).unwrap_or(1),
                by: Step::BY.into(),
            };
            doma_vault::Entry::new(kind.as_str(), made)
        }
        (None, None) => return None,
    };
    let deleted = entry.deleted().map(|at| at.time);
    debug_assert!(
        deleted.is_none() || step.brings_back || step.take.is_empty() && step.before.is_empty()
    );
    if step.brings_back {
        entry.bring_back(stamp(deleted));
    }
    for (name, text) in &step.take {
        let last = entry.since(name).map(|at| at.time).max(deleted);
        entry.set(name, text.as_ref().map(Secret::reveal), stamp(last));
    }
    // Behind the value that counts. A time that two values share is no harm: the name of the computer decides.
    let behind = |entry: &doma_vault::Entry, name: &str, by: u64| Stamp {
        time: entry.since(name).map_or(1, |at| at.time.saturating_sub(by)),
        by: Step::BY.into(),
    };
    let knows = |entry: &doma_vault::Entry, name: &str, text: &str| {
        let mut earlier = entry.earlier(name).iter();
        entry.get(name) == Some(text) || earlier.any(|value| value.text.as_deref() == Some(text))
    };
    for (name, text) in &step.before {
        if !knows(&entry, name, text.reveal()) {
            let at = behind(&entry, name, 1);
            entry.put(name, Some(text.reveal()), at);
        }
    }
    for (text, number) in step.older.iter().zip(2..) {
        let has_one = entry.get(field::PASSWORD).is_some();
        if has_one && !knows(&entry, field::PASSWORD, text.reveal()) {
            let at = behind(&entry, field::PASSWORD, number);
            entry.put(field::PASSWORD, Some(text.reveal()), at);
        }
    }
    for (name, text) in &step.notes {
        let last = entry.elsewhere(name).map(|note| note.version);
        entry.note_elsewhere(name, step.version(last), text);
    }
    if step.deletes {
        let newest = entry.next(step.stamp(None), Step::BY);
        entry.delete(newest);
    }
    Some(entry)
}

impl Entries<'_> {
    fn with<T>(&self, does: impl FnOnce(&mut Open) -> T) -> Result<T, Trouble> {
        let mut inside = self.service.inside();
        if self.service.one_password.state().turn != self.turn {
            return Err(Trouble::Stopped);
        }
        inside.open().map(does).map_err(|_| Trouble::Stopped)
    }
}

impl Here for Entries<'_> {
    fn all(&mut self) -> Result<Vec<Short>, Trouble> {
        let computer = self.service.setup.computer.as_str();
        self.with(|open| {
            let entries = open.vault.entries();
            let all = entries.filter_map(|(path, entry)| Some(short(id(path)?, entry, computer)));
            all.collect()
        })
    }

    fn locked(&mut self) -> Result<BTreeSet<Id>, Trouble> {
        self.with(|open| open.vault.locked().filter_map(id).collect())
    }

    fn is_behind(&mut self) -> bool {
        self.with(|open| travel::is_behind(open, Timestamp::now()))
            .unwrap_or_default()
    }

    fn entry(&mut self, id: &Id) -> Result<Option<Entry>, Trouble> {
        self.with(|open| open.vault.get(&path(id)).map(|entry| whole(id, entry)))
    }

    fn apply(&mut self, step: Step) -> Result<Applied, Trouble> {
        let name = path(&step.id);
        let applied = self.with(|open| {
            let was = open.vault.get(&name);
            if step.was != was.map(state_of) {
                return Ok((Applied::Changed, false));
            }
            let Some(new) = after(was, &step) else {
                return Ok((Applied::Changed, false));
            };
            let state = state_of(&new);
            if was == Some(&new) {
                return Ok((Applied::Yes(state), false));
            }
            let entries = BTreeMap::from([(name.clone(), new)]);
            match open.vault.put_all(entries) {
                Ok(()) => {}
                // This one can't be kept, and all others can.
                Err(Error::Other(why)) => return Ok((Applied::Refused(why), false)),
                Err(Error::Io { error, .. }) => return Err(Trouble::Other(disk::why(&error))),
                Err(why) => return Err(Trouble::Other(why.to_string())),
            }
            checks::is_different(&mut open.here, &step.id);
            if step.deletes {
                open.here
                    .deleted
                    .insert(step.id.to_string(), Timestamp::now());
            }
            if step.brings_back {
                open.here.deleted.remove(step.id.as_str());
            }
            if step.had_another {
                travel::had_another(open, &step.id);
            }
            Ok((Applied::Yes(state), true))
        })?;
        let (applied, is_other) = applied?;
        if is_other {
            self.has_changed = true;
            // A list in Firefox can wait for just this one.
            let is_time = self.told.is_none_or(|told| told.elapsed() > OFTEN);
            if is_time {
                self.told = Some(Instant::now());
                self.service.tell(&Event::Changed);
            }
        }
        Ok(applied)
    }
}
