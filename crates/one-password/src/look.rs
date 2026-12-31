//! One look at 1Password: what is new there comes here, and what is new here goes there. The service calls it whenever `when.rs` says so.
//!
//! **It can stop after every step,** because the network is gone, somebody has locked the screen or the power fails, and the next look goes
//! on. Nothing has to be remembered for that: every step makes one entry and one item the same, and what is the same already is left alone.
//!
//! What it never does:
//!
//! - **Delete something for good,** on either side. Deleted there is in **Deleted** here, and deleted here is in the archive there.
//! - **Take an error for an answer.** An item counts as gone only if the list came whole, its vault is still there, and 1Password says that
//!   there is no such item.
//! - **Change many things without a word.** See [`Many`].
//! - **Write what it hasn't just read,** and more than what was changed here.

use crate::merge::{Entry, Merged, always_stays, merge, merge_answer, only_these};
use crate::names::{State, Theirs, mark, note_of_item, note_of_state, origin_of_key};
use doma_keys::one_password::{
    ARCHIVED, AT_ONCE, BY, Draft, FAVORITE, Fate, Got, Item, Key, Line, List, Many, Piece, Preview,
    Stay, Trouble, Vault, Why, Write,
};
use doma_keys::{Id, Kind, Secret, field, host};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// An entry from the other computer goes to 1Password only after so long. That one is about to do it itself.
const OTHERS_AFTER: SignedDuration = SignedDuration::from_mins(10);
/// More deletions than this at once wait for a click.
const DELETIONS: usize = 10;
const PASSWORDS: usize = 20;
/// So many items in a row that can't be written, and it isn't the item.
const FAILURES: usize = 3;
/// So often, an answer finds an entry that somebody has just changed.
const TRIES: usize = 5;

/// The entries of Doma Keys. The service has them.
pub trait Here {
    /// Every entry but the passwords of apps, also those that are deleted, and those whose content is gone after 30 days.
    fn all(&mut self) -> Result<Vec<Short>, Trouble>;
    /// `None` if there is none with this number.
    fn entry(&mut self, id: &Id) -> Result<Option<Entry>, Trouble>;
    /// Makes one entry the same as its item. **With one write:** all of it is on the disk afterwards, or nothing. Gives [`Short::state`] as it
    /// is then.
    ///
    /// **`None`, and nothing happens, if the entry isn't the one from [`Step::was`] any more.** Somebody has typed something while 1Password was
    /// asked, and the next look sees it.
    fn apply(&mut self, step: Step) -> Result<Option<u64>, Trouble>;
}

/// 1Password, by way of the program with the network. The answers are those of [`doma_keys::one_password::Said`].
pub trait There {
    fn list(&mut self) -> Result<List, Trouble>;
    /// In the same order, and at most [`AT_ONCE`].
    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble>;
    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble>;
    /// The item as it is afterwards. [`Trouble::NotAllowed`] if this one can't be written, now or later.
    fn write(&mut self, write: &Write) -> Result<Item, Trouble>;
}

/// An entry without its secrets.
#[derive(Debug, Clone)]
pub struct Short {
    pub id: Id,
    pub kind: Kind,
    /// [`field::FROM`]
    pub from: String,
    pub user: String,
    pub websites: Vec<String>,
    /// From [`crate::Common`].
    pub item: Option<(String, Key)>,
    pub item_state: State,
    /// Another number as soon as any field has another value, or it is deleted or brought back. Such as a checksum of all their times.
    pub state: u64,
    pub made: Timestamp,
    /// On this computer.
    pub is_own: bool,
    pub is_deleted: bool,
}

/// What an entry gets. **Everything in it has the same time on every computer,** so two of them that look at the same change don't send each
/// other anything: [`Step::stamp`].
#[derive(Debug)]
pub struct Step {
    pub id: Id,
    /// [`Short::state`] of the entry for which this was worked out. `None`: there was none with this number.
    pub was: Option<u64>,
    /// There is none with this number yet: its kind, and when the item was made.
    pub new: Option<(Kind, Timestamp)>,
    /// The time of the item.
    pub at: Timestamp,
    /// `None` takes a field away.
    pub take: Vec<(String, Option<Secret>)>,
    /// These come right behind the value that counts, unless they are there already.
    pub before: Vec<(String, Secret)>,
    /// Older passwords without a time, the newest first. They come behind everything else.
    pub older: Vec<Secret>,
    /// Texts for [`crate::Common::read`], each with the version [`Step::version`].
    pub notes: Vec<(String, String)>,
    /// Into **Deleted**.
    pub deletes: bool,
    /// Out of it.
    pub brings_back: bool,
    /// For [`doma_keys::About::HadAnother`].
    pub had_another: bool,
}

impl Step {
    fn new(id: &Id, was: Option<u64>, at: Timestamp) -> Step {
        Step {
            id: id.clone(),
            was,
            new: None,
            at,
            take: Vec::new(),
            before: Vec::new(),
            older: Vec::new(),
            notes: Vec::new(),
            deletes: false,
            brings_back: false,
            had_another: false,
        }
    }

    /// Who has set the values: [`BY`].
    pub const BY: &str = BY;

    /// The time of a new value, in milliseconds: that of the item, or one later than what it replaces. `last` is the newest time of this field,
    /// and with [`Step::brings_back`] at least that of the deletion.
    pub fn stamp(&self, last: Option<u64>) -> u64 {
        self.millisecond()
            .max(last.map_or(0, |last| last.saturating_add(1)))
    }

    /// The version of a note, which has to be higher than the one that is there.
    pub fn version(&self, last: Option<u64>) -> u64 {
        self.stamp(last)
    }

    fn millisecond(&self) -> u64 {
        u64::try_from(self.at.as_millisecond()).unwrap_or(1)
    }

    fn is_empty(&self) -> bool {
        self.new.is_none()
            && self.take.is_empty()
            && self.before.is_empty()
            && self.notes.is_empty()
            && !self.deletes
            && !self.brings_back
    }
}

