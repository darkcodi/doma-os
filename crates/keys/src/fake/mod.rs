//! A whole Doma Keys in memory, for the tests of windows and programs, and for virtual screens. It keeps to the rules of [`crate::may`],
//! because it answers through the same [`door`](crate::door) as the real one.
//!
//! ```
//! use doma_keys::fake::Fake;
//! use doma_keys::{Client, Reply, Request, Role};
//! let folder = tempfile::tempdir()?;
//! let keys = Fake::with_content();
//! keys.serve(&folder.path().join("owner"), Role::Window)?;
//! let mut window = Client::at(&folder.path().join("owner"))?;
//! let Ok(Reply::Rows(rows)) = window.ask(&Request::Rows { apps: false }) else { panic!() };
//! assert_eq!(rows.iter().filter(|row| row.deleted.is_none()).count(), 17);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod content;
pub mod one_password;
mod wish;

use crate::core::{Core, Feed, OldFile, Values};
use crate::entry::{Details, Earlier, Field, NewEntry, Row, Used, field, is_secret};
use crate::firefox::Offer;
use crate::request::*;
use crate::status::*;
use crate::{Asker, Code, Id, Kind, Role, Secret, Use, door};
use doma_guard::{Answer, By, Entry as Line, Program, Question, Verdict, Who};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What opens it.
pub const PASSWORD: &str = "amber";

/// What an encrypted copy of this one is. Each letter behind it is an entry that doesn't open.
const SEALED_COPY: &[u8] = b"DOMA KEYS COPY 1\nmade-up";

/// One value, since when, and from which computer. `None` if the field was taken away.
type Value = (Timestamp, String, Option<Secret>);

#[derive(Clone)]
pub(crate) struct Item {
    id: Id,
    kind: Kind,
    /// The newest value first.
    fields: BTreeMap<String, Vec<Value>>,
    made: Timestamp,
    used: Option<Used>,
    deleted: Option<Timestamp>,
    /// The files that it is gone from.
    left: BTreeMap<String, Timestamp>,
}

impl Item {
    fn new(id: &str, entry: NewEntry, at: Timestamp, on: &str) -> Item {
        let mut item = Item {
            id: Id::parse(id).expect("a number of an entry"),
            kind: entry.kind,
            fields: BTreeMap::new(),
            made: entry.made.unwrap_or(at),
            used: None,
            deleted: None,
            left: BTreeMap::new(),
        };
        for (name, value, until) in entry.earlier {
            item.set(&name, Some(value), until, on);
        }
        let changed = entry.changed.unwrap_or(at);
        for (name, value) in entry.fields {
            item.set(&name, Some(value), changed, on);
        }
        item
    }

    fn get(&self, name: &str) -> Option<&Secret> {
        self.fields.get(name)?.first()?.2.as_ref()
    }

    fn plain(&self, name: &str) -> String {
        let value = self.get(name).filter(|_| !is_secret(&self.kind, name));
        value.map(|value| value.reveal().into()).unwrap_or_default()
    }

    fn set(&mut self, name: &str, value: Option<Secret>, at: Timestamp, on: &str) {
        if self.get(name) != value.as_ref() {
            let values = self.fields.entry(name.into()).or_default();
            values.insert(0, (at, on.into(), value));
            values.truncate(11);
        }
    }

    pub(crate) fn is_called(&self, title: &str) -> bool {
        self.plain(field::TITLE) == title
    }

    fn names(&self) -> impl Iterator<Item = &String> {
        let there = |(_, values): &(&String, &Vec<Value>)| values[0].2.is_some();
        self.fields.iter().filter(there).map(|(name, _)| name)
    }

    pub(crate) fn row(&self) -> Row {
        let names: Vec<&str> = self.names().map(String::as_str).collect();
        let get = |name: &str| self.get(name).map(Secret::reveal);
        let changed = self.fields.values().flatten().map(|(at, ..)| *at).max();
        let was_in = self
            .fields
            .iter()
            .filter(|(name, _)| name.starts_with(field::WAS_IN));
        let was_in = was_in.filter_map(|(_, values)| {
            let file = values[0].2.as_ref()?.reveal();
            let left = self.left.get(file);
            Some(WasIn {
                file: file.into(),
                until: left.copied().unwrap_or(Timestamp::MAX),
                still: left.is_none(),
            })
        });
        Row {
            changed: changed.unwrap_or(self.made),
            used: self.used.clone(),
            deleted: self.deleted,
            was_in: was_in.collect(),
            ..Row::of(self.id.clone(), &self.kind, &names, get, self.made)
        }
    }

    fn details(&self) -> Details {
        let field = |(name, values): (&String, &Vec<Value>)| Field {
            name: name.clone(),
            value: self
                .get(name)
                .filter(|_| !is_secret(&self.kind, name))
                .map(|value| value.reveal().into()),
            since: values[0].0,
            on: values[0].1.clone(),
            is_gone: values[0].2.is_none(),
            earlier: values[1..]
                .iter()
                .map(|(since, on, value)| Earlier {
                    since: *since,
                    on: on.clone(),
                    is_gone: value.is_none(),
                })
                .collect(),
        };
        Details {
            row: self.row(),
            fields: self.fields.iter().map(field).collect(),
        }
    }
}

#[derive(Default)]
struct World {
    items: Vec<Item>,
    status: Status,
    hints: Vec<Hint>,
    /// What the owner wants to hear nothing of any more.
    ignored: Vec<Hint>,
    computers: Vec<Computer>,
    asking: Vec<Asking>,
    never: BTreeSet<String>,
    not_saved: Vec<String>,
    /// What the pretended guard says, and what it was asked.
    answers: VecDeque<Answer>,
    asked: Vec<Question>,
    log: Vec<Line>,
    /// Who may do what for a while.
    allowed: BTreeSet<(String, String)>,
    /// What the owner clicks in the next lists.
    clicks: VecDeque<Option<usize>>,
    offered: Vec<Offer>,
    /// Lists that wait for a click: whether it is a balloon, and who waits.
    open: BTreeMap<u64, (bool, Sender<Option<usize>>)>,
    /// How many rows have come to a list since it opened.
    rows: BTreeMap<u64, usize>,
    /// Lists that somebody has closed.
    closed: BTreeSet<u64>,
    feeds: Vec<Arc<Feed>>,
    desk: Option<Arc<Feed>>,
    buses: VecDeque<Vec<OwnedFd>>,
    /// The way to the app of 1Password, if somebody has brought it.
    link: Option<crate::link::Link>,
    /// Files of oo7, and whether one of them is still closed.
    old: Vec<OldFile>,
    old_waits: bool,
    disk_is_full: bool,
    /// Why nobody can say what there is to look at.
    no_hints: Option<Refusal>,
    /// Who [`Core::who`] finds, and what [`Core::look`] says.
    somebody: Option<Asker>,
    seen: Option<String>,
    /// For a test with real processes.
    finds: Option<Arc<Finds>>,
    looks: Option<Arc<Looks>>,
    /// What somebody has typed is worth one sign-in.
    spent: BTreeSet<(i32, u64)>,
    runs: crate::Runs,
    takes: BTreeMap<String, Id>,
    draft: Option<Secret>,
    /// How often somebody has handed one over.
    drafts: usize,
    only_i_read_it: bool,
    one_password: crate::one_password::OnePassword,
    needs_you: bool,
    /// The set of another computer, before this one belongs to it.
    inside: Option<Inside>,
    at_host: AtHost,
    own_key: Option<String>,
    /// The time that a picture or a virtual screen has. `None`: the real one.
    clock: Option<Timestamp>,
    /// So many values are left until the minute is over.
    gives: Option<usize>,
    /// Every password that was in the list, also if its line was ignored.
    leaks: Vec<Hint>,
    /// Which values somebody has got: `shop: env/DATABASE_URL`.
    revealed: Vec<String>,
    last: u128,
}

