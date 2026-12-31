//! [`doma_keys::Core`] on top of `doma-vault` and the guard: the only place where an entry is opened.
//!
//! [`Open`] is what is in memory while it is open. `service.rs` has it behind a lock, and this file lends it to `travel.rs` and `checks.rs`
//! for one request at a time. **Nothing here may wait for the owner or the guard while it holds that lock,** or everything else would stand
//! still.

use crate::away::Away;
use crate::service::{Inside, Service, Typer, now, refused};
use crate::{checks, disk, one_password, travel};
use doma_guard::Answer;
use doma_key_programs::keys::Key as SshKey;
use doma_keys::firefox::{Choice, Offer, What};
use doma_keys::{
    About, AddOn, Asker, Code, Compared, Core, Details, Earlier, Event, Feed, Field, Hint, Id,
    Kept, Kind, NewEntry, OldFile, Refusal, Reply, Request, Role, Row, Run, Secret, Status, Travel,
    Use, Used, Values, WasIn, door, field, is_secret,
};
use doma_vault::{Entry, Stamp, Vault};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// So many entries a minute show a value in the window. Nobody looks at more, and a window that somebody has taken over can't empty it.
const SHOWS: usize = 20;
/// So many servers, and what else the SSH agent remembers.
const MOST_TAKES: usize = 2_000;
/// So many typed commands are remembered.
const MOST_SPENT: usize = 256;
/// For the files of oo7, which can be there before the password is.
const SIGNS_IN: Duration = Duration::from_secs(20);

pub struct Open {
    pub vault: Vault,
    pub here: Here,
}

/// What stays on this computer: the file `here.sealed`. **Only add fields.**
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Here {
    pub used: BTreeMap<String, Used>,
    /// Which entry a server took last, by the checksum of its key.
    pub takes: BTreeMap<String, Id>,
    /// *Not for this site.*
    pub never_saves: BTreeSet<String>,
    pub ignored: Vec<Hint>,
    /// When this computer has first seen that an entry is deleted. The 30 days count from here, because the clock of the other computer can
    /// be wrong.
    pub deleted: BTreeMap<String, Timestamp>,
    /// When it has last looked whether those 30 days are over.
    pub looked: Option<Timestamp>,
    /// How often a password was in the leaks of others, with the time of the value that was looked up.
    pub leaked: BTreeMap<String, (Timestamp, u32)>,
    /// The files of this computer that an entry was in, by its number, and when it has left them. `None` while nobody has said that.
    pub was_in: BTreeMap<String, BTreeMap<String, Option<Timestamp>>>,
    /// *Only I can read this repository.*
    pub only_i_read_it: bool,
    pub draft: Option<Secret>,
    /// The recovery key that opens the main key, by its name. Empty before the 24 words.
    pub for_the_words: String,
    /// What this computer and the repository have to do with each other.
    pub travel: travel::Carried,
    /// The files that nothing could make again have their second copy. An older Doma leaves this out.
    pub twice: bool,
}

/// `entries/0/123…`, the name of this entry in the vault.
pub fn path(id: &Id) -> String {
    let (first, rest) = id.as_str().split_at(1);
    format!("entries/{first}/{rest}")
}

/// The number of an entry, from its name in the vault.
pub fn id(path: &str) -> Option<Id> {
    let digits: String = path.strip_prefix("entries/")?.split('/').collect();
    Id::parse(&digits)
}

fn time(at: &Stamp) -> Timestamp {
    let time = i64::try_from(at.time).ok();
    let time = time.and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or(Timestamp::MAX)
}

impl Open {
    /// An entry as a line of the list.
    pub fn row(&self, id: &Id) -> Option<Row> {
        let entry: &Entry = self.vault.get(&path(id))?;
        let names: Vec<&str> = entry.names().collect();
        let since = names.iter().filter_map(|name| entry.since(name)).max();
        let kind = Kind::parse(&entry.kind);
        let get = |name: &str| entry.get(name);
        let made = time(&entry.made);
        let there = one_password::common(entry);
        let own = self.vault.computer();
        // The entry says it for each computer that was the first. What is noted here is also there if another one was in the same file before.
        let was_in = names.iter().filter(|name| name.starts_with(field::WAS_IN));
        let was_in = was_in.filter(|name| entry.since(name).is_some_and(|at| at.by == own));
        let was_in = was_in.filter_map(|name| Some((entry.get(name)?.to_owned(), None)));
        let mut was_in: BTreeMap<String, Option<Timestamp>> = was_in.collect();
        was_in.extend(
            self.here
                .was_in
                .get(id.as_str())
                .cloned()
                .unwrap_or_default(),
        );
        let was_in = was_in.into_iter().map(|(file, left)| WasIn {
            file,
            until: left.unwrap_or_else(Timestamp::now),
            still: left.is_none(),
        });
        Some(Row {
            changed: since.map_or(made, time),
            deleted: entry.deleted().map(time),
            used: self.here.used.get(id.as_str()).cloned(),
            was_in: was_in.collect(),
            put_away: there.state == doma_one_password::State::Archived,
            vault: match there.state {
                doma_one_password::State::There if there.item.is_some() => there.vault,
                _ => String::new(),
            },
            ..Row::of(id.clone(), &kind, &names, get, made)
        })
    }

    /// All of them, also deleted ones as long as they can come back.
    pub fn rows(&self) -> Vec<Row> {
        let entries = self.vault.entries();
        let there = entries.filter(|(_, entry)| !entry.is_erased());
        there.filter_map(|(path, _)| self.row(&id(path)?)).collect()
    }