/// What this computer remembers about 1Password. It is sealed for this computer. **Losing it loses nothing:** the next look reads everything
/// once more. **Only add fields.**
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Known {
    pub account: String,
    /// The owner has seen [`Preview`] and has said yes. Before that, nothing changes on either side.
    pub has_begun: bool,
    /// Vaults that stay away.
    pub left_out: BTreeSet<String>,
    /// The names of all vaults that there are or were. They are tags here, and never go there as one.
    pub vaults: BTreeSet<String>,
    /// Which version of an item is here.
    pub items: BTreeMap<Key, u64>,
    /// These can't be read, in this version.
    pub unreadable: BTreeMap<Key, u64>,
    /// Only for what comes from the app of 1Password, see [`Line::changed`].
    pub seen: BTreeMap<Key, Seen>,
    /// [`Short::state`] when there was nothing left to do for this entry.
    pub settled: BTreeMap<Id, u64>,
    /// Why something isn't the same.
    pub stays: BTreeMap<Id, Vec<Why>>,
    /// Values that went there and came back as something else, as their checksums by entry and field.
    pub not_taken: BTreeMap<Id, BTreeMap<String, String>>,
    /// One change has gone there, and it was right.
    pub has_written: bool,
    /// See [`Trouble::ChangedMore`]. [`doma_keys::one_password::Wish::GoOn`] takes it away.
    pub is_stopped: bool,
    /// The owner has seen [`Many`], and these are right.
    pub agreed: BTreeSet<Id>,
}

/// What the app of 1Password said about an item when it was read last, and which version that was. The app says when an item has changed, and
/// the version only to whoever reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Seen {
    changed: Timestamp,
    is_archived: bool,
    /// 0 for one that can't be read.
    version: u64,
}

impl Known {
    /// The owner lets Doma change more at 1Password than before. So what had to be changed there by hand is tried once more.
    pub fn tries_again(&mut self) {
        let settled = &mut self.settled;
        self.stays.retain(|id, stays| {
            let is_over = stays.contains(&Why::ChangeThere);
            if is_over {
                settled.remove(id);
            }
            !is_over
        });
    }

    /// The version of an item for which the list has none: the one from the last time, if nothing has happened to it since. Otherwise it stays 0,
    /// and the item is read.
    fn dates(&mut self, line: &mut Line) {
        let Some(changed) = line.changed.filter(|_| line.version == 0) else {
            return;
        };
        let seen = self.seen.get(&line.key).filter(|_| !line.is_unsure);
        match seen.filter(|seen| (seen.changed, seen.is_archived) == (changed, line.is_archived)) {
            Some(seen) => line.version = seen.version,
            None => drop(self.unreadable.remove(&line.key)),
        }
    }

    fn has_read(&mut self, line: Option<&Line>, version: u64) {
        if let Some(line) = line
            && let Some(changed) = line.changed
        {
            let seen = Seen {
                changed,
                is_archived: line.is_archived,
                version,
            };
            self.seen.insert(line.key.clone(), seen);
        }
    }
}

/// Items that were read and haven't come here yet: the owner hasn't said yes, or 1Password wanted a break in the middle. Only in memory.
pub type Kept = BTreeMap<Key, Item>;

/// What a look came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// So many items are the same as their entry now.
    pub same: usize,
    /// So many entries have come or changed.
    pub came: usize,
    /// So many have gone there.
    pub went: usize,
    /// So many are still on their way there.
    pub waits: usize,
    pub vaults: Vec<Vault>,
    pub stays: Vec<Stay>,
    /// Before the owner has said yes.
    pub first: Option<Preview>,
    /// These wait for the owner, and everything else is done.
    pub asks: Many,
    /// It has stopped here. What came before that is done.
    pub trouble: Option<Trouble>,
}

/// The number of the entry for an item. **Two computers that see the same new item make the same entry,** and nobody ever has to find out
/// that two of them are one. It says nothing to anybody who doesn't know the numbers of the account.
pub fn id_for(account: &str, key: &Key) -> Id {
    let text = format!("os.doma keys, entry for an item of 1password, 1\n{account}/{key}");
    let digits = hex::encode(&Sha256::digest(text)[..16]);
    Id::parse(&digits).expect("16 bytes are the number of an entry")
}

/// What there is to do for one entry and its item.
struct Work {
    id: Id,
    item: Item,
    entry: Entry,
    is_new: bool,
    merged: Merged,
    does: Does,
    /// Somebody has changed the item at the same moment as Doma. What they typed is only in its history.
    was_disturbed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    /// Both are there.
    Merges,
    /// It is deleted here and there again there.
    BringsBack,
    /// It is deleted here, and still there.
    Archives,
    /// It is put away on both sides.
    Rests,
}

/// See [above](self). `now` is only for how old an entry of the other computer is.
pub fn look(
    here: &mut dyn Here,
    there: &mut dyn There,
    known: &mut Known,
    kept: &mut Kept,
    now: Timestamp,
) -> Result<Outcome, Trouble> {
    let mut list = there.list()?;
    if !known.account.is_empty() && known.account != list.account {
        return Err(Trouble::AnotherAccount);
    }
    known.account.clone_from(&list.account);
    list.lines.iter_mut().for_each(|line| known.dates(line));
    known
        .vaults
        .extend(list.lines.iter().map(|line| line.vault.clone()));
    let mut look = Look {
        outcome: Outcome {
            vaults: vaults(&list, &known.left_out),
            ..Outcome::default()
        },
        account: list.account,
        here,
        there,
        known,
        kept,
        unread: list.unread.into_iter().collect(),
        read: BTreeSet::new(),
        now,
    };
    let lines = list.lines.into_iter();
    let lines: BTreeMap<Key, Line> = lines
        .filter(|line| !look.known.left_out.contains(line.key.vault()))
        .map(|line| (line.key.clone(), line))
        .collect();
    look.all(&lines)?;
    Ok(look.outcome)
}