type Finds = dyn Fn(Arc<OwnedFd>) -> Option<Asker> + Send + Sync;
type Looks = dyn Fn(&Asker) -> Option<String> + Send + Sync;

/// Copies share what is in there.
#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<World>>);

fn feed(feeds: &mut Vec<Arc<Feed>>, event: &Event) {
    feeds.retain(|feed| feed.send(event.clone()));
}

impl Fake {
    /// Open and empty.
    pub fn new() -> Fake {
        let fake = Fake::default();
        fake.world().status = Status {
            state: State::Open,
            apps_open: true,
            computer: "pc".into(),
            travel: Travel::NoWords,
            ..Status::default()
        };
        fake
    }

    /// The entries, hints and computers of the approved pictures.
    pub fn with_content() -> Fake {
        Fake::with_content_at(&content::now())
    }

    /// The same, as if it was now. On a virtual screen, that is what `DOMA_CLOCK` says.
    pub fn with_content_at(now: &Timestamp) -> Fake {
        let fake = Fake::new();
        let mut world = fake.world();
        world.clock = Some(*now);
        world.items = content::items(now);
        let id = |title: &str| {
            let item = world
                .items
                .iter()
                .find(|item| item.plain(field::TITLE) == title);
            item.map(|item| item.id.clone())
                .expect("it is in the content")
        };
        let (npm, library, crates) = (id("npm"), id("Library"), id("crates.io"));
        let hint = |id: &Id, about| Hint {
            id: Some(id.clone()),
            about,
        };
        world.hints = vec![
            hint(&crates, About::Ends(jiff::civil::date(2027, 1, 11))),
            hint(&npm, About::SameAs(vec![library.clone()])),
            hint(&library, About::Weak),
        ];
        let last = Some(*now);
        world.status.travel = Travel::Together { last, waits: false };
        let computer = |name: &str, is_this| Computer {
            name: name.into(),
            is_this,
            last,
        };
        world.computers = vec![computer("pc", true), computer("laptop", false)];
        world.at_host.paper = Some(Paper {
            by: "pc".into(),
            mark: "7C429B16D830".into(),
            line: "ssh-ed25519 AAAAmadeup doma-recovery".into(),
            is_at_host: Some(true),
        });
        drop(world);
        fake
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Which program of the owner has brought the way to the app of 1Password. Nobody asks it for anything here.
    pub fn has_link(&self) -> bool {
        self.world().link.is_some()
    }

    /// Hangs up, as a service that is replaced.
    pub fn drops_link(&self) {
        self.world().link = None;
    }

    /// Answers on this socket until the program ends, and takes everybody there for this role.
    pub fn serve(&self, socket: &Path, role: Role) -> std::io::Result<()> {
        self.serve_to(socket, move |_| role)
    }

    /// For a virtual screen: it goes by the name of the program. **The real one doesn't believe a name.**
    pub fn serve_by_name(&self, socket: &Path) -> std::io::Result<()> {
        self.serve_to(socket, role_of)
    }

    fn serve_to(
        &self,
        socket: &Path,
        role: impl Fn(i32) -> Role + Send + Sync + 'static,
    ) -> std::io::Result<()> {
        let listener = UnixListener::bind(socket)?;
        let core = Arc::new(self.clone());
        let who = move |peer: &door::Peer| {
            let process = Some(peer.process());
            Some(Asker {
                process,
                ..asker(role(peer.pid()))
            })
        };
        std::thread::spawn(move || door::serve(listener, core, who));
        Ok(())
    }

    /// The answer to the next question that has none yet. Without one it is **Once**.
    pub fn will_say(&self, answer: Answer) {
        self.world().answers.push_back(answer);
    }

    /// The owner clicks this in the next list, or closes it. Without that, a list waits for [`Request::Chosen`].
    pub fn will_click(&self, row: Option<usize>) {
        self.world().clicks.push_back(row);
    }

    /// Everybody whom a front end asks about is this one. Without that, it is Claude Code in the folder `shop`.
    pub fn everybody_is(&self, asker: Asker) {
        self.world().somebody = Some(asker);
    }

    /// What `doma-key-look` says about everybody.
    pub fn will_look(&self, said: &str) {
        self.world().seen = Some(said.into());
    }

    /// Whoever asks is found out by this, for a test with real processes.
    pub fn finds_with(
        &self,
        finds: impl Fn(Arc<OwnedFd>) -> Option<Asker> + Send + Sync + 'static,
    ) {
        self.world().finds = Some(Arc::new(finds));
    }

    /// The same for what they are about to do.
    pub fn looks_with(&self, looks: impl Fn(&Asker) -> Option<String> + Send + Sync + 'static) {
        self.world().looks = Some(Arc::new(looks));
    }

    /// Sends this to every window and to the carrier.
    pub fn tell(&self, event: Event) {
        feed(&mut self.world().feeds, &event);
    }

    pub fn asked(&self) -> Vec<Question> {
        self.world().asked.clone()
    }

    /// Whether something on the desktop shows the lists.
    pub fn has_desk(&self) -> bool {
        self.world().desk.is_some()
    }

    pub fn offered(&self) -> Vec<Offer> {
        self.world().offered.clone()
    }

    pub fn logged(&self) -> Vec<Line> {
        self.world().log.clone()
    }

    /// So many values, and then [`Refusal::TooOften`], as the service does it for a minute. `None`: as many as somebody wants.
    pub fn gives_only(&self, values: Option<usize>) {
        self.world().gives = values;
    }

    /// Which values somebody has got: `shop: env/DATABASE_URL`.
    pub fn revealed(&self) -> Vec<String> {
        self.world().revealed.clone()
    }

    pub fn add(&self, entry: NewEntry) -> Id {
        let mut world = self.world();
        world.add(entry)
    }

    /// The value itself, for a test that wants to see what has arrived.
    pub fn value(&self, id: &Id, name: &str) -> Option<Secret> {
        let world = self.world();
        world.item(id).ok()?.get(name).cloned()
    }

    /// Something to look at. The wishes have the usual ones.
    pub fn has_hint(&self, hint: Hint) {
        let mut world = self.world();
        world.hints.push(hint);
        world.changed();
    }

    /// It is gone, and nobody hears of it.
    pub fn forget_entry(&self, id: &Id) {
        self.world().items.retain(|item| item.id != *id);
    }

    pub fn set_state(&self, state: State) {
        self.world().set_state(state);
    }

    /// Nobody has signed in yet, for example. A locked screen leaves the passwords of apps open.
    pub fn set_apps_open(&self, open: bool) {
        let mut world = self.world();
        world.status.apps_open = open;
        world.changed();
    }

    /// As the screen does it. Whoever watches has a moment to hand over what is half typed, and with nobody there it happens at once.
    pub fn lock(&self) {
        self.tell(Event::Closing);
        let before = {
            let mut world = self.world();
            if world.feeds.is_empty() {
                return world.set_state(State::Locked);
            }
            world.drafts
        };
        let keys = self.clone();
        std::thread::spawn(move || {
            let has_come = || keys.world().drafts > before;
            let until = std::time::Instant::now() + Duration::from_millis(250);
            while !has_come() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            keys.set_state(State::Locked);
        });
    }

    /// A full disk, or no guard.
    pub fn has_problem(&self, problem: &str) {
        let mut world = self.world();
        world.status.problem = problem.into();
        world.changed();
    }

    /// Apps can still read, and nothing that they save is kept.
    pub fn has_a_full_disk(&self, is_full: bool) {
        self.world().disk_is_full = is_full;
    }

    /// From now on, it can't say what there is to look at. `None`: it can again.
    pub fn has_no_hints(&self, why: Option<Refusal>) {
        let mut world = self.world();
        world.no_hints = why;
        world.changed();
    }

    /// What the desktop has said about something that couldn't be saved.
    pub fn said_not_saved(&self) -> Vec<String> {
        self.world().not_saved.clone()
    }

    pub fn set_travel(&self, travel: Travel) {
        let mut world = self.world();
        world.status.travel = travel;
        world.changed();
    }

    /// The words on the paper have this mark.
    pub fn has_paper(&self, mark: &str) {
        if let Some(paper) = &mut self.world().at_host.paper {
            paper.mark = mark.into();
        }
    }

    pub fn set_add_on(&self, add_on: AddOn) {
        let mut world = self.world();
        world.status.add_on = add_on;
        world.changed();
    }

    /// The files of oo7 that came with the desk.
    pub fn old(&self) -> Vec<OldFile> {
        self.world().old.clone()
    }

    /// As if one of them opens only with another password.
    pub fn set_old_waits(&self, waits: bool) {
        self.world().old_waits = waits;
    }

    /// The repository has the set of another computer, and this one knows nothing of it but that. The words are [`content::words`].
    pub fn finds(&self, inside: Inside) {
        let mut world = self.world();
        world.status.travel = Travel::Found {
            at: None,
            by: inside.by.clone(),
            computers: inside.computers.clone(),
        };
        world.computers.retain(|computer| computer.is_this);
        world.at_host = AtHost::default();
        world.inside = Some(inside);
        world.changed();
    }

    /// What the Git host knows, and what the carrier has said its key is.
    pub fn at_host(&self) -> (AtHost, Option<String>) {
        let world = self.world();
        (world.at_host.clone(), world.own_key.clone())
    }

    /// Another computer wants to be let in.
    pub fn wants_in(&self, name: &str, code: &str) {
        let mut world = self.world();
        world.asking.push(Asking {
            name: name.into(),
            code: code.into(),
        });
        world.changed();
    }

    /// The desk hears that nobody has answered a question. `false` without one.
    pub(crate) fn has_no_answer(&self, said: &str) -> bool {
        let desk = self.world().desk.clone();
        desk.is_some_and(|desk| desk.send(Event::Unanswered { said: said.into() }))
    }

    /// Asks as the guard does, but nobody sees a window.
    fn ask(&self, question: Question, by: &Asker) -> Verdict {
        let mut world = self.world();
        let allowed = (by.by.line.clone(), question.item.clone());
        let is_covered = question.minutes > 0 && world.allowed.contains(&allowed);
        let answer = match is_covered {
            true => Answer::Until,
            false => {
                world.asked.push(question.clone());
                let answer = world.answers.pop_front().unwrap_or(Answer::Once);
                match answer {
                    // The window offers nothing else then.
                    Answer::Until if question.minutes == 0 => Answer::Once,
                    answer => answer,
                }
            }
        };
        if answer == Answer::Until {
            world.allowed.insert(allowed);
        }
        let at = world.now();
        world.log.push(Line {
            at,
            kind: question.kind,
            program: question.program,
            what: question.what,
            by: by.by.clone(),
            answer,
            item: question.item,
            used: question.used,
            seen: question.seen && answer.is_yes(),
            private: question.private,
            ..Line::default()
        });
        Verdict {
            answer,
            until: None,
        }
    }

    fn agrees(&self, question: Question, by: &Asker) -> Result<Answer, Refusal> {
        let said = crate::unanswered(&question, &by.by);
        match self.ask(question, by).answer {
            answer if answer.is_yes() => Ok(answer),
            Answer::Nobody => {
                self.has_no_answer(&said);
                Err(Refusal::Nobody)
            }
            _ => Err(Refusal::No),
        }
    }
}

/// The chain of somebody: name, whether the owner has typed it, and the process first. All of them are the system's own files.
pub fn chain(names: &[(&str, bool)]) -> Asker {
    let programs = names.iter().enumerate().map(|(at, (name, typed))| Program {
        pid: 100 + at as i32,
        start: 1,
        name: (*name).into(),
        typed: *typed,
        of_system: true,
        ..Program::default()
    });
    let mut asker = asker(Role::Program);
    asker.who.programs = programs.collect();
    if names.iter().any(|(_, typed)| *typed) {
        asker.by = By {
            name: "Terminal".into(),
            is_owner: true,
            ..By::default()
        };
    }
    asker
}

/// Somebody in this role, as the tests see them. It comes out of the same function as in the service.
pub fn asker(role: Role) -> Asker {
    let (part, typed_part) = match role {
        Role::Window => ("doma-keys", ""),
        Role::Desk => ("doma-keys-desk", ""),
        Role::Search => ("doma-search", ""),
        Role::Finder => ("doma-loose-keys", ""),
        Role::Link => (crate::link::PROGRAM, ""),
        Role::Typed => ("", "doma"),
        Role::Carrier | Role::Portal | Role::Lock | Role::GitHub | Role::Program => ("", ""),
    };
    let by = match role {
        Role::Program => ("Claude Code", "shop", "claude › bash"),
        Role::Typed | Role::GitHub => ("Terminal", "shop", "bash"),
        _ => ("", "", ""),
    };
    let who = Who {
        launch: Some(doma_guard::Launch::Outside),
        by: By {
            name: by.0.into(),
            place: by.1.into(),
            line: by.2.into(),
            is_owner: role == Role::Typed,
        },
        part: part.into(),
        from_session: !part.is_empty(),
        service: match role {
            Role::Carrier => "doma-profile-service".into(),
            _ => String::new(),
        },
        typed_part: typed_part.into(),
        ..Who::default()
    };
    Asker {
        role,
        ..Asker::of(who, None)
    }
}

impl World {
    fn knew(&mut self, name: &str) {
        let ids: Vec<Id> = self.items.iter().map(|item| item.id.clone()).collect();
        let known = ids.into_iter().map(|id| Hint {
            id: Some(id),
            about: About::KnownTo(name.into()),
        });
        self.hints.extend(known);
    }