    fn details(&self, id: &Id) -> Option<Details> {
        let entry = self.vault.get(&path(id))?;
        let kind = Kind::parse(&entry.kind);
        let fields = entry.fields().filter_map(|(name, values)| {
            let (now, earlier) = values.split_first()?;
            let value = now.text.clone().filter(|_| !is_secret(&kind, name));
            let earlier = earlier.iter().map(|value| Earlier {
                since: time(&value.at),
                on: value.at.by.clone(),
                is_gone: value.text.is_none(),
            });
            Some(Field {
                name: name.into(),
                value,
                since: time(&now.at),
                on: now.at.by.clone(),
                is_gone: now.text.is_none(),
                earlier: earlier.collect(),
            })
        });
        Some(Details {
            row: self.row(id)?,
            fields: fields.collect(),
        })
    }

    /// The one with the same origin that isn't deleted. If two computers have made it before they knew of each other, the older one.
    fn same_as(&self, new: &NewEntry) -> Option<Id> {
        let from = new.plain(field::FROM);
        let same = self.vault.entries().filter(|(_, entry)| {
            !from.is_empty()
                && entry.kind == new.kind.as_str()
                && entry.deleted().is_none()
                // Somebody else can change that one, or take it away.
                && entry.get(field::SHARED).is_none()
                && entry.get(field::FROM) == Some(from)
        });
        same.min_by_key(|(path, entry)| (entry.made.clone(), path.to_string()))
            .and_then(|(path, _)| id(path))
    }

    fn compare(&self, new: &NewEntry) -> Compared {
        let there = self.same_as(new);
        let own: BTreeMap<&str, Secret> = there
            .as_ref()
            .and_then(|there| self.vault.get(&path(there)))
            .map(|entry| {
                let value = |name| Some((name, Secret::new(entry.get(name)?)));
                entry.names().filter_map(value).collect()
            })
            .unwrap_or_default();
        Compared::of(there, new, |name| own.get(name))
    }

    /// Puts in what is new, and adds to what is there.
    fn keep(&mut self, new: &NewEntry, there: Option<&Id>, computer: &str) -> Result<Id, Refusal> {
        let id = self.put(new, there, computer)?;
        // From now on it is in there, and [`Request::LeftFile`] says until when.
        let was_in = new.was_in().map(|file| (file.to_owned(), None));
        let was_in: BTreeMap<_, _> = was_in.collect();
        if !was_in.is_empty() {
            let files = self.here.was_in.entry(id.to_string()).or_default();
            files.extend(was_in);
        }
        Ok(id)
    }

    fn put(&mut self, new: &NewEntry, there: Option<&Id>, computer: &str) -> Result<Id, Refusal> {
        let now = now();
        let Some(there) = there else {
            let stamp = |time: Option<Timestamp>| {
                let time = time.and_then(|time| u64::try_from(time.as_millisecond()).ok());
                Stamp {
                    // One that is still to come would win over every change.
                    time: time.unwrap_or(now).clamp(1, now),
                    by: computer.into(),
                }
            };
            let changed = stamp(new.changed);
            let mut entry = Entry::new(new.kind.as_str(), stamp(new.made));
            for (name, value, until) in &new.earlier {
                let mut at = stamp(Some(*until));
                at.time = at.time.min(changed.time.saturating_sub(1));
                entry.put(name, Some(value.reveal()), at);
            }
            for (name, value) in &new.fields {
                entry.put(name, Some(value.reveal()), changed.clone());
            }
            let path = self.vault.add(entry).map_err(refused)?;
            return id(&path).ok_or(Refusal::NoSuchEntry);
        };
        let change = |entry: &mut Entry, at: Stamp| {
            for (name, value) in &new.fields {
                // Its name and note may have changed here.
                if is_secret(&new.kind, name) || entry.get(name).is_none() {
                    entry.set(name, Some(value.reveal()), at.clone());
                }
            }
        };
        self.vault
            .change(&path(there), now, change)
            .map_err(refused)?;
        checks::is_different(&mut self.here, there);
        Ok(there.clone())
    }

    fn change_all(
        &mut self,
        ids: &[&Id],
        change: impl Fn(&mut Entry, Stamp),
    ) -> Result<(), Refusal> {
        let mut changed = BTreeMap::new();
        for id in ids {
            let path = path(id);
            let before = self.vault.get(&path).ok_or(Refusal::NoSuchEntry)?;
            let mut entry = before.clone();
            change(&mut entry, before.next(now(), self.vault.computer()));
            // Otherwise the repository would get a file for nothing.
            if entry != *before {
                changed.insert(path, entry);
            }
        }
        self.vault.put_all(changed).map_err(refused)?;
        for id in ids {
            checks::is_different(&mut self.here, id);
        }
        Ok(())
    }

    /// The uses of the time while it was locked.
    pub(crate) fn comes_back(&mut self, away: Away) {
        for (id, used) in away.used {
            self.here.used.insert(id.to_string(), used);
        }
        for (server, id) in away.took {
            self.took(&server, &id);
        }
    }

    fn took(&mut self, server: &str, id: &Id) {
        let takes = &mut self.here.takes;
        if takes.len() >= MOST_TAKES && !takes.contains_key(server) {
            let vault = &self.vault;
            takes.retain(|_, id| {
                let entry = vault.get(&path(id));
                entry.is_some_and(|entry| entry.deleted().is_none())
            });
            while takes.len() >= MOST_TAKES {
                takes.pop_first();
            }
        }
        takes.insert(server.into(), id.clone());
    }
}

/// The public half comes from the private one, and never from whoever brings both. The same key is the same entry, from wherever it comes.
fn with_public_half(mut new: NewEntry) -> Result<NewEntry, Refusal> {
    doma_key_programs::keys::tidy(&mut new).map_err(Refusal::Other)?;
    Ok(new)
}

fn remember(list: &mut VecDeque<(i32, u64)>, one: (i32, u64)) {
    list.push_back(one);
    if list.len() > MOST_SPENT {
        list.pop_front();
    }
}

fn no(answer: Answer, is_open: bool) -> Refusal {
    match answer {
        Answer::Nobody => Refusal::Nobody,
        // Nobody was asked, because nobody could answer.
        Answer::NotAllowed if !is_open => Refusal::Locked,
        _ => Refusal::No,
    }
}

