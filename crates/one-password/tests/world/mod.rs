//! Both sides in memory: a 1Password with a phone, and computers with real entries. Everything that can break in between breaks when a test says
//! so. **[`Pc`] is how the service has to do it, too.**

mod through;

use doma_keys::one_password::{
    At, Fate, Got, Item, Key, Line, List, MARK, Piece, Sort, Trouble, Write,
};
use doma_keys::{Id, Kind, Secret, field};
use doma_one_password::{
    Applied, Common, Entry, Field, Here, Instead, Kept, Known, Outcome, Short, State, Step, There,
    look,
};
use doma_vault::Stamp;
use jiff::Timestamp;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// `app_look.rs` runs the same tests with the app of 1Password between a look and the phone.
pub fn is_app() -> bool {
    let own = std::env::current_exe().unwrap();
    let name = own.file_name().unwrap().to_string_lossy().into_owned();
    name.starts_with("app_")
}

pub const ACCOUNT: &str = "SAM";
/// The vault for new ones.
pub const OWN: &str = "personal";
/// Another one that nobody else can write to.
pub const SECOND: &str = "second";
/// Others can write to this one.
pub const SHARED: &str = "shared";

pub fn time(second: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + second).unwrap()
}

/// An item as 1Password itself has it.
#[derive(Debug, Clone)]
pub struct Thing {
    pub item: Item,
    pub is_deleted: bool,
    /// What `op` never shows. No write may take it away.
    pub passkey: Option<String>,
    /// All versions before this one.
    pub history: Vec<Item>,
}

/// Something that happens in the middle of something else.
pub type Then<T> = Box<dyn FnOnce(&mut T) + Send>;

/// Something between a look and the phone, with a number for each request. `tests/app_look.rs` puts the app of 1Password there.
pub trait Between {
    fn list(&mut self, phone: &mut Phone) -> Result<List, Trouble>;
    fn get(&mut self, phone: &mut Phone, keys: &[Key]) -> Result<Vec<Got>, Trouble>;
    fn check(&mut self, phone: &mut Phone, keys: &[Key]) -> Result<Vec<Fate>, Trouble>;
    fn write(&mut self, phone: &mut Phone, write: &Write) -> Result<Item, Trouble>;
}

#[derive(Default)]
pub struct Phone {
    pub between: Option<Box<dyn Between + Send>>,
    pub things: BTreeMap<Key, Thing>,
    pub vaults: Vec<String>,
    /// Those that nobody else can write to.
    pub own: Vec<String>,
    pub read_only: Vec<String>,
    pub account: String,
    pub clock: i64,
    pub last: u32,
    pub requests: usize,
    pub writes: Vec<Write>,
    /// After so many more requests, this happens once.
    pub fails: Option<(usize, Trouble)>,
    /// The next write arrives, and its answer doesn't.
    pub loses_answer: bool,
    /// The phone sets this password right before the next write.
    pub is_faster: Option<(Key, String)>,
    /// The next list is this one, because somebody has kept it.
    pub old_list: Option<List>,
    /// Something that no write should do.
    pub breaks_more: bool,
    /// It keeps notes only in capital letters.
    pub shouts: bool,
    /// It says yes to another note, and keeps the old one.
    pub sleeps: bool,
    /// These can't be read, once.
    pub hiccups: std::collections::BTreeSet<Key>,
    /// Somebody uses the phone right before the next write.
    pub before_write: Option<Then<Phone>>,
}

pub fn piece(id: &str, sort: Sort, value: &str) -> Piece {
    Piece {
        id: id.into(),
        section: String::new(),
        label: id.into(),
        sort,
        value: Some(Secret::new(value)),
    }
}

impl Phone {
    pub fn new() -> Phone {
        Phone {
            between: is_app().then(through::between),
            vaults: vec![OWN.into(), SECOND.into(), SHARED.into()],
            own: vec![OWN.into(), SECOND.into()],
            account: ACCOUNT.into(),
            ..Phone::default()
        }
    }