    /// So that what happens in a picture happens on its day, and a one-time code is the same each time. The clock stands still there, and
    /// goes on by so little that two changes still have two times.
    fn now(&mut self) -> Timestamp {
        match &mut self.clock {
            Some(clock) => {
                *clock += Duration::from_millis(1);
                *clock
            }
            None => Timestamp::now(),
        }
    }

    fn item(&self, id: &Id) -> Result<&Item, Refusal> {
        let mut items = self.items.iter();
        items
            .find(|item| item.id == *id)
            .ok_or(Refusal::NoSuchEntry)
    }

    fn item_mut(&mut self, id: &Id) -> Result<&mut Item, Refusal> {
        let mut items = self.items.iter_mut();
        items
            .find(|item| item.id == *id)
            .ok_or(Refusal::NoSuchEntry)
    }

    /// With what 1Password has to do with it: every login of the made-up one is there, and that of the library in a shared vault.
    fn row(&self, item: &Item) -> Row {
        let mut row = item.row();
        let is_there = self.one_password.has_begun && row.deleted.is_none();
        if is_there && row.kind == Kind::Login {
            row.vault = "Personal".into();
            if row.title == "Library" {
                (row.vault, row.shared) = ("Family".into(), "Family".into());
            }
        }
        row
    }

    fn open(&self) -> Result<(), Refusal> {
        self.status.is_open().then_some(()).ok_or(Refusal::Locked)
    }