impl Inside {
    pub(crate) fn open(&mut self) -> Result<&mut Open, Refusal> {
        let people = self.people.as_mut().ok_or(Refusal::Locked)?;
        Ok(&mut people.open)
    }

    fn is_app(&self, id: &Id) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| saved.one(id).is_some())
    }

    /// The row of an entry that can be used now: an open one, or one that a permission covers.
    fn row(&self, id: &Id) -> Result<Row, Refusal> {
        if let Some(app) = self.saved.as_ref().and_then(|saved| saved.one(id)) {
            return Ok(app.row);
        }
        match &self.people {
            Some(people) => people.open.row(id).ok_or(Refusal::NoSuchEntry),
            None => self.away.row(id).cloned().ok_or(Refusal::Locked),
        }
    }

    fn value(&self, id: &Id, name: &str) -> Option<Secret> {
        if let Some(saved) = self.saved.as_ref().filter(|_| self.is_app(id)) {
            return saved.value(id, name);
        }
        match &self.people {
            Some(people) => {
                let entry = people.open.vault.get(&path(id))?;
                entry.get(name).map(Secret::new)
            }
            None => self.away.value(id, name).cloned(),
        }
    }

    fn values(&self, id: &Id, fields: &[&str]) -> Values {
        let value = |name: &&str| Some(((*name).to_owned(), self.value(id, name)?));
        fields.iter().filter_map(value).collect()
    }

    /// When it was used last, and by whom. A disk that is full doesn't keep anybody from using a key.
    fn used(&mut self, id: &Id, by: &Asker) {
        let used = Used {
            at: Timestamp::now(),
            by: by.by.words(),
        };
        match &mut self.people {
            Some(people) => {
                people.open.here.used.insert(id.to_string(), used);
                self.keep_here();
            }
            None => {
                self.away.used.insert(id.clone(), used);
            }
        }
    }

    fn keep_here(&mut self) {
        if let Some(people) = &mut self.people
            && let Err(e) = people.write_here()
        {
            self.problem = disk::why(&e);
        }
    }

    /// An entry is another one than before.
    pub(crate) fn has_changed(&mut self) {
        self.problem.clear();
        self.keep_here();
        if let Some(people) = &self.people {
            self.travel = travel::status(&people.open);
        }
    }
}

impl Service {
    /// Asks the owner. While it is locked, only a permission that runs counts, because nobody could answer. A balloon says so later. Whoever has
    /// typed it reads in the terminal that it is locked.
    fn agrees(
        &self,
        by: &Asker,
        question: doma_guard::Question,
        is_typed: bool,
    ) -> Result<Answer, Refusal> {
        let is_open = self.inside().people.is_some();
        let question = doma_guard::Question {
            quiet: !is_open,
            ..question
        };
        match self.guard.ask(&question, by.process.as_ref()) {
            answer if answer.is_yes() => Ok(answer),
            answer => {
                let why = no(answer, is_open);
                let is_news = match why {
                    Refusal::Nobody => true,
                    Refusal::Locked => !is_typed,
                    _ => false,
                };
                if is_news {
                    let said = doma_keys::unanswered(&question, &by.by);
                    self.desk.tell(Event::Unanswered { said });
                }
                Err(why)
            }
        }
    }

    /// Something that the repository doesn't have yet.
    fn tell_change(&self) {
        self.tell_state();
        self.tell(&Event::Send);
        self.one_password.has_changed();
    }

    /// Something has come from 1Password. **That is no reason to look there again,** and the other computers get it, too.
    pub(crate) fn entries_have_come(&self) {
        self.inside().has_changed();
        self.tell_state();
        self.tell(&Event::Send);
    }

    fn log(&self, by: &Asker, row: Option<&Row>, what: &Use) {
        self.guard.write(&what.line(row, &by.by, Answer::Click));
    }

    /// Changes several entries at once: all of them, or none if the disk is full. Each password of an app is a file for itself, and these go one
    /// after the other.
    fn each(
        &self,
        ids: &[Id],
        change: impl Fn(&mut Entry, Stamp),
        app: impl Fn(&mut crate::saved::Saved, &Id) -> std::io::Result<()>,
    ) -> Result<Vec<Row>, Refusal> {
        let mut inside = self.inside();
        let rows: Result<Vec<Row>, Refusal> = ids.iter().map(|id| inside.row(id)).collect();
        let rows = rows?;
        let (apps, entries): (Vec<&Id>, Vec<&Id>) = ids.iter().partition(|id| inside.is_app(id));
        if !entries.is_empty() {
            inside.open()?.change_all(&entries, change)?;
        }
        inside.has_changed();
        for id in apps {
            let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
            app(saved, id).map_err(|e| Refusal::Other(disk::why(&e)))?;
        }
        Ok(rows)
    }

    /// The window shows a value. Everything of one entry counts as one, or a project with 30 values couldn't be seen.
    fn may_show(&self, by: &Asker, id: &Id, what: &Use) -> Result<(), Refusal> {
        let shows = matches!(
            what,
            Use::Show { .. } | Use::Copy { .. } | Use::ToFile { .. }
        );
        if by.role != Role::Window || !shows {
            return Ok(());
        }
        let mut inside = self.inside();
        let now = Instant::now();
        let shown = &mut inside.shown;
        shown.retain(|(at, _)| now - *at < Duration::from_secs(60));
        if shown.iter().any(|(_, other)| other == id) {
            return Ok(());
        }
        if shown.len() >= SHOWS {
            return Err(Refusal::TooOften);
        }
        shown.push_back((now, id.clone()));
        Ok(())
    }

