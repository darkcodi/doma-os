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

use crate::core::{Core, Feed, Values};
use crate::entry::{Details, Earlier, Field, NewEntry, Row, Used, field, is_secret};
use crate::firefox::{Move, Offer};
use crate::request::*;
use crate::status::*;
use crate::{Asker, Code, Id, Kind, Role, Secret, Use, door};
use doma_guard::{Answer, By, Entry as Line, Question, Verdict};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What opens it.
pub const PASSWORD: &str = "amber";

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

    fn names(&self) -> impl Iterator<Item = &String> {
        let there = |(_, values): &(&String, &Vec<Value>)| values[0].2.is_some();
        self.fields.iter().filter(there).map(|(name, _)| name)
    }

    fn all_of(&self, start: &str) -> Vec<String> {
        let fits = |name: &&String| **name == start || name.starts_with(&format!("{start} "));
        self.names()
            .filter(fits)
            .map(|name| self.plain(name))
            .collect()
    }

    pub(crate) fn row(&self) -> Row {
        let values: Vec<String> = self
            .names()
            .filter_map(|name| Some(name.strip_prefix(field::VALUE)?.to_owned()))
            .collect();
        let websites = self.all_of(field::WEBSITE);
        let user = self.plain(field::USER);
        let server = websites.first().cloned().unwrap_or_default();
        let passkeys = self.names().filter(|name| name.starts_with(field::PASSKEY));
        let passkeys = passkeys.filter_map(|name| {
            let passkey: crate::Passkey = serde_json::from_str(self.get(name)?.reveal()).ok()?;
            Some(passkey.site)
        });
        let changed = self.fields.values().flatten().map(|(at, ..)| *at).max();
        Row {
            id: self.id.clone(),
            kind: self.kind.clone(),
            title: self.plain(field::TITLE),
            about: match (&self.kind, user.is_empty()) {
                (Kind::Project, _) => format!("{} values", values.len()),
                (Kind::SshKey, false) => format!("{user}@{server}"),
                (Kind::Login, false) => user.clone(),
                _ => server,
            },
            user,
            from: self.plain(field::FROM),
            websites,
            tags: self.all_of(field::TAG),
            folder: self.plain(field::FOLDER),
            has_code: self.get(field::CODE).is_some(),
            passkeys: passkeys.collect(),
            values,
            made: self.made,
            changed: changed.unwrap_or(self.made),
            ends: self.plain(field::ENDS).parse().ok(),
            used: self.used.clone(),
            deleted: self.deleted,
            asks_always: self.plain(field::ASKS) == "always",
        }
    }

    fn details(&self) -> Details {
        let fields = self
            .fields
            .iter()
            .filter(|(_, values)| values[0].2.is_some());
        let field = |(name, values): (&String, &Vec<Value>)| Field {
            name: name.clone(),
            value: (!is_secret(&self.kind, name)).then(|| self.plain(name)),
            since: values[0].0,
            on: values[0].1.clone(),
            earlier: values[1..]
                .iter()
                .map(|(since, on, _)| Earlier {
                    since: *since,
                    on: on.clone(),
                })
                .collect(),
        };
        Details {
            row: self.row(),
            fields: fields.map(field).collect(),
        }
    }
}