    /// Passwords of apps stay open while the screen is locked.
    fn is_open_for(&self, id: &Id) -> Result<(), Refusal> {
        match self.item(id)?.kind {
            Kind::App if self.status.apps_open => Ok(()),
            _ => self.open(),
        }
    }

    fn has_room(&self) -> Result<(), Refusal> {
        match self.disk_is_full {
            true => Err(Refusal::Other(
                "The disk is full, so nothing new can be saved.".into(),
            )),
            false => Ok(()),
        }
    }

    /// Something that the repository doesn't have.
    fn is_different(&mut self) {
        self.changed();
        feed(&mut self.feeds, &Event::Send);
    }

    fn changed(&mut self) {
        use crate::one_password::Standing;
        let status = Event::Status(self.status.clone());
        // The desk only hears when 1Password waits for the owner, and when that is over.
        let is_news = match self.status.one_password {
            Standing::WantsYou => !self.needs_you,
            Standing::Same | Standing::Off => self.needs_you,
            _ => false,
        };
        if is_news && self.status.is_open() {
            self.needs_you = !self.needs_you;
            if let Some(desk) = &self.desk {
                desk.send(status.clone());
            }
        }
        feed(&mut self.feeds, &status);
        feed(&mut self.feeds, &Event::Changed);
    }

    fn set_state(&mut self, state: State) {
        self.status.state = state;
        self.changed();
    }

    fn add(&mut self, entry: NewEntry) -> Id {
        self.last += 1;
        let id = format!("{:032x}", 0xadd_0000 + self.last);
        let item = Item::new(&id, entry, self.now(), "pc");
        let id = item.id.clone();
        self.items.push(item);
        self.is_different();
        id
    }

    fn from(&self, entry: &NewEntry) -> Option<Id> {
        let from = entry.plain(field::FROM);
        let same = |item: &&Item| {
            item.deleted.is_none() && item.kind == entry.kind && item.plain(field::FROM) == from
        };
        let same = self.items.iter().filter(|_| !from.is_empty()).find(same);
        same.map(|item| item.id.clone())
    }

    fn compare(&self, entry: &NewEntry) -> Compared {
        let id = self.from(entry);
        let item = id.as_ref().and_then(|id| self.item(id).ok());
        let mut compared = Compared::of(id.clone(), entry, |name| item?.get(name));
        compared.file_may_go = compared.is_same && self.status.files_may_go();
        compared
    }

    fn values(&mut self, id: &Id, fields: &[&str], by: &Asker) -> Result<Values, Refusal> {
        let used = Used {
            at: self.now(),
            by: by.by.words(),
        };
        let item = self.item(id)?;
        let title = item.plain(field::TITLE);
        let names = fields.iter().filter(|name| item.get(name).is_some());
        let revealed: Vec<String> = names.map(|name| format!("{title}: {name}")).collect();
        self.revealed.extend(revealed);
        let item = self.item_mut(id)?;
        item.used = Some(used);
        let value = |name: &&str| Some(((*name).to_owned(), item.get(name)?.clone()));
        let values = fields.iter().filter_map(value).collect();
        feed(&mut self.feeds, &Event::Changed);
        Ok(values)
    }
}

impl Core for Fake {
    fn status(&self) -> Status {
        self.world().status.clone()
    }

    fn wait_open(&self, apps: bool, _patience: Duration) -> bool {
        let status = self.status();
        status.is_open() || apps && status.apps_open
    }