    pub fn add(&mut self, vault: &str, category: &str, title: &str, pieces: Vec<Piece>) -> Key {
        self.last += 1;
        self.clock += 1;
        let key = Key::new(vault, &format!("item{}", self.last)).unwrap();
        let item = Item {
            key: key.clone(),
            version: 1,
            made: time(self.clock),
            changed: time(self.clock),
            is_archived: false,
            is_favorite: false,
            is_from_app: false,
            vault: vault.into(),
            category: category.into(),
            title: title.into(),
            websites: Vec::new(),
            tags: Vec::new(),
            pieces,
            earlier: Vec::new(),
            files: Vec::new(),
        };
        let thing = Thing {
            item,
            is_deleted: false,
            passkey: None,
            history: Vec::new(),
        };
        self.things.insert(key.clone(), thing);
        key
    }

    pub fn login(&mut self, title: &str, site: &str, user: &str, password: &str) -> Key {
        let pieces = vec![
            piece("username", Sort::User, user),
            piece("password", Sort::Password, password),
            piece("notesPlain", Sort::Note, ""),
        ];
        let key = self.add(OWN, "LOGIN", title, pieces);
        self.things.get_mut(&key).unwrap().item.websites = vec![site.into()];
        key
    }

    pub fn change(&mut self, key: &Key, how: impl FnOnce(&mut Thing)) {
        self.clock += 1;
        let thing = self.things.get_mut(key).unwrap();
        thing.history.push(thing.item.clone());
        let password = value(&thing.item, "password").to_owned();
        how(thing);
        thing.item.version += 1;
        thing.item.changed = time(self.clock);
        if value(&thing.item, "password") != password && !password.is_empty() {
            thing.item.earlier.insert(0, Secret::new(password));
        }
    }

    pub fn set(&mut self, key: &Key, id: &str, text: &str) {
        self.change(key, |thing| set(&mut thing.item, id, text));
    }

    pub fn archive(&mut self, key: &Key, yes: bool) {
        self.change(key, |thing| thing.item.is_archived = yes);
    }

    pub fn delete(&mut self, key: &Key, yes: bool) {
        self.change(key, |thing| thing.is_deleted = yes);
    }

    pub fn move_to(&mut self, key: &Key, vault: &str) -> Key {
        let old = self.things[key].clone();
        self.delete(key, true);
        let new = self.add(vault, &old.item.category, &old.item.title, Vec::new());
        let thing = self.things.get_mut(&new).unwrap();
        thing.passkey = old.passkey;
        thing.item = Item {
            key: new.clone(),
            version: 1,
            vault: vault.into(),
            changed: thing.item.changed,
            ..old.item
        };
        new
    }

    /// **Duplicate** in the app: everything but the number is the same.
    pub fn copy(&mut self, key: &Key) -> Key {
        let old = self.things[key].clone();
        let new = self.add(key.vault(), &old.item.category, &old.item.title, Vec::new());
        let thing = self.things.get_mut(&new).unwrap();
        let (made, changed) = (thing.item.made, thing.item.changed);
        thing.item = Item {
            key: new.clone(),
            version: 1,
            made,
            changed,
            ..old.item
        };
        new
    }

    pub fn password(&self, key: &Key) -> &str {
        value(&self.things[key].item, "password")
    }

    pub fn item(&self, key: &Key) -> &Item {
        &self.things[key].item
    }

    /// Those that somebody sees in the app.
    pub fn there(&self) -> impl Iterator<Item = &Thing> {
        self.things
            .values()
            .filter(|thing| !thing.is_deleted && !thing.item.is_archived)
    }

    pub fn has_vault(&self, key: &Key) -> bool {
        self.vaults.iter().any(|vault| vault == key.vault())
    }

    fn through<T>(&mut self, how: impl FnOnce(&mut dyn Between, &mut Phone) -> T) -> Option<T> {
        let mut between = self.between.take()?;
        let done = how(&mut *between, self);
        self.between = Some(between);
        Some(done)
    }