#[derive(Default)]
struct World {
    items: Vec<Item>,
    status: Status,
    hints: Vec<Hint>,
    computers: Vec<Computer>,
    asking: Vec<Asking>,
    never: BTreeSet<String>,
    /// What the pretended guard says, and what it was asked.
    answers: VecDeque<Answer>,
    asked: Vec<Question>,
    log: Vec<Line>,
    /// Who may do what for a while.
    allowed: BTreeSet<(String, String)>,
    /// What the owner clicks in the next lists.
    clicks: VecDeque<Option<usize>>,
    offered: Vec<Offer>,
    open: BTreeMap<u64, Sender<Option<usize>>>,
    feeds: Vec<Arc<Feed>>,
    desk: Option<Arc<Feed>>,
    /// Which values somebody has got: `shop: env/DATABASE_URL`.
    revealed: Vec<String>,
    last: u128,
}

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
        };
        fake
    }

    /// The entries, hints and computers of the approved pictures.
    pub fn with_content() -> Fake {
        let fake = Fake::new();
        let mut world = fake.world();
        world.items = content::items();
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
        let last = Some(content::now());
        world.status.travel = Travel::Together { last, waits: false };
        let computer = |name: &str, is_this| Computer {
            name: name.into(),
            is_this,
            last,
        };
        world.computers = vec![computer("pc", true), computer("laptop", false)];
        drop(world);
        fake
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers on this socket until the program ends, and takes everybody there for this role.
    pub fn serve(&self, socket: &Path, role: Role) -> std::io::Result<()> {
        self.serve_to(socket, move |_| role)
    }

    /// For a virtual screen: it goes by the name of the program. **The real one doesn't believe a name.**
    pub fn serve_by_name(&self, socket: &Path) -> std::io::Result<()> {
        self.serve_to(socket, |process| {
            let program = std::fs::read_link(format!("/proc/{process}/exe")).unwrap_or_default();
            let name = program.file_name().unwrap_or_default().to_string_lossy();
            match name.trim_start_matches('.').trim_end_matches("-wrapped") {
                "doma-keys" => Role::Window,
                "doma-keys-desk" => Role::Desk,
                "doma-search" => Role::Search,
                "doma-loose-keys" => Role::Finder,
                "doma-profile-service" => Role::Carrier,
                _ => Role::Program,
            }
        })
    }

    fn serve_to(
        &self,
        socket: &Path,
        role: impl Fn(i32) -> Role + Send + Sync + 'static,
    ) -> std::io::Result<()> {
        let listener = UnixListener::bind(socket)?;
        let core = Arc::new(self.clone());
        let who = move |stream: &UnixStream| {
            let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
            Some(asker(role(peer.pid.as_raw_nonzero().get())))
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

    pub fn asked(&self) -> Vec<Question> {
        self.world().asked.clone()
    }

    pub fn offered(&self) -> Vec<Offer> {
        self.world().offered.clone()
    }

    pub fn logged(&self) -> Vec<Line> {
        self.world().log.clone()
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

    pub fn set_state(&self, state: State) {
        self.world().set_state(state);
    }

    pub fn set_travel(&self, travel: Travel) {
        let mut world = self.world();
        world.status.travel = travel;
        world.changed();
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

    /// Asks as the guard does, but nobody sees a window.
    fn ask(&self, question: Question, by: &Asker) -> Verdict {
        let mut world = self.world();
        let allowed = (by.by.line.clone(), question.item.clone());
        let answer = match world.allowed.contains(&allowed) {
            true => Answer::Until,
            false => {
                world.asked.push(question.clone());
                world.answers.pop_front().unwrap_or(Answer::Once)
            }
        };
        if answer == Answer::Until && question.minutes > 0 {
            world.allowed.insert(allowed);
        }
        world.log.push(Line {
            at: Timestamp::now(),
            kind: question.kind,
            program: question.program,
            what: question.what,
            by: by.by.clone(),
            answer,
            item: question.item,
            used: question.used,
            seen: question.seen && answer.is_yes(),
            ..Line::default()
        });
        Verdict {
            answer,
            until: None,
        }
    }

    fn consent(&self, question: Question, by: &Asker) -> Result<(), Refusal> {
        match self.ask(question, by).answer {
            answer if answer.is_yes() => Ok(()),
            Answer::Nobody => Err(Refusal::Nobody),
            _ => Err(Refusal::No),
        }
    }
}

/// Somebody in this role, as the tests see them.
pub fn asker(role: Role) -> Asker {
    let by = match role {
        Role::Program => ("Claude Code", "shop", "claude › bash"),
        Role::Typed | Role::GitHub => ("Terminal", "shop", "bash"),
        _ => ("", "", ""),
    };
    Asker {
        role,
        by: By {
            name: by.0.into(),
            place: by.1.into(),
            line: by.2.into(),
            is_owner: !matches!(role, Role::Program | Role::GitHub),
        },
        is_typed: role == Role::Typed,
        program: String::new(),
        process: None,
    }
}

impl World {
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

    fn open(&self) -> Result<(), Refusal> {
        self.status.is_open().then_some(()).ok_or(Refusal::Locked)
    }

    fn changed(&mut self) {
        let status = Event::Status(self.status.clone());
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
        let item = Item::new(&id, entry, Timestamp::now(), "pc");
        let id = item.id.clone();
        self.items.push(item);
        self.changed();
        id
    }

    fn from(&self, entry: &NewEntry) -> Option<Id> {
        let from = entry.plain(field::FROM);
        let same = |item: &&Item| item.deleted.is_none() && item.plain(field::FROM) == from;
        let same = self.items.iter().filter(|_| !from.is_empty()).find(same);
        same.map(|item| item.id.clone())
    }

    fn compare(&self, entry: &NewEntry) -> Compared {
        let id = self.from(entry);
        let item = id.as_ref().and_then(|id| self.item(id).ok());
        Compared::of(id.clone(), entry, |name| item?.get(name))
    }

    fn values(&mut self, id: &Id, fields: &[&str], by: &Asker) -> Result<Values, Refusal> {
        let used = Used {
            at: Timestamp::now(),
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

    fn rows(&self) -> Vec<Row> {
        let world = self.world();
        let is_open = world.status.is_open();
        let covered = |item: &Item| {
            let id = item.id.as_str();
            world.allowed.iter().any(|(_, what)| what.starts_with(id))
        };
        let items = world.items.iter().filter(|item| item.kind != Kind::App);
        items
            .filter(|item| is_open || covered(item))
            .map(Item::row)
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
        self.world().item(id).map(Item::details)
    }

    fn use_it(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        let row = self.world().item(id)?.row();
        if let Some(answer) = by.is_free(what) {
            self.world().open()?;
            self.world().log.push(what.line(Some(&row), &by.by, answer));
        } else {
            self.consent(what.question(&row, &by.program), by)?;
        }
        self.world().values(id, fields, by)
    }

    fn click(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        let mut world = self.world();
        let row = world.item(id)?.row();
        world.log.push(what.line(Some(&row), &by.by, Answer::Click));
        world.values(id, fields, by)
    }

    fn keep(
        &self,
        by: &Asker,
        entry: NewEntry,
        replaces: bool,
        what: &Use,
        asks: bool,
    ) -> Result<Kept, Refusal> {
        let compared = self.world().compare(&entry);
        if !compared.other.is_empty() && !replaces {
            return Err(Refusal::OtherValue(compared.other));
        }
        let preview = Item::new(&"0".repeat(32), entry.clone(), Timestamp::now(), "pc");
        if asks {
            self.consent(what.question(&preview.row(), ""), by)?;
        }
        let mut world = self.world();
        let id = match &compared.id {
            None => world.add(entry),
            Some(id) => {
                let item = world.item_mut(id)?;
                for (name, value) in entry.fields {
                    // Its name and note may have changed here.
                    if is_secret(&entry.kind, &name) || item.get(&name).is_none() {
                        item.set(&name, Some(value), Timestamp::now(), "pc");
                    }
                }
                world.changed();
                id.clone()
            }
        };
        let item = world.item(&id)?;
        let public = Some(item.plain(field::PUBLIC_KEY)).filter(|key| !key.is_empty());
        let row = item.row();
        if !asks {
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

    fn change(&self, id: &Id, fields: Vec<(String, Option<Secret>)>) -> Result<(), Refusal> {
        let mut world = self.world();
        world.open()?;
        let item = world.item_mut(id)?;
        for (name, value) in fields {
            item.set(&name, value, Timestamp::now(), "pc");
        }
        world.changed();
        Ok(())
    }

    fn delete(&self, ids: &[Id]) -> Result<(), Refusal> {
        let mut world = self.world();
        for id in ids {
            world.item_mut(id)?.deleted = Some(Timestamp::now());
        }
        world.changed();
        Ok(())
    }

    fn offer(&self, offer: Offer) -> Option<usize> {
        let chosen = {
            let mut world = self.world();
            world.offered.push(offer.clone());
            if let Some(click) = world.clicks.pop_front() {
                return click.filter(|row| *row < offer.choices.len());
            }
            let desk = world.desk.clone()?;
            let (send, chosen) = channel();
            world.open.insert(offer.number, send);
            desk.send(Event::Offer(offer));
            chosen
        };
        chosen.recv().ok()?
    }

    fn press(&self, offer: u64, key: Move) {
        if let Some(desk) = &self.world().desk {
            desk.send(Event::Key { offer, key });
        }
    }

    fn close(&self, offer: u64) {
        let mut world = self.world();
        world.open.remove(&offer);
        if let Some(desk) = &world.desk {
            desk.send(Event::Gone { offer });
        }
    }

    fn never_saves(&self, site: &str) -> bool {
        self.world().never.contains(site)
    }

    fn never_save(&self, site: &str) {
        self.world().never.insert(site.into());
    }

    fn watch(&self) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        self.world().feeds.push(feed.clone());
        feed
    }

    fn desk(&self, _files: Vec<OwnedFd>) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        let mut world = self.world();
        // Lists of the one before wait for nobody.
        world.open.clear();
        world.desk = Some(feed.clone());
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
                world.set_state(State::Locked);
                return Ok(Reply::Done);
            }
            Request::Chosen { offer, row } => {
                if let Some(waits) = world.open.remove(&offer) {
                    let _ = waits.send(row);
                }
                return Ok(Reply::Done);
            }
            _ => world.open()?,
        }
        match request {
            Request::Show {
                id, field, earlier, ..
            } => {
                let item = world.item(&id)?;
                let value = item
                    .fields
                    .get(&field)
                    .and_then(|values| values.get(earlier));
                let value = value.and_then(|(_, _, value)| value.clone());
                let value = value.ok_or(Refusal::NoSuchEntry)?;
                let row = item.row();
                let line = Use::Show { field }.line(Some(&row), &by.by, Answer::Click);
                world.log.push(line);
                return Ok(Reply::Secret(value));
            }
            Request::Digits { id, .. } => {
                let code = world.item(&id)?.get(field::CODE).cloned();
                let code = Code::parse(code.ok_or(Refusal::NoSuchEntry)?.reveal());
                let code = code.map_err(|why| Refusal::Other(why.into()))?;
                let now = Timestamp::now().as_second().unsigned_abs();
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
            Request::ToLookAt => return Ok(Reply::Hints(world.hints.clone())),
            Request::Ignore { hint } => world.hints.retain(|other| *other != hint),
            Request::Import { entries } => {
                let (mut new, mut changed, mut same) = (0, 0, 0);
                for entry in entries {
                    let compared = world.compare(&entry);
                    match compared.id {
                        Some(_) if compared.is_same => same += 1,
                        Some(id) => {
                            let item = world.item_mut(&id)?;
                            for (name, value) in entry.fields {
                                item.set(&name, Some(value), Timestamp::now(), "import");
                            }
                            changed += 1;
                        }
                        None => {
                            world.add(entry);
                            new += 1;
                        }
                    }
                }
                world.changed();
                return Ok(Reply::Imported { new, changed, same });
            }
            Request::Export { how } => {
                let has = |item: &&Item| item.get(field::PASSWORD).is_none();
                let left_out = world.items.iter().filter(has).count();
                let file = match how {
                    How::Sealed => Exported::Sealed(Bytes(b"made-up sealed copy".to_vec())),
                    How::Table => Exported::Table(Secret::new("title,url,username,password\r\n")),
                };
                world
                    .log
                    .push(Use::Export.line(None, &by.by, Answer::Click));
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
                world.status.travel = Travel::Together {
                    last: None,
                    waits: true,
                };
            }
            Request::AskToEnter => return Ok(Reply::Text("4821 0937 5512".into())),
            Request::LetIn { name, code } | Request::SendAway { name, code } => {
                world
                    .asking
                    .retain(|one| (&one.name, &one.code) != (&name, &code));
            }
            Request::RemoveComputer { name } => {
                world
                    .computers
                    .retain(|one| one.name != name || one.is_this);
                let logins: Vec<Id> = world.items.iter().map(|item| item.id.clone()).collect();
                let known = logins.into_iter().map(|id| Hint {
                    id: Some(id),
                    about: About::KnownTo(name.clone()),
                });
                world.hints.extend(known);
            }
            Request::GitKey => {
                return Ok(Reply::Text("ssh-ed25519 AAAAmadeup doma-recovery".into()));
            }
            Request::Exchange { .. } => return Ok(Reply::Exchange { files: None }),
            Request::Sent { .. } => {
                world.status.travel = Travel::Together {
                    last: Some(Timestamp::now()),
                    waits: false,
                };
            }
            Request::Stays { why } => world.status.travel = Travel::OnlyHere { why },
            Request::OnlyIReadIt { .. } | Request::OldPassword { .. } => {}
            // Everything else has a method of its own.
            _ => return Err(Refusal::NotForYou),
        }
        world.changed();
        Ok(Reply::Done)
    }
}