    fn who(&self, process: Arc<OwnedFd>) -> Option<Asker> {
        let finds = self.world().finds.clone();
        if let Some(finds) = finds {
            return finds(process);
        }
        let somebody = self.world().somebody.clone();
        let somebody = somebody.unwrap_or_else(|| asker(Role::Program));
        Some(Asker {
            process: Some(process),
            ..somebody
        })
    }

    fn look(&self, by: &Asker) -> Option<String> {
        let looks = self.world().looks.clone();
        match looks {
            Some(looks) => looks(by),
            None => self.world().seen.clone(),
        }
    }

    fn rows(&self) -> Vec<Row> {
        let world = self.world();
        let is_open = world.status.is_open();
        let covered = |item: &Item| {
            let id = item.id.as_str();
            item.kind == Kind::SshKey || world.allowed.iter().any(|(_, what)| what.starts_with(id))
        };
        let items = world.items.iter().filter(|item| item.kind != Kind::App);
        items
            .filter(|item| is_open || covered(item))
            .map(|item| world.row(item))
            .collect()
    }

    fn apps(&self) -> Result<Vec<Details>, Refusal> {
        let world = self.world();
        if !world.status.apps_open {
            return Err(Refusal::Locked);
        }
        let apps = world.items.iter().filter(|item| item.kind == Kind::App);
        Ok(apps.map(Item::details).collect())
    }

    fn details(&self, id: &Id) -> Result<Details, Refusal> {
        let world = self.world();
        world.is_open_for(id)?;
        let item = world.item(id)?;
        Ok(Details {
            row: world.row(item),
            ..item.details()
        })
    }

    fn takes(&self, server: &str) -> Option<Id> {
        self.world().takes.get(server).cloned()
    }

    fn took(&self, server: &str, id: &Id) {
        self.world().takes.insert(server.into(), id.clone());
    }

    fn use_it(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        let row = self.world().item(id)?.row();
        let question = by.use_question(&row, what);
        let is_free = {
            let mut world = self.world();
            let free = by.is_free(what);
            free.filter(|free| free.once_for.is_none_or(|typed| world.spent.insert(typed)))
        };
        // One command of `gh` makes several requests.
        let run = crate::Run::of(by, what);
        let now = std::time::Instant::now();
        let is_covered = {
            let world = self.world();
            let allowed = (by.by.line.clone(), question.item.clone());
            let runs = run.is_some_and(|run| world.runs.covers(run, now));
            if world.open().is_err() && !(question.minutes > 0 && world.allowed.contains(&allowed))
            {
                return Err(Refusal::Locked);
            }
            runs
        };
        if let Some(free) = is_free {
            self.world()
                .log
                .push(what.line(Some(&row), &by.by, free.answer));
        } else if !is_covered {
            let answer = self.agrees(question, by)?;
            if let Some(run) = run {
                self.world().runs.did(run, Some(answer), now);
            }
        }
        self.world().values(id, fields, by)
    }

    fn use_apps(&self, by: &Asker, ids: &[Id], what: &Use) -> Result<Vec<(Id, Secret)>, Refusal> {
        let first = ids.first().ok_or(Refusal::NoSuchEntry)?;
        self.world().is_open_for(first)?;
        let row = self.world().item(first)?.row();
        self.agrees(what.question(Some(&row), &by.program), by)?;
        let mut found = Vec::new();
        for id in ids {
            let values = self.world().values(id, &[field::SAVED], by)?;
            found.extend(values.into_iter().map(|(_, value)| (id.clone(), value)));
        }
        Ok(found)
    }

    fn click(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        let mut world = self.world();
        world.is_open_for(id)?;
        match &mut world.gives {
            Some(0) => return Err(Refusal::TooOften),
            Some(left) => *left -= 1,
            None => {}
        }
        let row = world.item(id)?.row();
        world.log.push(what.line(Some(&row), &by.by, Answer::Click));
        world.values(id, fields, by)
    }

    fn own_app(&self, by: &Asker, id: &Id) -> Result<Secret, Refusal> {
        let mut world = self.world();
        world.is_open_for(id)?;
        let mut values = world.values(id, &[field::SAVED], by)?;
        let (_, value) = values.pop().ok_or(Refusal::NoSuchEntry)?;
        Ok(value)
    }

    fn give_to_app(&self, id: &Id, app: &str) -> Result<(), Refusal> {
        let mut world = self.world();
        world.is_open_for(id)?;
        world.has_room()?;
        let app = Some(Secret::new(app));
        let item = world.item_mut(id)?;
        item.set(field::APP, app, Timestamp::now(), "pc");
        Ok(())
    }

    fn refuse(&self, by: &Asker, id: &Id, what: &Use) {
        let mut world = self.world();
        if let Ok(row) = world.item(id).map(Item::row) {
            let line = what.line(Some(&row), &by.by, Answer::NotAllowed);
            world.log.push(line);
        }
    }

    fn consent(&self, by: &Asker, what: &Use) -> Result<(), Refusal> {
        self.agrees(what.question(None, ""), by).map(drop)
    }

    fn keep(
        &self,
        by: &Asker,
        entry: NewEntry,
        replaces: bool,
        what: &Use,
        asks: Option<&Row>,
    ) -> Result<Kept, Refusal> {
        match entry.kind {
            Kind::App if self.status().apps_open => {}
            _ => self.world().open()?,
        }
        if asks.is_some() {
            self.agrees(what.question(asks, ""), by)?;
        }
        let mut world = self.world();
        world.has_room()?;
        let compared = world.compare(&entry);
        if !compared.other.is_empty() && !replaces {
            return Err(Refusal::OtherValue(compared.other));
        }
        let id = match &compared.id {
            None => world.add(entry),
            Some(id) => {
                let now = world.now();
                let item = world.item_mut(id)?;
                for file in entry.was_in() {
                    item.left.remove(file);
                }
                for (name, value) in entry.fields {
                    // Its name and note may have changed here.
                    if is_secret(&entry.kind, &name) || item.get(&name).is_none() {
                        item.set(&name, Some(value), now, "pc");
                    }
                }
                world.is_different();
                id.clone()
            }
        };
        let item = world.item(&id)?;
        let public = Some(item.plain(field::PUBLIC_KEY)).filter(|key| !key.is_empty());
        let row = item.row();
        if asks.is_none() && !by.role.is_own_app(&row) {
            world.log.push(what.line(Some(&row), &by.by, Answer::Click));
        }
        Ok(Kept {
            id,
            is_new: compared.id.is_none(),
            public,
        })
    }

    fn compare(&self, entry: &NewEntry) -> Result<Compared, Refusal> {
        Ok(self.world().compare(entry))
    }