    /// Hands a request to one of the other parts.
    fn with_open(
        &self,
        request: Request,
        answer: impl FnOnce(&mut Open, Request) -> Result<Reply, Refusal>,
    ) -> Result<Reply, Refusal> {
        // These only look.
        let only_reads = matches!(
            request,
            Request::Computers
                | Request::GitKey
                | Request::AtHost
                | Request::LookInside { .. }
                | Request::LeakQuestions
                | Request::FoundLeaks
                | Request::Export { .. }
        );
        let sends = matches!(
            request,
            Request::Import { .. }
                | Request::BringCopy { .. }
                | Request::SendAway { .. }
                | Request::RemoveComputer { .. }
                | Request::NewWords { .. }
                | Request::WasLost { .. }
                | Request::IsAtHost { .. }
        );
        let looks = matches!(
            request,
            Request::Words { .. }
                | Request::AskToEnter
                | Request::SameCode { .. }
                | Request::OnlyIReadIt { .. }
                // Somebody is waiting at the other screen.
                | Request::LetIn { .. }
        );
        let is_from_others = matches!(request, Request::Exchange { .. });
        let reply = {
            let mut inside = self.inside();
            let reply = answer(inside.open()?, request)?;
            if only_reads {
                return Ok(reply);
            }
            self.keep_for_the_words(&mut inside);
            inside.has_changed();
            reply
        };
        self.tell_state();
        if is_from_others {
            self.one_password.others_have_come();
        }
        if sends {
            self.tell(&Event::Send);
            self.one_password.has_changed();
        }
        if looks {
            self.tell(&Event::Look);
        }
        Ok(reply)
    }

    /// What only the service itself knows.
    fn own_hints(&self, inside: &Inside) -> Vec<Hint> {
        let about = |about| Hint { id: None, about };
        let mut hints = Vec::new();
        let is_empty = || {
            let people = inside.people.as_ref();
            people.is_none_or(|people| people.open.rows().is_empty())
        };
        match &inside.travel {
            // The first sign-in makes an empty one, and nobody needs words for that.
            Travel::NoWords if !is_empty() => hints.push(about(About::NoWords)),
            Travel::OnlyHere { why } => hints.push(about(About::OnlyHere(*why))),
            _ => {}
        }
        let has_a_login = || {
            let people = inside.people.as_ref();
            people.is_some_and(|people| {
                let mut rows = people.open.rows().into_iter();
                rows.any(|row| row.kind == Kind::Login && row.deleted.is_none())
            })
        };
        if self.add_on() == AddOn::NotYet && has_a_login() {
            hints.push(about(About::NoAddOn));
        }
        hints
    }
}

impl Core for Service {
    fn status(&self) -> Status {
        Service::status(self)
    }

    fn wait_open(&self, apps: bool, patience: Duration) -> bool {
        Service::wait_open(self, apps, patience)
    }

    fn who(&self, process: Arc<OwnedFd>) -> Option<Asker> {
        let who = self.guard.who(&process)?;
        Some(Asker::of(who, Some(process)))
    }

    fn look(&self, by: &Asker) -> Option<String> {
        self.guard.look(by.process.as_ref()?)
    }

    fn rows(&self) -> Vec<Row> {
        let inside = self.inside();
        match &inside.people {
            Some(people) => people.open.rows(),
            None => inside.away.rows(),
        }
    }

    fn apps(&self) -> Result<Vec<Details>, Refusal> {
        let inside = self.inside();
        let mut all = inside.saved.as_ref().ok_or(Refusal::Locked)?.details();
        if let Some(people) = &inside.people {
            for one in &mut all {
                one.row.used = people.open.here.used.get(one.row.id.as_str()).cloned();
            }
        }
        Ok(all)
    }

    fn details(&self, id: &Id) -> Result<Details, Refusal> {
        let mut inside = self.inside();
        if let Some(app) = inside.saved.as_ref().and_then(|saved| saved.one(id)) {
            return Ok(app);
        }
        inside.open()?.details(id).ok_or(Refusal::NoSuchEntry)
    }

    fn has(&self, id: &Id, field: &str, value: &Secret) -> bool {
        let mut inside = self.inside();
        let Ok(open) = inside.open() else {
            return false;
        };
        let own = open.vault.get(&path(id)).and_then(|entry| entry.get(field));
        own.is_some_and(|own| Secret::new(own) == *value)
    }

    fn takes(&self, server: &str) -> Option<Id> {
        let inside = self.inside();
        match &inside.people {
            Some(people) => people.open.here.takes.get(server).cloned(),
            None => inside
                .away
                .took
                .get(server)
                .or_else(|| inside.away.takes.get(server))
                .cloned(),
        }
    }

    fn took(&self, server: &str, id: &Id) {
        let mut inside = self.inside();
        match &mut inside.people {
            Some(people) if people.open.here.takes.get(server) == Some(id) => {}
            Some(people) => {
                people.open.took(server, id);
                inside.keep_here();
            }
            None => {
                inside.away.took.insert(server.into(), id.clone());
            }
        }
    }

    fn use_it(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        // One command of `gh` makes several requests.
        let run = Run::of(by, what);
        let known = self.inside().row(id);
        if let Err(Refusal::Locked) = known {
            self.is_locked_for(by, Some(id), what);
        }
        let row = known?;
        let (is_free, is_covered, is_told) = {
            let mut inside = self.inside();
            let is_open = inside.people.is_some();
            let free = by.is_free(what).filter(|_| is_open);
            let free = free.filter(|free| match free.once_for {
                Some(typed) if inside.spent.contains(&typed) => false,
                Some(typed) => {
                    remember(&mut inside.spent, typed);
                    true
                }
                None => true,
            });
            let runs = &inside.runs;
            let is_covered = is_open && run.is_some_and(|run| runs.covers(run, Instant::now()));
            let is_told = run.is_some_and(|run| runs.is_told(run));
            (free, is_covered, is_told)
        };
        let without = match is_free {
            Some(free) => Some(free.answer),
            None => is_covered.then_some(Answer::Once),
        };
        let asked = match without {
            // What it asks itself, the guard writes down itself.
            Some(answer) if !is_told => {
                self.guard.write(&what.line(Some(&row), &by.by, answer));
                None
            }
            Some(_) => None,
            None => {
                let question = doma_guard::Question {
                    changed: by.why_not_free(what).unwrap_or_default().into(),
                    again: is_told,
                    ..what.question(Some(&row), &by.program)
                };
                Some(self.agrees(by, question, by.is_free(what).is_some())?)
            }
        };
        let values = {
            let mut inside = self.inside();
            // The screen can have been locked while the question was open.
            inside.row(id)?;
            if let Some(run) = run {
                inside.runs.did(run, asked, Instant::now());
            }
            if !is_told {
                inside.used(id, by);
            }
            inside.values(id, fields)
        };
        if !is_told {
            self.tell(&Event::Changed);
        }
        Ok(values)
    }