    pub fn asks(&mut self) -> Result<(), Trouble> {
        self.requests += 1;
        match &mut self.fails {
            Some((0, _)) => Err(self.fails.take().unwrap().1),
            Some((left, _)) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    pub fn whole_list(&self) -> List {
        let there = self.things.values();
        let there = there.filter(|thing| !thing.is_deleted && self.has_vault(&thing.item.key));
        List {
            account: self.account.clone(),
            own: self
                .own
                .iter()
                .filter(|own| self.vaults.contains(own))
                .cloned()
                .collect(),
            lines: there
                .map(|thing| Line {
                    key: thing.item.key.clone(),
                    version: thing.item.version,
                    vault: thing.item.vault.clone(),
                    title: thing.item.title.clone(),
                    is_archived: thing.item.is_archived,
                    changed: None,
                    is_unsure: false,
                })
                .collect(),
            unread: Vec::new(),
        }
    }
}

pub fn value<'a>(item: &'a Item, id: &str) -> &'a str {
    let piece = item.pieces.iter().find(|piece| piece.id == id);
    let value = piece.and_then(|piece| piece.value.as_ref());
    value.map(Secret::reveal).unwrap_or_default()
}

fn set(item: &mut Item, id: &str, text: &str) {
    match item.pieces.iter_mut().find(|piece| piece.id == id) {
        Some(piece) => piece.value = Some(Secret::new(text)),
        None if id == "notesPlain" => item.pieces.push(piece(id, Sort::Note, text)),
        None => item.pieces.push(piece(id, Sort::Hidden, text)),
    }
}

impl There for Phone {
    fn list(&mut self) -> Result<List, Trouble> {
        self.asks()?;
        if let Some(done) = self.through(|between, phone| between.list(phone)) {
            return done;
        }
        Ok(self.old_list.take().unwrap_or_else(|| self.whole_list()))
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.asks()?;
        let hiccups = std::mem::take(&mut self.hiccups);
        if let Some(done) = self.through(|between, phone| between.get(phone, keys)) {
            let mut got = done?;
            for (key, got) in keys.iter().zip(&mut got) {
                if hiccups.contains(key) {
                    *got = Got::Not("try again".into());
                }
            }
            return Ok(got);
        }
        let get = |key: &Key| match self.things.get(key) {
            _ if hiccups.contains(key) => Got::Not("try again".into()),
            Some(thing) if !thing.is_deleted && self.has_vault(key) => {
                Got::Item(Box::new(thing.item.clone()))
            }
            _ => Got::Not("no such item".into()),
        };
        Ok(keys.iter().map(get).collect())
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.asks()?;
        if let Some(done) = self.through(|between, phone| between.check(phone, keys)) {
            return done;
        }
        let fate = |key: &Key| match self.things.get(key) {
            _ if !self.has_vault(key) => Fate::NoVault,
            Some(thing) if !thing.is_deleted => Fate::There,
            _ => Fate::Gone,
        };
        Ok(keys.iter().map(fate).collect())
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.asks()?;
        if let Some(then) = self.before_write.take() {
            then(self);
        }
        if let Some(done) = self.through(|between, phone| between.write(phone, write)) {
            return done;
        }
        if let Some((key, password)) = self.is_faster.take() {
            self.set(&key, "password", &password);
        }
        let key = match write {
            Write::Change { key, .. } | Write::Archive { key } => {
                let is_fixed = self.read_only.iter().any(|vault| vault == key.vault());
                let thing = self.things.get(key).filter(|thing| !thing.is_deleted);
                if is_fixed || thing.is_none() {
                    return Err(Trouble::NotAllowed);
                }
                key.clone()
            }
            Write::New { mark, item } => {
                let mut pieces = item.pieces.clone();
                pieces.push(piece(MARK, Sort::Text, mark.as_str()));
                for piece in &mut pieces {
                    piece.id = match piece.sort {
                        Sort::User => "username".into(),
                        Sort::Password => "password".into(),
                        Sort::Note => "notesPlain".into(),
                        _ => format!("id of {}", piece.label),
                    };
                }
                let key = self.add(OWN, "LOGIN", &item.title, pieces);
                let thing = self.things.get_mut(&key).unwrap();
                thing.item.websites = item.websites.clone();
                thing.item.tags = item.tags.clone();
                key
            }
        };
        if let Write::Change { fields, .. } = write {
            let (breaks_more, shouts, sleeps) = (self.breaks_more, self.shouts, self.sleeps);
            self.change(&key, |thing| {
                for put in fields {
                    let text = put.value.as_ref().map(Secret::reveal).unwrap_or_default();
                    match &put.at {
                        At::Title => thing.item.title = text.into(),
                        At::Website => {
                            thing
                                .item
                                .websites
                                .truncate(thing.item.websites.len().max(1));
                            match thing.item.websites.first_mut() {
                                Some(first) => *first = text.into(),
                                None => thing.item.websites.push(text.into()),
                            }
                        }
                        At::Tags => thing.item.tags = text.lines().map(Into::into).collect(),
                        At::Piece(id) if shouts && id == "notesPlain" => {
                            set(&mut thing.item, id, &text.to_uppercase());
                        }
                        At::Piece(id) if sleeps && id == "notesPlain" => {}
                        At::Piece(id) => set(&mut thing.item, id, text),
                        At::New(name) => {
                            let mut new = piece(&format!("id of {name}"), put.sort, text);
                            new.label = name.clone();
                            thing.item.pieces.push(new);
                        }
                    }
                }
                if breaks_more {
                    thing.item.files.clear();
                }
            });
        }
        if let Write::Archive { .. } = write {
            self.archive(&key, true);
        }
        self.writes.push(write.clone());
        match std::mem::take(&mut self.loses_answer) {
            true => Err(Trouble::NoNetwork),
            false => Ok(self.things[&key].item.clone()),
        }
    }
}