    fn change(
        &self,
        by: &Asker,
        id: &Id,
        fields: Vec<(String, Option<Secret>)>,
        what: &Use,
    ) -> Result<(), Refusal> {
        let mut world = self.world();
        world.is_open_for(id)?;
        world.has_room()?;
        let now = world.now();
        let item = world.item_mut(id)?;
        for (name, value) in fields {
            item.set(&name, value, now, "pc");
        }
        let row = item.row();
        if row.asks_always {
            // Whatever runs for it ends.
            world
                .allowed
                .retain(|(_, item)| !item.starts_with(id.as_str()));
        }
        if !by.role.is_own_app(&row) {
            world.log.push(what.line(Some(&row), &by.by, Answer::Click));
        }
        world.is_different();
        Ok(())
    }

    fn delete(&self, by: &Asker, ids: &[Id]) -> Result<(), Refusal> {
        let mut world = self.world();
        for id in ids {
            world.is_open_for(id)?;
        }
        let now = world.now();
        for id in ids {
            let item = world.item_mut(id)?;
            item.deleted = Some(now);
            let row = item.row();
            if !by.role.is_own_app(&row) {
                let line = Use::Delete.line(Some(&row), &by.by, Answer::Click);
                world.log.push(line);
            }
        }
        world.is_different();
        Ok(())
    }

    fn offer(&self, offer: Offer) -> Option<usize> {
        let chosen = {
            let mut world = self.world();
            if world.closed.contains(&offer.number) {
                return None;
            }
            world.offered.push(offer.clone());
            if let Some(click) = world.clicks.pop_front() {
                return click.filter(|row| *row < offer.choices.len());
            }
            let desk = world.desk.clone()?;
            // One of the same sort goes, and whoever waits for it hears that at once.
            let is_balloon = offer.place.is_balloon();
            world.open.retain(|_, (balloon, _)| *balloon != is_balloon);
            let (send, chosen) = channel();
            world.open.insert(offer.number, (is_balloon, send));
            desk.send(Event::Offer(offer.clone()));
            chosen
        };
        let chosen = chosen.recv_timeout(offer.place.patience()).ok().flatten();
        self.close(offer.number);
        let more = self.world().rows.remove(&offer.number).unwrap_or_default();
        chosen.filter(|row| *row < offer.choices.len() + more)
    }

    fn add_rows(&self, offer: u64, more: Vec<crate::firefox::Choice>) {
        let mut world = self.world();
        if world.open.contains_key(&offer) {
            *world.rows.entry(offer).or_default() += more.len();
            if let Some(desk) = &world.desk {
                desk.send(Event::Rows { offer, more });
            }
        }
    }

    /// It looks until somebody wishes for something else, such as `1password same`.
    fn looks_elsewhere(&self, _: &str) -> bool {
        use crate::one_password::{Now, Standing};
        let mut world = self.world();
        if world.status.one_password == Standing::Same {
            world.one_password.now = Now::Looks;
            world.status.one_password = Standing::Looks;
            world.changed();
        }
        world.status.one_password == Standing::Looks
    }

    fn has(&self, id: &Id, field: &str, value: &Secret) -> bool {
        let world = self.world();
        let found = world.item(id).ok().and_then(|item| item.get(field));
        world.open().is_ok() && found == Some(value)
    }

    fn close(&self, offer: u64) {
        let mut world = self.world();
        world.open.remove(&offer);
        world.closed.insert(offer);
        if let Some(desk) = &world.desk {
            desk.send(Event::Gone { offer });
        }
    }

    fn open(&self, id: Option<Id>) {
        if let Some(desk) = &self.world().desk {
            desk.send(Event::Open { id, unlocks: false });
        }
    }

    fn open_to_unlock(&self) {
        if let Some(desk) = &self.world().desk {
            let event = Event::Open {
                id: None,
                unlocks: true,
            };
            desk.send(event);
        }
    }

    fn has_add_on(&self) {
        self.world().status.add_on = AddOn::There;
    }

    fn never_saves(&self, site: &str) -> bool {
        self.world().never.contains(site)
    }

    fn never_save(&self, site: &str) {
        self.world().never.insert(site.into());
    }

    fn save_again(&self, site: &str) {
        self.world().never.remove(site);
    }

    fn not_saved(&self, said: &str) {
        let mut world = self.world();
        world.not_saved.push(said.into());
        if let Some(desk) = &world.desk {
            desk.send(Event::NotSaved { said: said.into() });
        }
    }

    fn watch(&self) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        self.world().feeds.push(feed.clone());
        feed
    }

    /// It comes at once, because no test waits for a real session.
    fn next_bus(&self) -> Option<Vec<OwnedFd>> {
        self.world().buses.pop_front()
    }

    fn take_old(&self, files: Vec<OldFile>) {
        self.world().old = files;
    }

    fn old_waits(&self) -> bool {
        self.world().old_waits
    }

    fn link(&self, link: crate::link::Link) {
        self.world().link = Some(link);
    }