    fn use_apps(&self, by: &Asker, ids: &[Id], what: &Use) -> Result<Vec<(Id, Secret)>, Refusal> {
        let first = ids.first().ok_or(Refusal::NoSuchEntry)?;
        let row = {
            let inside = self.inside();
            inside.saved.as_ref().ok_or(Refusal::Locked)?;
            // Only what apps have saved. For everything else, the question would say something wrong.
            if !ids.iter().all(|id| inside.is_app(id)) {
                return Err(Refusal::NoSuchEntry);
            }
            inside.row(first)?
        };
        self.agrees(by, what.question(Some(&row), &by.program), false)?;
        let mut found = Vec::new();
        {
            let mut inside = self.inside();
            inside.saved.as_ref().ok_or(Refusal::Locked)?;
            for id in ids {
                let value = inside.value(id, field::SAVED);
                found.extend(value.map(|value| (id.clone(), value)));
                inside.used(id, by);
            }
        }
        self.tell(&Event::Changed);
        Ok(found)
    }

    fn click(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal> {
        let row = self.inside().row(id)?;
        self.may_show(by, id, what)?;
        let values = {
            let mut inside = self.inside();
            if inside.people.is_none() && !inside.is_app(id) {
                return Err(Refusal::Locked);
            }
            inside.used(id, by);
            inside.values(id, fields)
        };
        self.log(by, Some(&row), what);
        self.tell(&Event::Changed);
        Ok(values)
    }

    fn own_app(&self, by: &Asker, id: &Id) -> Result<Secret, Refusal> {
        const SELDOM: i64 = 60 * 60;
        let mut inside = self.inside();
        let saved = inside.saved.as_ref().ok_or(Refusal::Locked)?;
        let value = saved.value(id, field::SAVED).ok_or(Refusal::NoSuchEntry)?;
        let last = match &inside.people {
            Some(people) => people.open.here.used.get(id.as_str()),
            None => inside.away.used.get(id),
        };
        let now = Timestamp::now().as_second();
        if last.is_none_or(|last| now - last.at.as_second() > SELDOM) {
            inside.used(id, by);
        }
        Ok(value)
    }

    fn give_to_app(&self, id: &Id, app: &str) -> Result<(), Refusal> {
        {
            let mut inside = self.inside();
            let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
            let fields = [(field::APP.to_owned(), Some(Secret::new(app)))];
            let given = saved.change(id, &fields);
            given.map_err(|e| Refusal::Other(disk::why(&e)))?;
        }
        self.tell(&Event::Changed);
        Ok(())
    }

    fn take_old(&self, files: Vec<OldFile>) {
        // Without the key for them, they stay where they are until the next sign-in.
        if !Service::wait_open(self, true, SIGNS_IN) {
            return;
        }
        {
            let mut inside = self.inside();
            let password = inside.password.take();
            let saved = inside.saved.as_mut();
            if let Some(Err(e)) = saved.map(|saved| saved.take_old(files, password.as_ref())) {
                tracing::warn!("What oo7 has can't be taken over: {e}");
                inside.problem = disk::why(&e);
            }
        }
        self.tell(&Event::Changed);
    }

    fn old_waits(&self) -> bool {
        let inside = self.inside();
        inside
            .saved
            .as_ref()
            .is_none_or(crate::saved::Saved::can_have_more)
    }

    fn is_locked_for(&self, by: &Asker, id: Option<&Id>, what: &Use) {
        let row = id.and_then(|id| self.inside().away.name(id).cloned());
        let line = what.line(row.as_ref(), &by.by, Answer::NotAllowed);
        self.guard.write(&line);
        // Whoever has typed it reads in the terminal that it is locked.
        if by.is_free(what).is_none() {
            let said = doma_keys::sentence(&line);
            self.desk.tell(Event::Unanswered { said });
        }
    }

    fn refuse(&self, by: &Asker, id: &Id, what: &Use) {
        let row = {
            let inside = self.inside();
            // While it is locked, only the names of the SSH keys are there.
            let row = inside.row(id).ok();
            row.or_else(|| inside.away.name(id).cloned())
        };
        self.guard
            .write(&what.line(row.as_ref(), &by.by, Answer::NotAllowed));
    }

    fn consent(&self, by: &Asker, what: &Use) -> Result<(), Refusal> {
        // What nobody can open can still be put aside.
        let question = what.question(None, "");
        match self.guard.ask(&question, by.process.as_ref()) {
            answer if answer.is_yes() => Ok(()),
            answer => Err(no(answer, true)),
        }
    }

    fn keep(
        &self,
        by: &Asker,
        entry: NewEntry,
        replaces: bool,
        what: &Use,
        asks: Option<&Row>,
    ) -> Result<Kept, Refusal> {
        if entry.kind == Kind::App {
            let id = {
                let mut inside = self.inside();
                let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
                let id = saved.add(entry);
                id.map_err(|e| Refusal::Other(disk::why(&e)))?
            };
            self.tell(&Event::Changed);
            return Ok(Kept {
                id,
                is_new: true,
                public: None,
            });
        }
        let entry = with_public_half(entry)?;
        if asks.is_some() {
            self.agrees(by, what.question(asks, ""), false)?;
        }
        let (kept, row) = {
            let mut inside = self.inside();
            let open = inside.open()?;
            let compared = open.compare(&entry);
            if !compared.other.is_empty() && !replaces {
                return Err(Refusal::OtherValue(compared.other));
            }
            let id = open.keep(&entry, compared.id.as_ref(), &self.setup.computer)?;
            let row = open.row(&id).ok_or(Refusal::NoSuchEntry)?;
            inside.has_changed();
            let kept = Kept {
                id,
                is_new: compared.id.is_none(),
                public: Some(row.public_key.clone()).filter(|key| !key.is_empty()),
            };
            (kept, row)
        };
        // With a question, the guard has written it down already.
        if asks.is_none() {
            self.log(by, Some(&row), what);
        }
        self.tell_change();
        Ok(kept)
    }

    fn compare(&self, entry: &NewEntry) -> Result<Compared, Refusal> {
        let entry = with_public_half(entry.clone())?;
        let mut inside = self.inside();
        let files_may_go = inside.status("").files_may_go();
        let mut compared = inside.open()?.compare(&entry);
        compared.file_may_go = compared.is_same && files_may_go;
        Ok(compared)
    }

    fn change(
        &self,
        by: &Asker,
        id: &Id,
        fields: Vec<(String, Option<Secret>)>,
        what: &Use,
    ) -> Result<(), Refusal> {
        let row = {
            let mut inside = self.inside();
            if inside.is_app(id) {
                let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
                let changed = saved.change(id, &fields);
                changed.map_err(|e| Refusal::Other(disk::why(&e)))?;
                inside.row(id)?
            } else {
                let open = inside.open()?;
                let kind = open.row(id).ok_or(Refusal::NoSuchEntry)?.kind;
                let fields = with_changed_key(kind, fields)?;
                let change = |entry: &mut Entry, at: Stamp| {
                    for (name, value) in &fields {
                        entry.set(name, value.as_ref().map(Secret::reveal), at.clone());
                    }
                };
                open.vault
                    .change(&path(id), now(), change)
                    .map_err(refused)?;
                checks::is_different(&mut open.here, id);
                let row = open.row(id).ok_or(Refusal::NoSuchEntry)?;
                inside.has_changed();
                row
            }
        };
        if row.asks_always {
            self.take_back(std::slice::from_ref(id));
        }
        if !by.role.is_own_app(&row) {
            self.log(by, Some(&row), what);
        }
        match row.kind {
            Kind::App => self.tell(&Event::Changed),
            _ => self.tell_change(),
        }
        Ok(())
    }

    fn delete(&self, by: &Asker, ids: &[Id]) -> Result<(), Refusal> {
        let rows = self.each(
            ids,
            |entry, at| entry.delete(at),
            |saved, id| saved.delete(id),
        )?;
        {
            let mut inside = self.inside();
            if let Some(people) = &mut inside.people {
                let now = Timestamp::now();
                for row in &rows {
                    let id = row.id.to_string();
                    match row.kind {
                        // An app can make and delete thousands of them.
                        Kind::App => people.open.here.used.remove(&id).map(drop),
                        _ => people.open.here.deleted.insert(id, now).map(drop),
                    };
                }
            }
            inside.keep_here();
        }
        // Whatever runs for them ends.
        self.take_back(ids);
        for row in rows.iter().filter(|row| !by.role.is_own_app(row)) {
            self.log(by, Some(row), &Use::Delete);
        }
        // Passwords of apps stay on this computer.
        match rows.iter().all(|row| row.kind == Kind::App) {
            true => self.tell(&Event::Changed),
            false => self.tell_change(),
        }
        Ok(())
    }

    fn offer(&self, offer: Offer) -> Option<usize> {
        let fits =
            |choice: &Choice| matches!(choice.what, What::Login | What::Passkey | What::Code);
        if !offer.place.is_balloon() && offer.choices.iter().any(fits) {
            // What is on the phone can be newer.
            self.one_password.at_field();
        }
        self.desk.offer(offer)
    }

    fn looks_elsewhere(&self, _: &str) -> bool {
        let looks = self.one_password.looks_for_field();
        if looks {
            self.tell(&Event::Status(Service::status(self)));
        }
        looks
    }

    fn link(&self, link: doma_keys::link::Link) {
        self.one_password.link(link);
    }

    fn add_rows(&self, offer: u64, more: Vec<doma_keys::firefox::Choice>) {
        self.desk.add_rows(offer, more);
    }

    fn close(&self, offer: u64) {
        self.desk.close(offer);
    }

    fn open(&self, id: Option<Id>) {
        self.desk.open(id);
    }

    fn open_to_unlock(&self) {
        self.desk.open_to_unlock();
    }

    fn has_add_on(&self) {
        let was = self.has_add_on.swap(true, Ordering::Relaxed);
        if !was && self.setup.add_on == AddOn::NotYet {
            self.tell_state();
        }
    }

    fn add_on_begins(&self) {
        self.keep_add_on();
    }

    fn never_saves(&self, site: &str) -> bool {
        // While it is locked, nothing could be saved either.
        let inside = self.inside();
        inside
            .people
            .as_ref()
            .is_none_or(|people| people.open.here.never_saves.contains(site))
    }

    fn never_save(&self, site: &str) {
        let mut inside = self.inside();
        if let Some(people) = &mut inside.people {
            people.open.here.never_saves.insert(site.into());
            inside.keep_here();
        }
    }

    fn save_again(&self, site: &str) {
        let mut inside = self.inside();
        if let Some(people) = &mut inside.people {
            people.open.here.never_saves.remove(site);
            inside.keep_here();
        }
    }

    fn not_saved(&self, said: &str) {
        self.desk.tell(Event::NotSaved { said: said.into() });
    }

    fn watch(&self) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        self.feeds().push(feed.clone());
        feed
    }