// ---- A computer ----

/// An entry and what it has in common with 1Password: a text and its version by name. The higher version counts.
#[derive(Debug, Clone)]
pub struct Own {
    pub entry: doma_vault::Entry,
    pub notes: BTreeMap<String, (u64, String)>,
    /// 30 days after it was deleted.
    pub is_erased: bool,
}

pub struct Pc {
    pub name: String,
    pub entries: BTreeMap<Id, Own>,
    pub known: Known,
    pub kept: Kept,
    /// Its clock is wrong by so many seconds.
    pub is_ahead: i64,
    /// After so many more steps, the power fails.
    pub dies: Option<usize>,
    /// Somebody types this right before the next step.
    pub types: Option<(Id, &'static str, String)>,
    /// What somebody has typed like that.
    pub typed: Vec<String>,
    /// So many steps have changed something.
    pub steps: usize,
    /// Somebody does this right before so many more steps.
    pub then: Option<(usize, Then<Pc>)>,
    /// It belongs to other computers and hasn't heard of them, until it [meets](meet) one.
    pub is_behind: bool,
    /// It can't read these.
    pub locked: BTreeSet<Id>,
    last: u32,
}

impl Pc {
    pub fn new(name: &str) -> Pc {
        Pc {
            name: name.into(),
            entries: BTreeMap::new(),
            known: Known {
                has_begun: true,
                ..Known::default()
            },
            kept: Kept::new(),
            is_ahead: 0,
            dies: None,
            types: None,
            typed: Vec::new(),
            steps: 0,
            then: None,
            is_behind: false,
            locked: BTreeSet::new(),
            last: 0,
        }
    }

    /// One that the owner has just set up beside the others.
    pub fn newcomer(name: &str) -> Pc {
        Pc {
            is_behind: true,
            ..Pc::new(name)
        }
    }

    fn now(&self, phone: &mut Phone) -> u64 {
        phone.clock += 1;
        time(phone.clock + self.is_ahead).as_millisecond() as u64
    }

    pub fn look(&mut self, phone: &mut Phone) -> Result<Outcome, Trouble> {
        let mut known = std::mem::take(&mut self.known);
        let mut kept = std::mem::take(&mut self.kept);
        let now = time(phone.clock + self.is_ahead);
        let done = look(self, phone, &mut known, &mut kept, now);
        (self.known, self.kept) = (known, kept);
        done
    }