fn vaults(list: &List, left_out: &BTreeSet<String>) -> Vec<Vault> {
    let mut vaults: BTreeMap<&str, Vault> = BTreeMap::new();
    for line in &list.lines {
        let vault = vaults.entry(line.key.vault()).or_insert_with(|| Vault {
            id: line.key.vault().into(),
            name: line.vault.clone(),
            items: 0,
            is_left_out: left_out.contains(line.key.vault()),
        });
        vault.items += 1;
    }
    vaults.into_values().collect()
}

struct Look<'a> {
    account: String,
    here: &'a mut dyn Here,
    there: &'a mut dyn There,
    known: &'a mut Known,
    kept: &'a mut Kept,
    /// Vaults that nobody could list. Nobody knows anything about what is in there.
    unread: BTreeSet<String>,
    /// Read in this look, and not before.
    read: BTreeSet<Key>,
    now: Timestamp,
    outcome: Outcome,
}

impl Look<'_> {
    fn all(&mut self, lines: &BTreeMap<Key, Line>) -> Result<(), Trouble> {
        let entries = self.here.all()?;
        let mut linked = self.linked(&entries, lines);
        let is_here = |id: &Id| {
            entries
                .iter()
                .any(|entry| entry.id == *id && !entry.is_deleted)
        };
        if lines.is_empty() && linked.values().any(is_here) {
            return Err(Trouble::Empty);
        }
        // An older answer than one from before. Somebody in between has kept it.
        let is_old = |known: &Known, line: &Line| {
            let last = known.items.get(&line.key);
            line.version != 0 && last.is_some_and(|last| *last > line.version)
        };
        let is_unsettled = |known: &Known, line: &Line| {
            let own = linked.get(&line.key);
            let own = own.and_then(|id| entries.iter().find(|entry| entry.id == *id));
            own.is_none_or(|own| known.settled.get(&own.id) != Some(&own.state))
        };
        self.kept.retain(|key, item| {
            lines
                .get(key)
                .is_some_and(|line| line.version == item.version)
        });
        let wanted: BTreeSet<Key> = lines
            .values()
            .filter(|line| !is_old(self.known, line))
            .filter(|line| {
                let is_new = self.known.items.get(&line.key) != Some(&line.version);
                let is_unreadable = self.known.unreadable.get(&line.key) == Some(&line.version);
                !is_unreadable && (is_new || is_unsettled(self.known, line))
            })
            .map(|line| line.key.clone())
            .collect();
        let trouble = self.read(&wanted, lines);
        if let Some(trouble) = &trouble
            && !self.known.has_begun
        {
            // The owner wants to see all of it first. What has come so far is kept.
            return Err(trouble.clone());
        }

        let gone = linked
            .iter()
            .filter(|(key, _)| !lines.contains_key(*key) && !self.unread.contains(key.vault()));
        let mut gone: Vec<(Key, Id)> = gone.map(|(key, id)| (key.clone(), id.clone())).collect();
        self.link(&entries, &mut linked, &mut gone)?;
        let mut work = Vec::new();
        for (key, id) in &linked {
            if wanted.contains(key)
                && let Some(item) = self.kept.get(key).cloned()
                && let Some(one) = self.work(id, item)?
            {
                work.push(one);
            }
        }
        if !self.known.has_begun {
            self.outcome.first = Some(preview(&work, &self.up(&entries, &linked, lines)));
            return Ok(());
        }

        // ---- What comes here ----
        let total = linked.len();
        let mut trouble = trouble;
        let gone = match trouble.is_none() && !gone.is_empty() {
            true => self.gone(&gone, total).unwrap_or_else(|why| {
                // What is new still comes.
                trouble = Some(why);
                Vec::new()
            }),
            false => Vec::new(),
        };
        self.rests(&entries, &linked, lines)?;
        self.holds_back(&mut work, total);
        let mut left = Vec::new();
        for one in work {
            left.extend(self.comes(one)?);
        }
        let mut again = Vec::new();
        for id in gone {
            // Two computers have seen the same item before and after a move, each only once. Another one of the same is still there.
            let own = entries.iter().find(|entry| entry.id == id);
            let is_twice = entries.iter().any(|entry| {
                let mut own_items = linked.iter().filter(|(_, own)| **own == entry.id);
                let is_there = own_items.any(|(key, _)| lines.contains_key(key));
                is_there && !entry.is_deleted && own.is_some_and(|own| is_same_login(own, entry))
            });
            again.extend(self.goes(&id, is_twice)?);
        }

        // ---- What goes there ----
        self.outcome.waits = left.len();
        if let Some(trouble) = trouble {
            self.outcome.trouble = Some(trouble);
        } else if self.known.is_stopped {
            self.outcome.trouble = Some(Trouble::ChangedMore);
        } else {
            let new = self.up(&entries, &linked, lines);
            self.outcome.waits += new.len() + again.len();
            self.sends(left, again.into_iter().chain(new))?;
        }
        if self.outcome.asks.is_empty() && self.outcome.trouble.is_none() {
            self.known.agreed.clear();
        }
        self.finish(lines, &linked, &entries);
        Ok(())
    }

    /// Which entry belongs to which item, as far as somebody has written it down.
    fn linked(&self, entries: &[Short], lines: &BTreeMap<Key, Line>) -> BTreeMap<Key, Id> {
        let mut linked: BTreeMap<Key, (bool, &Id)> = BTreeMap::new();
        for entry in entries {
            let Some(key) = self.key_of(entry, lines) else {
                continue;
            };
            if self.known.left_out.contains(key.vault()) {
                continue;
            }
            // Two computers have made one each, and soon they are one. The other rule for that takes the smaller number, too.
            let new = (entry.is_deleted, &entry.id);
            let old = linked.entry(key.clone()).or_insert(new);
            *old = new.min(*old);
        }
        let linked = linked.into_iter();
        linked.map(|(key, (_, id))| (key, id.clone())).collect()
    }

    /// The item of an entry. None if it was in another account, or if everybody knows already that it is gone. **One that comes back from
    /// Recently Deleted has its number from before.**
    fn key_of<'b>(&self, entry: &'b Short, lines: &BTreeMap<Key, Line>) -> Option<&'b Key> {
        let (account, key) = entry.item.as_ref()?;
        let is_there = entry.item_state != State::Gone || lines.contains_key(key);
        (*account == self.account && is_there).then_some(key)
    }

    /// Reads these into [`Look::kept`]. Afterwards, everything that came before the trouble is there.
    fn read(&mut self, wanted: &BTreeSet<Key>, lines: &BTreeMap<Key, Line>) -> Option<Trouble> {
        let new = wanted.iter().filter(|key| !self.kept.contains_key(*key));
        let new: Vec<Key> = new.cloned().collect();
        for some in new.chunks(AT_ONCE) {
            let got = match self.there.get(some) {
                Ok(got) if got.len() == some.len() => got,
                Ok(_) => return Some(Trouble::Other("1Password left something out.".into())),
                Err(why) => return Some(why),
            };
            for (key, got) in some.iter().zip(got) {
                match got {
                    // It may have changed since the list. The next look reads it again then, and that is no harm.
                    Got::Item(item) if item.key == *key => {
                        self.known.has_read(lines.get(key), item.version);
                        self.read.insert(key.clone());
                        self.kept.insert(key.clone(), *item);
                    }
                    _ => {
                        let version = lines.get(key).map_or(0, |line| line.version);
                        self.known.has_read(lines.get(key), version);
                        self.known.unreadable.insert(key.clone(), version);
                    }
                }
            }
        }
        None
    }

    /// Finds the entry of each item that has none yet. **By a title alone, never.** Two items never get the same one, however equal they are.
    fn link(
        &mut self,
        entries: &[Short],
        linked: &mut BTreeMap<Key, Id>,
        gone: &mut Vec<(Key, Id)>,
    ) -> Result<(), Trouble> {
        let mut new: Vec<Item> = self
            .kept
            .values()
            .filter(|item| !linked.contains_key(&item.key))
            .cloned()
            .collect();

        // Doma has made it out of this entry, and nobody has heard that it arrived. Or the other computer has, and the entry is still on
        // its way: then it gets the same number here.
        new.retain(|item| {
            let Some(id) = mark(item) else { return true };
            let own = entries.iter().find(|entry| entry.id == id);
            let kind = crate::names::kind(&item.category).0;
            // Somebody has made a copy of the item, or has typed a number.
            let is_taken = linked
                .iter()
                .any(|(key, own)| *own == id && !gone.iter().any(|(gone, _)| gone == key));
            if is_taken || own.is_some_and(|own| own.kind != kind) {
                return true;
            }
            // Its item before was deleted, and then this one was made.
            linked.retain(|_, own| *own != id);
            gone.retain(|(_, own)| *own != id);
            linked.insert(item.key.clone(), id);
            false
        });

        // It has moved to another vault and has another number there.
        for is_sure in [true, false] {
            for at in (0..gone.len()).rev() {
                let (_, id) = &gone[at];
                let Some(entry) = self.here.entry(id)? else {
                    continue;
                };
                let mut fits = new
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| entry.has_become(item, is_sure));
                let first = fits.next().map(|(at, _)| at);
                // Two that are only alike could each be the one.
                let is_alone = is_sure || fits.next().is_none();
                if let Some(at_new) = first.filter(|_| is_alone) {
                    let item = new.remove(at_new);
                    linked.insert(item.key.clone(), id.clone());
                    let (old, _) = gone.remove(at);
                    linked.remove(&old);
                }
            }
        }

        // From a file, or the same key.
        let free = entries.iter().filter(|entry| {
            let is_other = entry
                .item
                .as_ref()
                .is_some_and(|(account, _)| *account == self.account);
            !is_other && !linked.values().any(|id| *id == entry.id)
        });
        let mut free: Vec<&Short> = free.collect();
        let mut rest = Vec::new();
        for item in new {
            let key = item
                .pieces
                .iter()
                .filter(|piece| piece.sort == doma_keys::one_password::Sort::PublicKey);
            let key = key
                .filter_map(|piece| origin_of_key(piece.value.as_ref()?.reveal()))
                .next();
            let origin = key.unwrap_or_else(|| item.key.origin());
            let kind = crate::names::kind(&item.category).0;
            let own = free
                .iter()
                .filter(|entry| entry.from == origin && entry.kind == kind);
            let own = own
                .min_by_key(|entry| (entry.is_deleted, &entry.id))
                .copied();
            match own {
                Some(own) => {
                    free.retain(|entry| entry.id != own.id);
                    linked.insert(item.key.clone(), own.id.clone());
                }
                None => rest.push(item),
            }
        }

        // The same login. With the same password first, and otherwise only if there is no doubt.
        let is_same_login = |entry: &Short, item: &Item, theirs: &Theirs| {
            let text = |name: &str| {
                let spot = theirs.fields.get(name).and_then(|spot| spot.text.as_ref());
                spot.map(Secret::reveal).unwrap_or_default()
            };
            let site = item
                .websites
                .first()
                .map(|site| host(site))
                .unwrap_or_default();
            let own = entry
                .websites
                .first()
                .map(|site| host(site))
                .unwrap_or_default();
            entry.kind == Kind::Login
                && theirs.kind == Kind::Login
                && !entry.is_deleted
                && !item.is_archived
                && !site.is_empty()
                && !entry.user.is_empty()
                && own.eq_ignore_ascii_case(site)
                && entry.user == text(field::USER)
        };
        let rest: Vec<(Item, Theirs)> = rest
            .into_iter()
            .map(|item| {
                let theirs = Theirs::of(&item, &Default::default());
                (item, theirs)
            })
            .collect();
        let mut unsure = Vec::new();
        for (item, theirs) in &rest {
            let password = theirs.fields.get(field::PASSWORD);
            let password = password.and_then(|spot| spot.text.as_ref());
            let mut own = None;
            for entry in free
                .iter()
                .filter(|entry| is_same_login(entry, item, theirs))
            {
                let there = self.here.entry(&entry.id)?;
                let same = there.is_some_and(|there| {
                    password
                        .is_some_and(|password| there.text(field::PASSWORD) == password.reveal())
                });
                if same && own.is_none() {
                    own = Some(entry.id.clone());
                }
            }
            match own {
                Some(own) => {
                    free.retain(|entry| entry.id != own);
                    linked.insert(item.key.clone(), own);
                }
                None => unsure.push((item, theirs)),
            }
        }
        for (item, theirs) in &unsure {
            let fits: Vec<&&Short> = free
                .iter()
                .filter(|entry| is_same_login(entry, item, theirs))
                .collect();
            let others = unsure.iter().filter(|(other, theirs)| {
                fits.iter().any(|entry| is_same_login(entry, other, theirs))
            });
            let id = match fits[..] {
                [one] if others.count() == 1 => one.id.clone(),
                _ => id_for(&self.account, &item.key),
            };
            linked.insert(item.key.clone(), id);
        }
        Ok(())
    }

    /// What there is to do for this one. `None` if its entry has just gone.
    fn work(&mut self, id: &Id, item: Item) -> Result<Option<Work>, Trouble> {
        let own = self.here.entry(id)?;
        let is_new = own.is_none();
        let kind = crate::names::kind(&item.category).0;
        let mut entry = own.unwrap_or_else(|| Entry::new(id.clone(), kind));
        let account = entry.common.item.as_ref().map(|(account, _)| account);
        if account.is_some_and(|account| *account != self.account) {
            // What it had in common with an item of another account says nothing.
            entry.common = Default::default();
        }
        let merged = self.merge(&entry, &item);
        let common = &entry.common;
        let does = match (entry.is_deleted, item.is_archived) {
            (false, _) => Does::Merges,
            (true, true) => Does::Rests,
            // Somebody has brought it back there, or it has another password there since it was deleted here.
            (true, false) if common.state != State::There => Does::BringsBack,
            (true, false) if !common.fields.is_empty() && merged.takes_something_important() => {
                Does::BringsBack
            }
            (true, false) => Does::Archives,
        };
        Ok(Some(Work {
            id: id.clone(),
            item,
            entry,
            is_new,
            merged,
            does,
            was_disturbed: false,
        }))
    }

    fn merge(&self, entry: &Entry, item: &Item) -> Merged {
        let mut merged = merge(entry, item, &self.known.vaults);
        if let Some(not_taken) = self.known.not_taken.get(&entry.id) {
            merged.without_those(not_taken);
        }
        merged
    }

    fn merge_answer(
        &mut self,
        entry: &Entry,
        before: Option<&Item>,
        after: &Item,
        sent: &[(String, String)],
    ) -> Merged {
        let (merged, not_taken) = merge_answer(entry, before, after, sent, &self.known.vaults);
        if !not_taken.is_empty() {
            let known = self.known.not_taken.entry(entry.id.clone()).or_default();
            known.extend(not_taken);
        }
        merged
    }

    /// Whether so many at once need a click. `agreed` has those for which there was one.
    fn is_many(&self, ids: &[Id], most: usize, total: usize, a_tenth: bool) -> bool {
        let new = ids
            .iter()
            .filter(|id| !self.known.agreed.contains(*id))
            .count();
        new > most || a_tenth && new >= 3 && new * 10 > total
    }

    /// Takes out what waits for the owner. **What is new still comes.**
    fn holds_back(&mut self, work: &mut Vec<Work>, total: usize) {
        let of = |what: &dyn Fn(&Work) -> bool| -> Vec<Id> {
            let some = work.iter().filter(|one| what(one));
            some.map(|one| one.id.clone()).collect()
        };
        let has_had = |one: &Work| one.entry.common.fields.contains_key(field::PASSWORD);
        let merges = |one: &Work| one.does == Does::Merges && has_had(one);
        let comes = of(&|one| merges(one) && one.merged.takes(field::PASSWORD));
        let goes = of(&|one| merges(one) && one.merged.sends(field::PASSWORD));
        let archives = of(&|one| one.does == Does::Archives);
        let asks = &mut self.outcome.asks;
        let mut many = Many {
            deleted_there: std::mem::take(&mut asks.deleted_there),
            ..Many::default()
        };
        if self.is_many(&comes, PASSWORDS, total, false) {
            many.passwords_there = comes;
        }
        if self.is_many(&goes, PASSWORDS, total, false) {
            many.passwords_here = goes;
        }
        if self.is_many(&archives, DELETIONS, total, true) {
            many.deleted_here = archives;
        }
        work.retain(|one| !many.all().any(|id| *id == one.id));
        self.outcome.asks = many;
    }

    /// These aren't in the list any more. Which of them are really gone?
    fn gone(&mut self, missing: &[(Key, Id)], total: usize) -> Result<Vec<Id>, Trouble> {
        let mut open = Vec::new();
        for (key, id) in missing {
            let entry = self.here.entry(id)?;
            // Deleted on both sides, for good there.
            if entry.is_some_and(|entry| !entry.is_deleted) {
                open.push((key.clone(), id.clone()));
            }
        }
        let ids: Vec<Id> = open.iter().map(|(_, id)| id.clone()).collect();
        if self.is_many(&ids, DELETIONS, total, true) {
            self.outcome.asks.deleted_there = ids;
            return Ok(Vec::new());
        }
        let mut gone = Vec::new();
        for some in open.chunks(AT_ONCE) {
            let keys: Vec<Key> = some.iter().map(|(key, _)| key.clone()).collect();
            let fates = self.there.check(&keys)?;
            let some = some.iter().zip(fates);
            gone.extend(
                some.filter(|(_, fate)| *fate == Fate::Gone)
                    .map(|((_, id), _)| id.clone()),
            );
        }
        Ok(gone)
    }

    /// Makes this side the same. Gives it back if something has to go there.
    fn comes(&mut self, one: Work) -> Result<Option<Work>, Trouble> {
        let Work {
            id,
            item,
            entry,
            merged,
            does,
            is_new,
            was_disturbed,
        } = one;
        let mut step = Step::new(&id, (!is_new).then_some(entry.state), item.changed);
        let is_other_item = entry.common.key() != Some(&item.key);
        let mut notes = Vec::new();
        if is_other_item {
            notes.push(note_of_item(&self.account, &item.key));
        }
        match does {
            Does::Merges | Does::BringsBack => {
                if is_new {
                    let was = Theirs::of(&item, &entry.common).was;
                    step.new = Some((entry.kind.clone(), item.made));
                    if !was.is_empty() {
                        step.take.push((field::WAS.into(), Some(Secret::new(was))));
                    }
                }
                let from = entry.text(field::FROM);
                if from.is_empty() || from.starts_with("1password:") {
                    let key = merged
                        .take
                        .iter()
                        .find(|(name, _)| name == field::PUBLIC_KEY);
                    let key = key.and_then(|(_, key)| origin_of_key(key.as_ref()?.reveal()));
                    let origin = key.unwrap_or_else(|| item.key.origin());
                    if from != origin {
                        step.take
                            .push((field::FROM.into(), Some(Secret::new(origin))));
                    }
                }
                step.take.extend(merged.take.iter().cloned());
                step.before.extend(merged.before.iter().cloned());
                notes.extend(merged.notes.iter().cloned());
                step.brings_back = does == Does::BringsBack;
                // The first time, the owner has seen how many those are.
                let is_first = entry.common.item.is_none();
                step.had_another = !is_first && (merged.had_another || was_disturbed);
                if is_first || was_disturbed || merged.takes(field::PASSWORD) {
                    step.older = older(&entry, &item, &merged);
                }
            }
            Does::Rests if entry.common.state != State::Archived => {
                notes.push(note_of_state(State::Archived));
            }
            Does::Rests | Does::Archives => {}
        }
        step.notes = notes;
        let has_come = !step.take.is_empty() || step.brings_back;
        let mut entry = entry;
        if !step.is_empty() {
            match self.here.apply(step)? {
                Some(state) => entry.state = state,
                None => return Ok(None),
            }
        }
        self.outcome.came += usize::from(has_come);
        self.known.items.insert(item.key.clone(), item.version);
        self.known.unreadable.remove(&item.key);

        let mut stays = always_stays(&entry, &item);
        stays.extend(
            merged
                .stays
                .iter()
                .filter(|_| matches!(does, Does::Merges | Does::BringsBack))
                .cloned(),
        );
        let goes = match does {
            Does::Merges | Does::BringsBack => !merged.send.is_empty(),
            Does::Archives => true,
            _ => false,
        };
        self.stays(&id, stays);
        if goes {
            return Ok(Some(Work {
                id,
                item,
                entry,
                merged,
                does,
                is_new: false,
                was_disturbed,
            }));
        }
        self.kept.remove(&item.key);
        self.known.settled.insert(id, entry.state);
        Ok(None)
    }

    /// These are in the archive, and the app of 1Password shows nobody what is in there. So their entries only learn where they are.
    fn rests(
        &mut self,
        entries: &[Short],
        linked: &BTreeMap<Key, Id>,
        lines: &BTreeMap<Key, Line>,
    ) -> Result<(), Trouble> {
        for (key, id) in linked {
            let line = lines.get(key).filter(|line| line.is_archived);
            let line = line.filter(|_| self.known.unreadable.contains_key(key));
            let entry = entries.iter().find(|entry| entry.id == *id);
            let (Some(line), Some(entry)) = (line, entry) else {
                continue;
            };
            if entry.item_state == State::Archived {
                if !entry.is_deleted && self.known.settled.get(id) != Some(&entry.state) {
                    // Changed or brought back here since.
                    self.stays(id, vec![Why::Archived]);
                    self.known.settled.insert(id.clone(), entry.state);
                }
                continue;
            }
            let at = line.changed.unwrap_or(self.now);
            let mut step = Step::new(id, Some(entry.state), at);
            step.notes.push(note_of_state(State::Archived));
            if let Some(state) = self.here.apply(step)? {
                self.known.settled.insert(id.clone(), state);
                self.known.stays.remove(id);
            }
        }
        Ok(())
    }

    fn stays(&mut self, id: &Id, stays: Vec<Why>) {
        match stays.is_empty() {
            true => self.known.stays.remove(id),
            false => self.known.stays.insert(id.clone(), stays),
        };
    }

    /// Its item is gone. Gives it back if somebody has changed something here that counts more.
    fn goes(&mut self, id: &Id, is_twice: bool) -> Result<Option<Id>, Trouble> {
        let Some(entry) = self.here.entry(id)? else {
            return Ok(None);
        };
        // Only logins can go there again. Everything else is in **Deleted**, with what was changed.
        if entry.has_changed_something_important() && entry.kind == Kind::Login && !is_twice {
            return Ok(Some(id.clone()));
        }
        let mut step = Step::new(id, Some(entry.state), self.now);
        step.deletes = true;
        step.notes.push(note_of_state(State::Gone));
        let Some(state) = self.here.apply(step)? else {
            return Ok(None);
        };
        self.outcome.came += 1;
        if let Some(key) = entry.common.key() {
            self.known.items.remove(key);
        }
        self.known.stays.remove(id);
        self.known.settled.insert(id.clone(), state);
        Ok(None)
    }

    /// The logins that aren't there yet. SSH keys, tokens, projects and notes only live there if they came from there.
    fn up(
        &self,
        entries: &[Short],
        linked: &BTreeMap<Key, Id>,
        lines: &BTreeMap<Key, Line>,
    ) -> Vec<Id> {
        let is_linked = |id: &Id| linked.values().any(|own| own == id);
        let new = entries.iter().filter(|entry| {
            // Who has brought back one that was gone didn't leave it to anybody else.
            let is_back = entry.item_state == State::Gone;
            let is_ripe =
                entry.is_own || is_back || self.now.duration_since(entry.made) > OTHERS_AFTER;
            entry.kind == Kind::Login
                && !entry.is_deleted
                && self.key_of(entry, lines).is_none()
                && !is_linked(&entry.id)
                && (is_ripe || !self.known.has_begun)
        });
        new.map(|entry| entry.id.clone()).collect()
    }

    fn sends(&mut self, changed: Vec<Work>, new: impl Iterator<Item = Id>) -> Result<(), Trouble> {
        let mut failures = 0;
        let mut trouble = None;
        let changed = changed.into_iter().map(Sends::Changed);
        for one in changed.chain(new.map(Sends::New)) {
            let (id, state) = match &one {
                Sends::Changed(work) => (work.id.clone(), Some(work.entry.state)),
                Sends::New(id) => (id.clone(), None),
            };
            let sent = match one {
                Sends::Changed(work) => self.sends_it(work),
                Sends::New(id) => self.send_new(&id),
            };
            match sent {
                Ok(()) => {
                    failures = 0;
                    self.outcome.waits -= 1;
                }
                // Nothing was written, and it is still on its way.
                Err(Trouble::Faster) => failures = 0,
                Err(why @ (Trouble::NotAllowed | Trouble::ChangeThere)) => {
                    let mut stays = self.known.stays.remove(&id).unwrap_or_default();
                    stays.push(match why {
                        Trouble::ChangeThere => Why::ChangeThere,
                        _ => Why::NotAllowed,
                    });
                    self.stays(&id, stays);
                    self.known.settled.extend(state.map(|state| (id, state)));
                    self.outcome.waits -= 1;
                }
                Err(Trouble::Other(why)) if failures + 1 < FAILURES => {
                    failures += 1;
                    trouble = Some(Trouble::Other(why));
                }
                Err(why) => {
                    self.outcome.trouble = Some(why);
                    return Ok(());
                }
            }
        }
        self.outcome.trouble = trouble;
        Ok(())
    }

    /// If somebody has changed it at the same moment, it begins anew with what is there now. So what they typed comes here first.
    fn sends_it(&mut self, mut work: Work) -> Result<(), Trouble> {
        for _ in 1..TRIES {
            let (id, key) = (work.id.clone(), work.item.key.clone());
            match self.send(work) {
                Err(Trouble::Faster) => {}
                done => return done,
            }
            let item = self.item(&key)?;
            self.read.insert(key.clone());
            self.known.items.remove(&key);
            let next = self.work(&id, item)?;
            let next = next.map(|next| self.comes(next)).transpose()?;
            match next.flatten() {
                Some(next) => work = next,
                None => return Ok(()),
            }
        }
        self.send(work)
    }

    fn send(&mut self, work: Work) -> Result<(), Trouble> {
        let Work {
            id,
            mut item,
            entry,
            does,
            ..
        } = work;
        if does == Does::Archives {
            self.there.write(&Write::Archive {
                key: item.key.clone(),
            })?;
            let mut step = Step::new(&id, Some(entry.state), item.changed);
            step.notes.push(note_of_state(State::Archived));
            let state = self.here.apply(step)?;
            self.outcome.went += 1;
            // Its new version comes with the next list.
            self.kept.remove(&item.key);
            self.known.settled.extend(state.map(|state| (id, state)));
            return Ok(());
        }
        if !self.read.contains(&item.key) {
            item = self.item(&item.key)?;
        }
        let Some(entry) = self.here.entry(&id)? else {
            return Ok(());
        };
        let merged = self.merge(&entry, &item);
        if merged.send.is_empty() || entry.is_deleted {
            // Somebody else was faster. The next look sees it as it is.
            self.known.items.remove(&item.key);
            self.kept.remove(&item.key);
            return Ok(());
        }
        let write = Write::Change {
            key: item.key.clone(),
            fields: merged.send.clone(),
        };
        let after = self.there.write(&write)?;
        self.outcome.went += 1;
        self.kept.remove(&item.key);
        // One version more is this change. More than that is somebody at the same moment.
        let is_alone = after.version == item.version + 1;
        let after = match self.known.has_written {
            true => after,
            false => self.item(&item.key)?,
        };
        if is_alone && !only_these(&item, &after, &merged.send) {
            self.known.is_stopped = true;
            return Err(Trouble::ChangedMore);
        }
        self.known.has_written = true;
        self.takes_answer(&id, Some(&item), &after, &merged.sends, !is_alone)
    }

    /// The item as it is after a change of ours. That isn't something that has come. **Only this moment knows what was sent,** so if somebody types
    /// right now, it tries again.
    fn takes_answer(
        &mut self,
        id: &Id,
        before: Option<&Item>,
        after: &Item,
        sent: &[(String, String)],
        was_disturbed: bool,
    ) -> Result<(), Trouble> {
        let came = self.outcome.came;
        for _ in 0..TRIES {
            let Some(mut entry) = self.here.entry(id)? else {
                break;
            };
            if before.is_none() {
                // It begins anew with this item. What it had in common with one that is gone says nothing.
                entry.common = Default::default();
            }
            let merged = self.merge_answer(&entry, before, after, sent);
            self.comes(Work {
                id: id.clone(),
                item: after.clone(),
                entry,
                is_new: false,
                merged,
                does: Does::Merges,
                was_disturbed,
            })?;
            if self.known.items.get(&after.key) == Some(&after.version) {
                break;
            }
        }
        self.outcome.came = came;
        Ok(())
    }

    fn item(&mut self, key: &Key) -> Result<Item, Trouble> {
        match self.there.get(std::slice::from_ref(key))?.pop() {
            Some(Got::Item(item)) if item.key == *key => Ok(*item),
            _ => Err(Trouble::Other(
                "An item of 1Password can’t be read any more.".into(),
            )),
        }
    }

    fn send_new(&mut self, id: &Id) -> Result<(), Trouble> {
        let Some(entry) = self.here.entry(id)? else {
            return Ok(());
        };
        let write = Write::New {
            mark: id.clone(),
            item: draft(&entry, &self.known.vaults),
        };
        let item = self.there.write(&write)?;
        self.outcome.went += 1;
        self.takes_answer(id, None, &item, &entry.sums(), false)
    }

    fn finish(
        &mut self,
        lines: &BTreeMap<Key, Line>,
        linked: &BTreeMap<Key, Id>,
        entries: &[Short],
    ) {
        let is_there = |id: &Id| {
            entries.iter().any(|entry| entry.id == *id) || linked.values().any(|own| own == id)
        };
        let unread = std::mem::take(&mut self.unread);
        let stays = |key: &Key| lines.contains_key(key) || unread.contains(key.vault());
        self.known.items.retain(|key, _| stays(key));
        self.known.seen.retain(|key, _| stays(key));
        self.known
            .unreadable
            .retain(|key, _| lines.contains_key(key));
        self.known.settled.retain(|id, _| is_there(id));
        self.known.stays.retain(|id, _| is_there(id));
        self.known.not_taken.retain(|id, _| is_there(id));
        let same = linked
            .iter()
            .filter(|(key, _)| self.known.items.contains_key(*key));
        self.outcome.same = same.count();
        let title = |id: &Id| {
            let key = linked
                .iter()
                .find(|(_, own)| *own == id)
                .map(|(key, _)| key);
            let line = key.and_then(|key| lines.get(key));
            line.map(|line| line.title.clone()).unwrap_or_default()
        };
        let own = self.known.stays.iter().flat_map(|(id, stays)| {
            stays.iter().map(|why| Stay {
                id: Some(id.clone()),
                title: title(id),
                why: why.clone(),
            })
        });
        let unreadable = self.known.unreadable.keys().filter_map(|key| {
            let line = lines.get(key)?;
            // What is there already is in the archive for its entry, too.
            let is_known = line.is_archived && linked.contains_key(key);
            (!is_known).then(|| Stay {
                id: None,
                title: line.title.clone(),
                why: match line.is_archived {
                    true => Why::OnlyInArchive,
                    false => Why::Unreadable,
                },
            })
        });
        self.outcome.stays = own.chain(unreadable).collect();
    }
}