    fn desk(&self, files: Vec<OwnedFd>) -> Arc<Feed> {
        self.desk_comes(files)
    }

    fn next_bus(&self) -> Option<Vec<OwnedFd>> {
        self.desk.next_bus()
    }

    fn more(&self, by: &Asker, request: Request) -> Result<Reply, Refusal> {
        match request {
            Request::Unlock { password } => {
                let typer = match by.role {
                    Role::Lock => Typer::Screen,
                    Role::Window => Typer::Window,
                    _ => Typer::Terminal,
                };
                match typer {
                    // Nobody waits for Argon2 before they see their desktop.
                    Typer::Screen => self.screen_is_unlocked(password),
                    _ => {
                        self.unlock(typer, password.reveal().as_bytes());
                    }
                }
                Ok(Reply::Status(Service::status(self)))
            }
            Request::Lock => {
                match by.role {
                    Role::Program => self.locked_by_program()?,
                    _ => self.lock(),
                }
                if !by.role.is_ours() {
                    self.log(by, None, &Use::Lock);
                }
                Ok(Reply::Done)
            }
            Request::Look => {
                self.tell(&Event::Look);
                Ok(Reply::Done)
            }
            Request::Chosen { offer, row } => {
                self.desk.chosen(offer, row);
                Ok(Reply::Done)
            }
            Request::StartAnew => {
                self.start_anew()?;
                self.tell_state();
                Ok(Reply::Done)
            }
            Request::Words { words } if Service::status(self).is_stuck() => {
                self.repair(&words)?;
                self.tell_state();
                self.tell(&Event::Look);
                Ok(Reply::Done)
            }
            Request::Show {
                id,
                field,
                since,
                why,
            } => {
                let what = door::shown(why, &field);
                self.may_show(by, &id, &what)?;
                let (value, row) = {
                    let mut inside = self.inside();
                    let since = since.ok_or(Refusal::NoSuchEntry)?;
                    let value = match &inside.saved {
                        Some(saved) if inside.is_app(&id) => saved.earlier(&id, &field, since),
                        _ => {
                            let open = inside.open()?;
                            let entry = open.vault.get(&path(&id)).ok_or(Refusal::NoSuchEntry)?;
                            let mut all = entry.fields().filter(|(name, _)| *name == field);
                            let values = all.next().map(|(_, values)| values).unwrap_or_default();
                            let value = values.iter().find(|value| time(&value.at) == since);
                            value
                                .and_then(|value| value.text.as_deref())
                                .map(Secret::new)
                        }
                    };
                    (value.ok_or(Refusal::NoSuchEntry)?, inside.row(&id)?)
                };
                self.log(by, Some(&row), &what);
                Ok(Reply::Secret(value))
            }
            Request::Digits { id, copied } => {
                let (code, row) = {
                    let inside = self.inside();
                    let row = inside.row(&id)?;
                    (inside.value(&id, field::CODE), row)
                };
                let code = code.ok_or(Refusal::NoSuchEntry)?;
                let code = Code::parse(code.reveal()).map_err(|why| Refusal::Other(why.into()))?;
                if copied {
                    let field = field::CODE.into();
                    self.log(by, Some(&row), &Use::Copy { field });
                }
                Ok(Reply::Digits(code.at(now() / 1000)))
            }
            Request::MakeSshKey { title } => {
                let none = || Refusal::Other("This computer has no random numbers.".into());
                let private = SshKey::new(&title).and_then(|key| key.file());
                let private = Secret::from(private.ok_or_else(none)?);
                let new = NewEntry::ssh_key(&title, private);
                let what = Use::Keep {
                    fields: vec![field::PRIVATE_KEY.into()],
                    changes: false,
                };
                Core::keep(self, by, new, false, &what, None).map(Reply::Kept)
            }
            Request::BringBack { ids } => {
                self.each(&ids, one_password::brings_back, |saved, id| {
                    saved.bring_back(id)
                })?;
                let mut inside = self.inside();
                if let Some(people) = &mut inside.people {
                    for id in &ids {
                        people.open.here.deleted.remove(id.as_str());
                    }
                }
                inside.keep_here();
                drop(inside);
                self.tell_change();
                Ok(Reply::Done)
            }
            Request::Erase { ids } => {
                {
                    let inside = self.inside();
                    for id in &ids {
                        inside.row(id)?.deleted.ok_or(Refusal::NoSuchEntry)?;
                    }
                }
                self.each(&ids, |entry, _| entry.erase(), |saved, id| saved.erase(id))?;
                self.tell_change();
                Ok(Reply::Done)
            }
            Request::ForgetEarlier { id } => {
                self.each(
                    std::slice::from_ref(&id),
                    |entry, _| entry.forget_earlier(),
                    |saved, id| saved.forget_earlier(id),
                )?;
                self.tell_change();
                Ok(Reply::Done)
            }
            Request::ToLookAt => {
                // It looks for itself, so nothing may be held here.
                let there = one_password::more(self, doma_keys::one_password::Wish::State)?;
                let there = doma_keys::one_password::hints(&there, Timestamp::now());
                let mut inside = self.inside();
                let own = self.own_hints(&inside);
                let apps = inside.saved.as_ref().map(|saved| saved.hints());
                let open = inside.open()?;
                let mut hints = checks::hints(open, Timestamp::now());
                hints.extend(travel::hints(open));
                hints.extend(own);
                hints.extend(apps.unwrap_or_default());
                hints.extend(there);
                let ignored = &open.here.ignored;
                hints.retain(|hint| !ignored.contains(hint));
                Ok(Reply::Hints(hints))
            }
            Request::LeftFile { id, file } => {
                let mut inside = self.inside();
                let open = inside.open()?;
                let now = Timestamp::now();
                let is_in = |row: &Row| row.was_in.iter().any(|was| was.file == file && was.still);
                let rows = open.rows().into_iter();
                let rows = rows.filter(|row| id.as_ref().is_none_or(|id| *id == row.id));
                for row in rows.filter(is_in) {
                    let files = open.here.was_in.entry(row.id.to_string()).or_default();
                    files.insert(file.clone(), Some(now));
                }
                inside.keep_here();
                Ok(Reply::Done)
            }
            Request::Ignore { hints } => {
                {
                    let mut inside = self.inside();
                    for hint in hints {
                        let saved = inside.saved.as_mut();
                        let is_of_an_app = saved.is_some_and(|saved| {
                            saved.ignore(&hint).unwrap_or_else(|e| {
                                tracing::warn!("A hint can't be forgotten: {e}");
                                false
                            })
                        });
                        let open = inside.open()?;
                        if !is_of_an_app && !open.here.ignored.contains(&hint) {
                            open.here.ignored.push(hint);
                        }
                    }
                    inside.keep_here();
                }
                self.tell(&Event::Changed);
                Ok(Reply::Done)
            }
            Request::KeepDraft { draft } => {
                let mut inside = self.inside();
                inside.open()?.here.draft = draft;
                let written = inside.people.as_mut().map(|people| people.write_here());
                match written {
                    Some(Err(e)) => Err(Refusal::Other(disk::why(&e))),
                    _ => Ok(Reply::Done),
                }
            }
            Request::Draft => {
                let mut inside = self.inside();
                let draft = inside.open()?.here.draft.clone();
                Ok(Reply::Secret(draft.unwrap_or_default()))
            }
            Request::OldPassword { password } => {
                {
                    let mut inside = self.inside();
                    let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
                    saved.old_password(&password)?;
                }
                self.tell(&Event::Changed);
                Ok(Reply::Done)
            }
            Request::OldFiles => {
                let mut inside = self.inside();
                let saved = inside.saved.as_mut().ok_or(Refusal::Locked)?;
                let files = saved.old_files();
                files
                    .map(Reply::Files)
                    .map_err(|e| Refusal::Other(disk::why(&e)))
            }
            Request::OnePassword(wish) => {
                let state = one_password::more(self, wish)?;
                Ok(Reply::OnePassword(Box::new(state)))
            }
            Request::LeakQuestions
            | Request::Leaked { .. }
            | Request::FoundLeaks
            | Request::Import { .. }
            | Request::Export { .. } => self.with_open(request, checks::more),
            // What was sealed for the way before it was locked.
            Request::Exchange { .. } | Request::Sent { .. } if self.inside().people.is_none() => {
                self.inside().away.travel.answer(request)
            }
            Request::Exchange { .. }
            | Request::Sent { .. }
            | Request::Stays { .. }
            | Request::OwnKey { .. }
            | Request::Computers
            | Request::LookInside { .. }
            | Request::Words { .. }
            | Request::NewWords { .. }
            | Request::WasLost { .. }
            | Request::AtHost
            | Request::IsAtHost { .. }
            | Request::AskToEnter
            | Request::SameCode { .. }
            | Request::LetIn { .. }
            | Request::SendAway { .. }
            | Request::RemoveComputer { .. }
            | Request::GitKey
            | Request::OnlyIReadIt { .. }
            | Request::BringCopy { .. } => self.with_open(request, travel::more),
            // Everything else has a method of its own.
            _ => Err(Refusal::NotForYou),
        }
    }
}