    pub fn add(&mut self, phone: &mut Phone, kind: &Kind, fields: &[(&str, &str)]) -> Id {
        self.last += 1;
        let digits = Sha256::digest(format!("{} {}", self.name, self.last));
        let id = Id::parse(
            &digits[..16]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
        let id = id.unwrap();
        let at = Stamp {
            time: self.now(phone),
            by: self.name.clone(),
        };
        let mut entry = doma_vault::Entry::new(kind.as_str(), at.clone());
        for (name, text) in fields {
            entry.set(name, Some(text), at.clone());
        }
        let own = Own {
            entry,
            notes: BTreeMap::new(),
            is_erased: false,
        };
        self.entries.insert(id.clone(), own);
        id
    }

    pub fn login(
        &mut self,
        phone: &mut Phone,
        title: &str,
        site: &str,
        user: &str,
        password: &str,
    ) -> Id {
        let fields = [
            (field::TITLE, title),
            (field::WEBSITE, site),
            (field::USER, user),
            (field::PASSWORD, password),
        ];
        self.add(phone, &Kind::Login, &fields)
    }

    pub fn set(&mut self, phone: &mut Phone, id: &Id, name: &str, text: Option<&str>) {
        let now = self.now(phone);
        let own = self.entries.get_mut(id).unwrap();
        let at = own.entry.next(now, &self.name);
        own.entry.set(name, text, at);
    }

    pub fn delete(&mut self, phone: &mut Phone, id: &Id, yes: bool) {
        let now = self.now(phone);
        self.delete_at(id, yes, now);
    }

    /// As the service does it.
    fn delete_at(&mut self, id: &Id, yes: bool, now: u64) {
        let back = self.common(id).note_when_back().filter(|_| !yes);
        let own = self.entries.get_mut(id).unwrap();
        let at = own.entry.next(now, &self.name);
        if let Some((name, text)) = back {
            let last = own.notes.get(&name).map_or(0, |(version, _)| *version);
            own.notes.insert(name, (at.time.max(last + 1), text));
        }
        match yes {
            true => own.entry.delete(at),
            false => own.entry.bring_back(at),
        }
    }

    /// 30 days after it was deleted. What `doma_vault::Entry::erase` leaves is the origin and every note that isn't about a field.
    pub fn erase(&mut self, id: &Id) {
        let own = self.entries.get_mut(id).unwrap();
        let at = own.entry.deleted().unwrap().clone();
        let mut empty = doma_vault::Entry::new(&own.entry.kind, own.entry.made.clone());
        empty.delete(at);
        own.entry = empty;
        own.notes.retain(|name, _| !name.starts_with("common/"));
        own.is_erased = true;
    }

    /// Without a clock: something in the vault has changed by itself.
    pub fn delete_now(&mut self, id: &Id, yes: bool) {
        self.delete_at(id, yes, 0);
    }

    pub fn text(&self, id: &Id, name: &str) -> &str {
        self.entries[id].entry.get(name).unwrap_or_default()
    }

    /// Those that aren't deleted.
    pub fn there(&self) -> impl Iterator<Item = (&Id, &doma_vault::Entry)> {
        let entries = self.entries.iter().map(|(id, own)| (id, &own.entry));
        entries.filter(|(_, entry)| entry.deleted().is_none())
    }

    pub fn called(&self, title: &str) -> Vec<Id> {
        let there = self
            .there()
            .filter(|(_, entry)| entry.get(field::TITLE) == Some(title));
        there.map(|(id, _)| id.clone()).collect()
    }

    pub fn one(&self, title: &str) -> Id {
        let mut all = self.called(title);
        assert_eq!(all.len(), 1, "{title}");
        all.remove(0)
    }

    pub fn earlier(&self, id: &Id, name: &str) -> Vec<&str> {
        let earlier = self.entries[id].entry.earlier(name).iter();
        earlier.filter_map(|value| value.text.as_deref()).collect()
    }

    pub fn is_put_away(&self, id: &Id) -> bool {
        self.common(id).state == State::Archived
    }

    pub fn key(&self, id: &Id) -> Option<Key> {
        self.common(id).key().cloned()
    }

    fn common(&self, id: &Id) -> Common {
        let notes = self.entries[id].notes.iter();
        Common::read(notes.map(|(name, (_, text))| (name.as_str(), text.as_str())))
    }

    fn state(&self, id: &Id) -> u64 {
        let own = &self.entries[id];
        let mut hash = Sha256::new();
        for (name, values) in own.entry.fields() {
            hash.update(format!("{name}{:?}", values.first().map(|value| &value.at)));
        }
        hash.update(format!("{:?}", own.entry.deleted()));
        u64::from_be_bytes(hash.finalize()[..8].try_into().unwrap())
    }
}

fn clock(at: &Stamp) -> Timestamp {
    Timestamp::from_millisecond(at.time as i64).unwrap()
}

impl Here for Pc {
    fn is_behind(&mut self) -> bool {
        self.is_behind
    }