    fn desk(&self, files: Vec<OwnedFd>) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        let mut world = self.world();
        // Lists of the one before wait for nobody.
        world.open.clear();
        world.buses.push_back(files);
        world.desk = Some(feed.clone());
        if world.needs_you {
            feed.send(Event::Status(world.status.clone()));
        }
        feed
    }

    fn more(&self, by: &Asker, request: Request) -> Result<Reply, Refusal> {
        let mut world = self.world();
        match request {
            Request::Unlock { password } => {
                if password.reveal() == PASSWORD {
                    world.set_state(State::Open);
                }
                return Ok(Reply::Status(world.status.clone()));
            }
            Request::Lock => {
                drop(world);
                self.lock();
                return Ok(Reply::Done);
            }
            Request::Look => {
                feed(&mut world.feeds, &Event::Look);
                return Ok(Reply::Done);
            }
            Request::StartAnew => {
                world.items.clear();
                world.status.travel = Travel::NoWords;
                world.set_state(State::Open);
                return Ok(Reply::Done);
            }
            Request::Words { ref words } if world.status.is_stuck() => {
                if words.reveal().split_whitespace().count() != 24 {
                    return Err(Refusal::WrongWords);
                }
                world.set_state(State::Open);
                return Ok(Reply::Done);
            }
            Request::Chosen { offer, row } => {
                if let Some((_, waits)) = world.open.remove(&offer) {
                    let _ = waits.send(row);
                }
                return Ok(Reply::Done);
            }
            _ => world.open()?,
        }
        match request {
            Request::Show {
                id,
                field,
                since,
                why,
            } => {
                let item = world.item(&id)?;
                let value = item
                    .fields
                    .get(&field)
                    .and_then(|values| values.iter().find(|(at, ..)| Some(*at) == since));
                let value = value.and_then(|(_, _, value)| value.clone());
                let value = value.ok_or(Refusal::NoSuchEntry)?;
                let row = item.row();
                let line = door::shown(why, &field).line(Some(&row), &by.by, Answer::Click);
                world.log.push(line);
                return Ok(Reply::Secret(value));
            }
            Request::Digits { id, .. } => {
                let code = world.item(&id)?.get(field::CODE).cloned();
                let code = Code::parse(code.ok_or(Refusal::NoSuchEntry)?.reveal());
                let code = code.map_err(|why| Refusal::Other(why.into()))?;
                let now = world.now().as_second().unsigned_abs();
                return Ok(Reply::Digits(code.at(now)));
            }
            Request::MakeSshKey { title } => {
                let line = "ssh-ed25519 AAAAmadeup";
                let new = NewEntry::ssh_key(&title, Secret::new("made-up"));
                let id = world.add(new.with(field::PUBLIC_KEY, line));
                return Ok(Reply::Kept(Kept {
                    id,
                    is_new: true,
                    public: Some(line.into()),
                }));
            }
            Request::BringBack { ids } => {
                for id in &ids {
                    world.item_mut(id)?.deleted = None;
                }
            }
            Request::Erase { ids } => {
                let goes = |item: &Item| item.deleted.is_some() && ids.contains(&item.id);
                world.items.retain(|item| !goes(item));
            }
            Request::ForgetEarlier { id } => {
                let item = world.item_mut(&id)?;
                item.fields
                    .values_mut()
                    .for_each(|values| values.truncate(1));
            }
            Request::OldFiles => {
                let files = world.old.iter().cloned();
                let files = files.map(|file| (file.name, Bytes(file.bytes)));
                return Ok(Reply::Files(Files(files.collect())));
            }
            Request::ToLookAt => {
                if let Some(why) = world.no_hints.clone() {
                    return Err(why);
                }
                let now = world.now();
                let there = crate::one_password::hints(&world.one_password, now);
                let there = there
                    .into_iter()
                    .filter(|hint| !world.ignored.contains(hint));
                return Ok(Reply::Hints(there.chain(world.hints.clone()).collect()));
            }
            Request::FoundLeaks => return Ok(Reply::Hints(world.leaks.clone())),
            Request::LeftFile { id, file } => {
                let now = world.now();
                let rows: Vec<Row> = world.items.iter().map(Item::row).collect();
                for row in rows {
                    let is_meant = id.as_ref().is_none_or(|id| *id == row.id);
                    let is_in = row.was_in.iter().any(|was| was.file == file && was.still);
                    if is_meant && is_in {
                        world.item_mut(&row.id)?.left.insert(file.clone(), now);
                    }
                }
            }
            Request::Ignore { hints } => {
                world.hints.retain(|other| !hints.contains(other));
                world.ignored.extend(hints);
            }
            Request::KeepDraft { draft } => {
                if draft.is_some() {
                    world.has_room()?;
                }
                world.draft = draft;
                world.drafts += 1;
            }
            Request::Draft => return Ok(Reply::Secret(world.draft.clone().unwrap_or_default())),
            Request::LeakQuestions => return Ok(Reply::Leaks(vec!["0A1B2".into()])),
            Request::Leaked { answer, .. } => {
                // The password of the library, in the made-up answer.
                let library = world
                    .items
                    .iter()
                    .find(|item| item.plain(field::TITLE) == "Library");
                let id = library.map(|item| item.id.clone());
                if id.is_some() && !answer.is_empty() {
                    let leak = Hint {
                        id,
                        about: About::Leaked(3),
                    };
                    // As the service does it: a new look doesn't show again what the owner has ignored.
                    if !world.ignored.contains(&leak) {
                        world.hints.push(leak.clone());
                    }
                    world.leaks = vec![leak];
                }
            }
            Request::Import { entries } => {
                let (mut new, mut changed, mut same, mut deleted) = (0, 0, 0, 0);
                let now = world.now();
                for entry in entries {
                    let from = entry.plain(field::FROM).to_owned();
                    let was_deleted =
                        |item: &Item| item.deleted.is_some() && item.plain(field::FROM) == from;
                    if !from.is_empty() && world.items.iter().any(was_deleted) {
                        deleted += 1;
                        continue;
                    }
                    let Some(id) = world.from(&entry) else {
                        world.add(entry);
                        new += 1;
                        continue;
                    };
                    let item = world.item_mut(&id)?;
                    // What was changed here in the meantime is newer than the file.
                    let knows = |item: &Item, name: &str, value: &Secret| {
                        let values = item.fields.get(name).into_iter().flatten();
                        values
                            .into_iter()
                            .any(|(_, _, own)| own.as_ref() == Some(value))
                    };
                    let fields = entry.fields.into_iter();
                    let fields: Vec<_> = fields
                        .filter(|(name, value)| !knows(item, name, value))
                        .collect();
                    match fields.is_empty() {
                        true => same += 1,
                        false => changed += 1,
                    }
                    for (name, value) in fields {
                        item.set(&name, Some(value), now, "import");
                    }
                }
                world.is_different();
                return Ok(Reply::Imported {
                    new,
                    changed,
                    same,
                    deleted,
                    unread: 0,
                });
            }
            Request::BringCopy { file, words } => {
                if words.reveal().split_whitespace().count() != 24 {
                    return Err(Refusal::WrongWords);
                }
                let Some(damage) = file.0.strip_prefix(SEALED_COPY) else {
                    let why = "This isn't an encrypted copy of Doma Keys.";
                    return Err(Refusal::Other(why.into()));
                };
                let same = world.items.len();
                return Ok(Reply::Imported {
                    new: 0,
                    changed: 0,
                    same,
                    deleted: 0,
                    unread: damage.len(),
                });
            }
            Request::Export { how } => {
                let has = |item: &&Item| item.get(field::PASSWORD).is_none();
                let left_out = world.items.iter().filter(has).count();
                let file = match how {
                    How::Sealed => Exported::Sealed(Bytes(SEALED_COPY.to_vec())),
                    How::Table => Exported::Table(Secret::new("title,url,username,password\r\n")),
                };
                return Ok(Reply::Exported { file, left_out });
            }
            Request::Computers => {
                return Ok(Reply::Computers {
                    list: world.computers.clone(),
                    asking: world.asking.clone(),
                });
            }
            Request::Words { words } => {
                if words.reveal().split_whitespace().count() != 24 {
                    return Err(Refusal::WrongWords);
                }
                if let Some(inside) = world.inside.take() {
                    if inside.takes_a_place {
                        let about = About::TookAPlace(world.status.computer.clone());
                        world.hints.push(Hint { id: None, about });
                    }
                    let others = inside.computers.into_iter().map(|name| Computer {
                        name,
                        is_this: false,
                        last: inside.at,
                    });
                    world.computers.extend(others);
                }
                world.asking.clear();
                world.at_host.paper = Some(Paper {
                    by: "pc".into(),
                    mark: "7C429B16D830".into(),
                    line: "ssh-ed25519 AAAAmadeup doma-recovery".into(),
                    is_at_host: None,
                });
                world.status.travel = Travel::Together {
                    last: None,
                    waits: true,
                };
                feed(&mut world.feeds, &Event::Look);
            }
            Request::AskToEnter => {
                let code = "4821 0937 5512";
                let name = world.status.computer.clone();
                // Its own question among those that wait, so that the window can show the code again.
                if world.asking.iter().all(|asking| asking.name != name) {
                    let code = code.into();
                    world.asking.push(Asking { name, code });
                }
                feed(&mut world.feeds, &Event::Look);
                world.changed();
                return Ok(Reply::Text(code.into()));
            }
            Request::LetIn { name, code } | Request::SendAway { name, code } => {
                world
                    .asking
                    .retain(|one| (&one.name, &one.code) != (&name, &code));
            }
            Request::RemoveComputer { name, .. } => {
                world
                    .computers
                    .retain(|one| one.name != name || one.is_this);
                world.knew(&name);
                let now = world.now();
                world.at_host.removed.push(GoneComputer {
                    name: name.clone(),
                    at: Some(now),
                    line: Some(format!("ssh-ed25519 AAAA{name}")),
                });
                world.hints.push(Hint {
                    id: None,
                    about: About::StillAtHost(name),
                });
            }
            Request::GitKey => {
                return Ok(Reply::Text("ssh-ed25519 AAAAmadeup doma-recovery".into()));
            }
            // The set of this one is one file. Whoever brings it back shows that it has arrived.
            Request::Exchange { there } => {
                let own = Files(BTreeMap::from([(
                    "mark".to_owned(),
                    Bytes(b"made-up".to_vec()),
                )]));
                let is_there = there == own;
                if is_there {
                    let last = Some(world.now());
                    world.status.travel = Travel::Together { last, waits: false };
                    world.changed();
                }
                return Ok(Reply::Exchange {
                    files: (!is_there).then_some(own),
                    only_i_read_it: world.only_i_read_it,
                });
            }
            Request::Sent { .. } => {
                let last = match world.status.travel {
                    Travel::Together { last, .. } => last,
                    _ => None,
                };
                world.status.travel = Travel::Together { last, waits: true };
            }
            Request::Stays { why } => world.status.travel = Travel::OnlyHere { why },
            Request::OnlyIReadIt { yes } => {
                world.only_i_read_it = yes;
                feed(&mut world.feeds, &Event::Look);
            }
            Request::LookInside { words } => {
                let count = words.reveal().split_whitespace().count();
                if count != 24 {
                    let why = format!("A recovery key has 24 words. These are {count}.");
                    return Err(Refusal::Other(why));
                }
                return match &world.inside {
                    // `amber`, 24 times, are the words of the made-up one.
                    Some(_) if words.reveal() != content::words() => Err(Refusal::WrongWords),
                    inside => Ok(Reply::Inside(inside.clone())),
                };
            }
            Request::NewWords { words } => {
                if words.reveal().split_whitespace().count() != 24 {
                    return Err(Refusal::WrongWords);
                }
                let paper = Paper {
                    by: "pc".into(),
                    mark: "9A7427119813".into(),
                    line: "ssh-ed25519 AAAAnewer doma-recovery".into(),
                    is_at_host: None,
                };
                world.at_host.paper = Some(paper);
            }
            Request::AtHost => return Ok(Reply::AtHost(world.at_host.clone())),
            Request::IsAtHost { key, yes } => match key {
                HostKey::Paper => {
                    if let Some(paper) = &mut world.at_host.paper {
                        paper.is_at_host = Some(yes);
                    }
                }
                HostKey::Computer(name) if !yes => {
                    world.at_host.removed.retain(|gone| gone.name != name);
                    let about = About::StillAtHost(name);
                    world.hints.retain(|hint| hint.about != about);
                }
                HostKey::Computer(_) => {}
            },
            Request::WasLost { name } => {
                world.knew(&name);
                world
                    .hints
                    .retain(|hint| hint.about != About::TookAPlace(name.clone()));
            }
            Request::OwnKey { line } => world.own_key = Some(line),
            Request::OldPassword { .. } => {}
            Request::OnePassword(wish) => {
                let now = world.now();
                let only_looks = wish == crate::one_password::Wish::State;
                one_password::answer(&mut world.one_password, wish, now)?;
                world.status.one_password = world.one_password.now.standing();
                let state = world.one_password.clone();
                if !only_looks {
                    world.changed();
                }
                return Ok(Reply::OnePassword(Box::new(state)));
            }
            Request::SameCode { code } => {
                let name = world.status.computer.clone();
                if !world.asking.contains(&Asking { name, code }) {
                    let why = "This computer doesn't ask any more, or its code is another one now.";
                    return Err(Refusal::Other(why.into()));
                }
                feed(&mut world.feeds, &Event::Look);
            }
            // Everything else has a method of its own.
            _ => return Err(Refusal::NotForYou),
        }
        world.changed();
        Ok(Reply::Done)
    }
}

/// Who a process is by the name of its program, where no guard says it.
pub fn role_of(process: i32) -> Role {
    let program = std::fs::read_link(format!("/proc/{process}/exe"));
    // Some don't let others look into them. The guard can, because it is root.
    let program = program.or_else(|_| {
        let name = std::fs::read_to_string(format!("/proc/{process}/comm"))?;
        std::io::Result::Ok(name.trim().into())
    });
    let program = program.unwrap_or_default();
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    // The window and the desk let nobody but root look into them. Their short name still says something, which is enough here.
    let short = std::fs::read_to_string(format!("/proc/{process}/comm"));
    let name = match name.is_empty() {
        true => short.unwrap_or_default().trim_end().to_owned(),
        false => name.into_owned(),
    };
    match name.trim_start_matches('.').trim_end_matches("-wrapped") {
        "doma-keys" => Role::Window,
        "doma-keys-desk" => Role::Desk,
        "doma-search" => Role::Search,
        "doma-loose-keys" => Role::Finder,
        crate::link::PROGRAM => Role::Link,
        "doma-profile-service" => Role::Carrier,
        _ => Role::Program,
    }
}