/// A key that somebody puts into an entry brings its public half along.
fn with_changed_key(
    kind: Kind,
    mut fields: Vec<(String, Option<Secret>)>,
) -> Result<Vec<(String, Option<Secret>)>, Refusal> {
    let private = fields.iter().find(|(name, _)| name == field::PRIVATE_KEY);
    let private = private.and_then(|(_, value)| value.clone());
    let Some(private) = private.filter(|_| kind == Kind::SshKey) else {
        return Ok(fields);
    };
    let new = with_public_half(NewEntry::ssh_key("", private))?;
    for name in [field::PRIVATE_KEY, field::PUBLIC_KEY, field::FROM] {
        fields.retain(|(other, _)| other != name);
        fields.push((name.into(), new.get(name).cloned()));
    }
    Ok(fields)
}

impl Service {
    /// Ends every permission for these entries.
    fn take_back(&self, ids: &[Id]) {
        let allowed = self.guard.allowed().unwrap_or_default();
        for grant in allowed {
            let is_it =
                doma_keys::entry_of(&grant.item).is_some_and(|(other, _)| ids.contains(&other));
            if is_it && let Err(e) = self.guard.take_back(grant.id) {
                tracing::warn!("A permission goes on: {e}");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use doma_vault::Stamp;

    #[test]
    fn a_number_and_a_name_in_the_vault_belong_together() {
        let number = Id::parse("0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(path(&number), "entries/0/123456789abcdef0123456789abcdef");
        assert_eq!(id(&path(&number)), Some(number));
        for odd in ["mark", "entries/0/12", "secrets/keys.toml", "entries/../x"] {
            assert_eq!(id(odd), None, "{odd}");
        }
    }

    #[test]
    fn an_entry_of_the_vault_is_a_line_of_the_list() {
        let folder = tempfile::tempdir().unwrap();
        let own = std::sync::Arc::new(doma_vault::InMemory::default());
        let mut vault = Vault::new(&folder.path().join("set"), own, "pc").unwrap();
        let at = |time| Stamp {
            time,
            by: "pc".into(),
        };
        let mut entry = Entry::new("login", at(1_000));
        entry.set("title", Some("GitHub"), at(1_000));
        entry.set("user", Some("sam"), at(1_000));
        entry.set("password", Some("secret"), at(5_000));
        let id = id(&vault.add(entry).unwrap()).unwrap();
        let open = Open {
            vault,
            here: Here::default(),
        };
        let row = open.row(&id).unwrap();
        assert_eq!((row.title.as_str(), row.about.as_str()), ("GitHub", "sam"));
        assert_eq!(row.changed.as_millisecond(), 5_000);
        assert!(row.deleted.is_none() && !format!("{row:?}").contains("secret"));
    }
}