    fn locked(&mut self) -> Result<BTreeSet<Id>, Trouble> {
        Ok(self.locked.clone())
    }

    fn all(&mut self) -> Result<Vec<Short>, Trouble> {
        let short = |(id, own): (&Id, &Own)| {
            let entry = &own.entry;
            let common = self.common(id);
            let websites = entry
                .names()
                .filter(|name| name.starts_with(field::WEBSITE));
            Short {
                id: id.clone(),
                kind: Kind::parse(&entry.kind),
                title: entry.get(field::TITLE).unwrap_or_default().into(),
                from: entry.get(field::FROM).unwrap_or_default().into(),
                user: entry.get(field::USER).unwrap_or_default().into(),
                websites: websites
                    .filter_map(|name| Some(entry.get(name)?.into()))
                    .collect(),
                item: common.item,
                before: common.before,
                item_state: common.state,
                state: self.state(id),
                made: clock(&entry.made),
                is_own: entry.made.by == self.name,
                is_deleted: entry.deleted().is_some(),
                instead: Instead::of(entry.names()),
            }
        };
        Ok(self.entries.iter().map(short).collect())
    }

    fn entry(&mut self, id: &Id) -> Result<Option<Entry>, Trouble> {
        let Some(own) = self.entries.get(id) else {
            return Ok(None);
        };
        let fields = own.entry.fields().filter_map(|(name, values)| {
            let (now, earlier) = values.split_first()?;
            let earlier = earlier.iter().filter_map(|value| value.text.as_deref());
            let field = Field {
                text: now.text.as_deref().map(Secret::new),
                since: clock(&now.at),
                earlier: earlier.map(Secret::new).collect(),
                is_typed: ![Step::BY, "import"].contains(&now.at.by.as_str()),
                has_forgotten: own.entry.has_forgotten(name),
            };
            Some((name.to_owned(), field))
        });
        Ok(Some(Entry {
            id: id.clone(),
            kind: Kind::parse(&own.entry.kind),
            fields: fields.collect(),
            deleted: own.entry.deleted().map(clock),
            common: self.common(id),
            state: self.state(id),
        }))
    }