fn is_same_login(one: &Short, other: &Short) -> bool {
    let site = |entry: &Short| {
        let site = entry
            .websites
            .first()
            .map(|site| host(site))
            .unwrap_or_default();
        site.to_ascii_lowercase()
    };
    one.id != other.id
        && (&one.kind, &other.kind) == (&Kind::Login, &Kind::Login)
        && !site(one).is_empty()
        && site(one) == site(other)
        && one.user == other.user
}

#[allow(clippy::large_enum_variant)]
enum Sends {
    Changed(Work),
    New(Id),
}

/// Passwords from the history of the item that nobody here knows.
fn older(entry: &Entry, item: &Item, merged: &Merged) -> Vec<Secret> {
    let own = entry.fields.get(field::PASSWORD);
    let now = own.and_then(|own| own.text.as_ref());
    let is_known = |text: &Secret| {
        let earlier = own.iter().flat_map(|own| &own.earlier);
        earlier.chain(now).any(|own| own == text)
            || merged
                .take
                .iter()
                .any(|(_, new)| new.as_ref() == Some(text))
    };
    item.earlier
        .iter()
        .filter(|text| !is_known(text))
        .cloned()
        .collect()
}

/// An entry as a new item.
fn draft(entry: &Entry, vaults: &BTreeSet<String>) -> Draft {
    let shared = entry.shared();
    let lines = |name: &str| -> Vec<String> {
        let text = shared.get(name).and_then(|own| own.text.as_ref());
        let text = text.map(Secret::reveal).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    };
    let mut tags = lines(field::TAG);
    // Those that say how it was at 1Password before it was deleted there.
    tags.retain(|tag| {
        let own = [entry.common.vault.as_str(), ARCHIVED, FAVORITE];
        !own.contains(&tag.as_str()) && !vaults.contains(tag)
    });
    let others = shared.iter().filter(|(name, own)| {
        ![field::TITLE, field::WEBSITE, field::TAG].contains(&name.as_str())
            && own.text.as_ref().is_some_and(|text| !text.is_empty())
    });
    let pieces = others.map(|(name, own)| {
        let (at, sort) = crate::names::place_for(name);
        let label = match at {
            doma_keys::one_password::At::New(name) => name,
            _ => name.clone(),
        };
        Piece {
            id: String::new(),
            section: String::new(),
            label,
            sort,
            value: own.text.clone(),
        }
    });
    Draft {
        title: entry.text(field::TITLE).to_owned(),
        websites: lines(field::WEBSITE),
        tags,
        pieces: pieces.collect(),
    }
}

fn preview(work: &[Work], up: &[Id]) -> Preview {
    let mut first = Preview {
        go: up.len(),
        ..Preview::default()
    };
    for one in work {
        if one.does == Does::Archives {
            first.put_away += 1;
            continue;
        }
        let is_other = |(name, _): &(String, Option<Secret>)| {
            // Names and tags aren't worth a word, and what was missing isn't another one.
            doma_keys::is_secret(&one.entry.kind, name) && one.entry.fields.contains_key(name)
        };
        match one.is_new {
            true => first.come += 1,
            false if one.merged.take.iter().any(is_other) => first.different += 1,
            false => first.same += 1,
        }
    }
    first
}