    fn apply(&mut self, step: Step) -> Result<Applied, Trouble> {
        match self.then.take() {
            Some((0, then)) => then(self),
            Some((left, then)) => self.then = Some((left - 1, then)),
            None => {}
        }
        if let Some((id, name, text)) = self.types.take() {
            let own = self.entries.get_mut(&id).unwrap();
            let at = own.entry.next(0, &self.name);
            own.entry.set(name, Some(&text), at);
            self.typed.push(text);
        }
        let is_there = self.entries.contains_key(&step.id);
        if step.was != is_there.then(|| self.state(&step.id)) {
            return Ok(Applied::Changed);
        }
        let is_deleted = is_there && self.entries[&step.id].entry.deleted().is_some();
        assert!(!is_deleted || step.brings_back || step.take.is_empty() && step.before.is_empty());
        if let Some(left) = &mut self.dies {
            if *left == 0 {
                self.dies = None;
                return Err(Trouble::Stopped);
            }
            *left -= 1;
        }
        let stamp = |last: Option<u64>| Stamp {
            time: step.stamp(last),
            by: Step::BY.into(),
        };
        let was = self.entries.get(&step.id).cloned();
        let mut own = match (&was, &step.new) {
            (Some(own), _) => own.clone(),
            (None, Some((kind, made))) => Own {
                entry: doma_vault::Entry::new(
                    kind.as_str(),
                    Stamp {
                        time: made.as_millisecond() as u64,
                        by: Step::BY.into(),
                    },
                ),
                notes: BTreeMap::new(),
                is_erased: false,
            },
            _ => return Err(Trouble::Stopped),
        };
        let deleted = own.entry.deleted().map(|at| at.time);
        if step.brings_back {
            own.entry.bring_back(stamp(deleted));
            own.is_erased = false;
        }
        for (name, text) in &step.take {
            let last = own.entry.since(name).map(|at| at.time).max(deleted);
            own.entry
                .set(name, text.as_ref().map(Secret::reveal), stamp(last));
        }
        // Behind the value that counts. A time that two values share is no harm: the name of the computer decides.
        let behind = |entry: &doma_vault::Entry, name: &str, by: u64| Stamp {
            time: entry.since(name).map_or(1, |at| at.time.saturating_sub(by)),
            by: Step::BY.into(),
        };
        let knows = |entry: &doma_vault::Entry, name: &str, text: &str| {
            let is_it = |value: &doma_vault::Value| value.text.as_deref() == Some(text);
            entry.get(name) == Some(text) || entry.earlier(name).iter().any(is_it)
        };
        for (name, text) in &step.before {
            if !knows(&own.entry, name, text.reveal()) {
                let at = behind(&own.entry, name, 1);
                own.entry.put(name, Some(text.reveal()), at);
            }
        }
        for (at, text) in step.older.iter().enumerate() {
            if own.entry.get(field::PASSWORD).is_some()
                && !knows(&own.entry, field::PASSWORD, text.reveal())
            {
                let at = behind(&own.entry, field::PASSWORD, 2 + at as u64);
                own.entry.put(field::PASSWORD, Some(text.reveal()), at);
            }
        }
        for (name, text) in &step.notes {
            let last = own.notes.get(name).map(|(version, _)| *version);
            own.notes
                .insert(name.clone(), (step.version(last), text.clone()));
        }
        if step.deletes {
            let newest = own.entry.next(step.stamp(None), Step::BY);
            own.entry.delete(newest);
        }
        let is_other = was.is_none_or(|was| was.entry != own.entry || was.notes != own.notes);
        self.steps += usize::from(is_other);
        self.entries.insert(step.id.clone(), own);
        Ok(Applied::Yes(self.state(&step.id)))
    }
}

/// Two entries with the same origin are one, as in `doma_vault`: the one with the smaller number gets everything, and the other is deleted. Such
/// as when one computer has seen an item move, and the other one has only seen where it is now.
fn become_one(entries: &mut BTreeMap<Id, Own>) {
    let there = |own: &Own| own.entry.deleted().is_none();
    let ids: Vec<Id> = entries.keys().cloned().collect();
    for (at, first) in ids.iter().enumerate() {
        for second in &ids[at + 1..] {
            let (one, two) = (&entries[first], &entries[second]);
            let from = |own: &Own| own.entry.get(field::FROM).map(str::to_owned);
            if !there(one) || !there(two) || from(one).is_none() || from(one) != from(two) {
                continue;
            }
            let two = two.clone();
            let one = entries.get_mut(first).unwrap();
            one.entry = one.entry.merge(&two.entry);
            // The checksums are for one entry only.
            let notes = two
                .notes
                .iter()
                .filter(|(name, _)| !name.starts_with("common/"));
            for (name, theirs) in notes {
                let mine = one
                    .notes
                    .entry(name.clone())
                    .or_insert_with(|| theirs.clone());
                *mine = mine.clone().max(theirs.clone());
            }
            let other = entries.get_mut(second).unwrap();
            let at = other.entry.next(0, "pc");
            other.entry.delete(at);
        }
    }
}

/// Both computers have looked at the repository. Says whether there was anything to send.
pub fn meet(one: &mut Pc, two: &mut Pc) -> bool {
    let mut both = one.entries.clone();
    for (id, theirs) in &two.entries {
        let Some(own) = both.get_mut(id) else {
            both.insert(id.clone(), theirs.clone());
            continue;
        };
        own.entry = own.entry.merge(&theirs.entry);
        for (name, theirs) in &theirs.notes {
            let mine = own
                .notes
                .entry(name.clone())
                .or_insert_with(|| theirs.clone());
            *mine = mine.clone().max(theirs.clone());
        }
        if own.entry.is_erased() {
            own.notes.retain(|name, _| !name.starts_with("common/"));
        }
    }
    become_one(&mut both);
    let same = |pc: &Pc| {
        pc.entries.len() == both.len()
            && pc
                .entries
                .iter()
                .all(|(id, own)| both[id].entry == own.entry && both[id].notes == own.notes)
    };
    let is_new = !same(one) || !same(two);
    one.entries.clone_from(&both);
    two.entries = both;
    (one.is_behind, two.is_behind) = (false, false);
    is_new
}
