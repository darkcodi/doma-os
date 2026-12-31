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
//! - **Change many things without a word.** See [`Many`] and `look/many.rs`.
//! - **Write what it hasn't just read,** and more than what was changed here.
//! - **Give up because of one item.** That one waits, and everything else goes on.
//! - **Believe somebody who shares a vault.** See `look/link.rs`.

mod link;
mod many;

pub use link::id_for;
pub use many::Much;

use crate::merge::{
    Around, Entry, Merged, always_stays, is_mixed, merge, merge_answer, only_these,
};
use crate::names::{State, Theirs, note_of_before, note_of_item, note_of_state, origin_of_key};
use doma_keys::one_password::{
    ARCHIVED, AT_ONCE, BY, Draft, FAVORITE, Fate, Got, Item, Key, Line, List, Many, Piece, Preview,
    Stay, Trouble, Vault, Why, Write,
};
use doma_keys::{Id, Kind, Secret, field};
use jiff::{SignedDuration, Timestamp};
use link::Links;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// An entry from the other computer goes to 1Password only after so long. That one is about to do it itself.
const OTHERS_AFTER: SignedDuration = SignedDuration::from_mins(10);
/// Items that are older than this, or in the archive, wait if the other computers may know more about them. A login that somebody has just made
/// on the phone never does: another computer has hardly changed it already.
const OLD: SignedDuration = SignedDuration::from_hours(24);
/// When something that couldn't be read is tried again: with the next look, then after this time, and then so often.
const SOON: SignedDuration = SignedDuration::from_mins(10);
const LATER: SignedDuration = SignedDuration::from_mins(60);
/// An item is read again before a change if so many requests came after it. Each takes about a second.
const FRESH: usize = 2;
/// So many items in a row that can't be written, and it isn't the item.
const FAILURES: usize = 3;
/// So often, an answer finds an entry that somebody has just changed.
const TRIES: usize = 5;

/// The entries of Doma Keys. The service has them.
pub trait Here {
    /// Every entry but the passwords of apps, also those that are deleted, and those whose content is gone after 30 days.
    fn all(&mut self) -> Result<Vec<Short>, Trouble>;
    /// The numbers of entries that are there, and that this Doma can't read: a newer one has written them, or their file is damaged. **They
    /// belong into no other list,** and their items are left alone. Otherwise they would be made anew, and what only the newer one knows is gone.
    fn locked(&mut self) -> Result<BTreeSet<Id>, Trouble> {
        Ok(BTreeSet::new())
    }
    /// There are other computers with the same entries, and this one hasn't heard of them for an hour, or never. They can have the entry of an
    /// item with something newer in it that 1Password doesn't have, and this computer would make another one with the old value and a new time.
    fn is_behind(&mut self) -> bool {
        false
    }
    /// `None` if there is none with this number.
    fn entry(&mut self, id: &Id) -> Result<Option<Entry>, Trouble>;
    /// Makes one entry the same as its item. **With one write:** all of it is on the disk afterwards, or nothing. An error is about all of them,
    /// such as a full disk or a lock, and ends the look.
    fn apply(&mut self, step: Step) -> Result<Applied, Trouble>;
}

/// What came of a [`Step`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// It is on the disk, and this is [`Short::state`] now.
    Yes(u64),
    /// **Nothing has happened, because the entry isn't the one from [`Step::was`] any more.** Somebody has typed something while 1Password was
    /// asked, and the next look sees it.
    Changed,
    /// This one can't be kept, such as because it is too large. All others can. A sentence for the window.
    Refused(String),
}

impl Applied {
    fn state(self) -> Option<u64> {
        match self {
            Applied::Yes(state) => Some(state),
            _ => None,
        }
    }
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
    pub title: String,
    /// [`field::FROM`]
    pub from: String,
    pub user: String,
    pub websites: Vec<String>,
    /// From [`crate::Common`], and so are the next two.
    pub item: Option<(String, Key)>,
    pub before: BTreeSet<Key>,
    pub item_state: State,
    /// Another number as soon as any field has another value, or it is deleted or brought back. Such as a checksum of all their times.
    pub state: u64,
    pub made: Timestamp,
    /// On this computer.
    pub is_own: bool,
    pub is_deleted: bool,
    /// Only for a login.
    pub instead: Option<Instead>,
}

/// What a login has in place of a password, if a phone can do nothing with it. **Such a login doesn't go to 1Password.** It would be an item
/// with no more than a name in it, and the password that comes a moment later would be a change of it, which waits for the owner ([`Trouble::ChangeThere`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instead {
    /// [`field::NEW_PASSWORD`]: Doma has made it for a site, and nobody has said yet that the site took it.
    NewPassword,
    /// 1Password takes none from others.
    Passkey,
}

impl Instead {
    /// `names` are those of the fields with something in them.
    pub fn of<'a>(names: impl Iterator<Item = &'a str>) -> Option<Instead> {
        let names: BTreeSet<&str> = names.collect();
        match () {
            () if names.contains(field::PASSWORD) || names.contains(field::CODE) => None,
            () if names.contains(field::NEW_PASSWORD) => Some(Instead::NewPassword),
            () if names.iter().any(|name| name.starts_with(field::PASSKEY)) => {
                Some(Instead::Passkey)
            }
            () => None,
        }
    }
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
    /// `None` takes a field away. **An entry that is deleted gets nothing here without [`Step::brings_back`]:** a value that is newer than the
    /// deletion would bring it back.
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
    /// These can't be read, in this version, or the vault doesn't take them.
    pub unreadable: BTreeMap<Key, u64>,
    /// When it tries again with those.
    pub again: BTreeMap<Key, Again>,
    /// Only for what comes from the app of 1Password, see [`Line::changed`].
    pub seen: BTreeMap<Key, Seen>,
    /// 1Password has said that these are gone, and that waits for a click.
    pub gone: BTreeSet<Key>,
    /// These go into the archive because they were deleted here, and nobody has heard yet that they are there.
    pub archiving: BTreeSet<Id>,
    /// User name and password of these count as they are here. The phone has changed one of them in the same second.
    pub keeps_login: BTreeSet<Id>,
    /// What has happened in the last 24 hours without a click.
    pub lately: BTreeMap<Much, Vec<Timestamp>>,
    /// Whether nobody else can write to a vault, by its number.
    pub own: BTreeMap<String, bool>,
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

/// See [`Known::again`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Again {
    pub tries: u32,
    pub at: Timestamp,
    /// [`Why::Refused`], or it can't be read.
    #[serde(default)]
    pub why: Option<Why>,
}

impl Known {
    /// Somebody waits for something new: **Look now**, or a click into a field. So the next look tries everything again that couldn't be read.
    /// See [`crate::Reason::is_eager`].
    pub fn try_everything(&mut self) {
        for again in self.again.values_mut() {
            again.at = Timestamp::MIN;
        }
    }

    /// The owner lets Doma change more at 1Password than before. So what had to be changed there by hand is tried once more.
    pub fn tries_changes(&mut self) {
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
            None => {
                self.unreadable.remove(&line.key);
                self.again.remove(&line.key);
            }
        }
    }

    fn has_read(&mut self, line: &Line, version: u64) {
        if let Some(changed) = line.changed {
            let seen = Seen {
                changed,
                is_archived: line.is_archived,
                version,
            };
            self.seen.insert(line.key.clone(), seen);
        }
    }

    /// `version` and `is_archived` are those of the item.
    fn cant_have(
        &mut self,
        key: &Key,
        (version, is_archived): (u64, bool),
        why: Option<Why>,
        now: Timestamp,
    ) {
        let tries = self.again.get(key).map_or(0, |again| again.tries);
        // Nobody misses what is in the archive so soon.
        let wait = match (tries, is_archived) {
            (_, true) | (2.., _) => LATER,
            (0, _) => SignedDuration::ZERO,
            (1, _) => SOON,
        };
        let again = Again {
            tries: tries.saturating_add(1),
            at: now.saturating_add(wait).unwrap_or(now),
            why,
        };
        self.unreadable.insert(key.clone(), version);
        self.again.insert(key.clone(), again);
    }

    /// Another version is always another try.
    fn is_out_of_reach(&self, line: &Line, now: Timestamp) -> bool {
        let is_same = self.unreadable.get(&line.key) == Some(&line.version);
        let waits = |again: &Again| again.at > now && again.at.duration_since(now) <= LATER;
        is_same && self.again.get(&line.key).is_some_and(waits)
    }

    fn has(&mut self, item: &Item) {
        self.items.insert(item.key.clone(), item.version);
        self.unreadable.remove(&item.key);
        self.again.remove(&item.key);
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
    /// So many items don't come before this computer has heard from the other ones, see [`Here::is_behind`]. The service lets it look for the set
    /// in the repository then, and looks here again afterwards.
    pub holds: usize,
    pub vaults: Vec<Vault>,
    pub stays: Vec<Stay>,
    /// Before the owner has said yes.
    pub first: Option<Preview>,
    /// These wait for the owner, and everything else is done.
    pub asks: Many,
    /// It has stopped here. What came before that is done.
    pub trouble: Option<Trouble>,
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

/// See [above](self). `now` is only for how old something is, and when something is tried again.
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
        own: list.own.into_iter().collect(),
        unread: list.unread.into_iter().collect(),
        away: BTreeMap::new(),
        locked: BTreeSet::new(),
        read: BTreeMap::new(),
        requests: 0,
        now,
    };
    let lines = list.lines.into_iter();
    let (away, lines) = lines
        .map(|line| (line.key.clone(), line))
        .partition(|(key, _)| look.known.left_out.contains(key.vault()));
    look.away = away;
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
            is_own: list.own.iter().any(|own| own == line.key.vault()),
            is_left_out: left_out.contains(line.key.vault()),
            takes_new: false,
        });
        vault.items += 1;
    }
    // The built-in one has the number of the account. A service account sees one that isn't, and then only that.
    let is_only_one = vaults.len() == 1;
    let all = vaults.into_values();
    all.map(|vault| Vault {
        takes_new: vault.id == list.account || is_only_one,
        ..vault
    })
    .collect()
}

struct Look<'a> {
    account: String,
    here: &'a mut dyn Here,
    there: &'a mut dyn There,
    known: &'a mut Known,
    kept: &'a mut Kept,
    /// See [`List::own`].
    own: BTreeSet<String>,
    /// See [`List::unread`].
    unread: BTreeSet<String>,
    /// What is in the vaults that the owner has left out.
    away: BTreeMap<Key, Line>,
    /// See [`Here::locked`].
    locked: BTreeSet<Id>,
    /// Read in this look, and after how many requests.
    read: BTreeMap<Key, usize>,
    requests: usize,
    now: Timestamp,
    outcome: Outcome,
}

impl Look<'_> {
    fn all(&mut self, lines: &BTreeMap<Key, Line>) -> Result<(), Trouble> {
        let entries = self.here.all()?;
        self.locked = self.here.locked()?;
        let is_behind = self.here.is_behind();
        let mut links = self.links(&entries, lines);
        let short_of = |id: &Id| entries.iter().find(|entry| entry.id == *id);
        let is_here = |id: &Id| short_of(id).is_some_and(|entry| !entry.is_deleted);
        // Not even the built-in vault. If only the items are gone, 1Password is asked about each of them, as always.
        let is_empty = lines.is_empty() && self.away.is_empty() && self.own.is_empty();
        if is_empty && links.of.values().any(is_here) {
            return Err(Trouble::Empty);
        }
        let left_behind = self.left_behind(&entries, lines);
        // An older answer than one from before. Somebody in between has kept it.
        let is_old = |known: &Known, line: &Line| {
            let last = known.items.get(&line.key);
            line.version != 0 && last.is_some_and(|last| *last > line.version)
        };
        let is_unsettled = |known: &Known, line: &Line| {
            let own = links.of.get(&line.key).and_then(short_of);
            own.is_none_or(|own| known.settled.get(&own.id) != Some(&own.state))
        };
        self.kept.retain(|key, item| {
            lines
                .get(key)
                .is_some_and(|line| line.version == item.version)
        });
        // Its entry has to say whether others can write there.
        let is_other_vault = |line: &Line| {
            let was = self.known.own.get(line.key.vault());
            was != Some(&self.is_own(&line.key)) && !self.own.is_empty()
        };
        let wanted: BTreeSet<Key> = lines
            .values()
            .filter(|line| !is_old(self.known, line) && !left_behind.contains(&line.key))
            .filter(|line| {
                let is_new = self.known.items.get(&line.key) != Some(&line.version);
                let is_wanted = is_new || is_unsettled(self.known, line) || is_other_vault(line);
                is_wanted && !self.known.is_out_of_reach(line, self.now)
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

        self.link(&entries, lines, &mut links)?;
        if is_behind {
            let is_old = |item: &Item| item.is_archived || self.now.duration_since(item.made) > OLD;
            let all = links.of.len();
            links.of.retain(|key, id| {
                short_of(id).is_some() || !self.kept.get(key).is_some_and(is_old)
            });
            self.outcome.holds = all - links.of.len();
        }
        let mut work = Vec::new();
        for (key, id) in &links.of {
            if wanted.contains(key)
                && let Some(item) = self.kept.get(key).cloned()
                && let Some(one) = self.work(id, item)?
            {
                work.push(one);
            }
        }
        if !self.known.has_begun {
            let up = self.up(&entries, &links, lines);
            let first = preview(&work, &up);
            // The owner says yes to exactly these.
            self.known.agreed = work.into_iter().map(|one| one.id).chain(up.go).collect();
            self.outcome.first = Some(first);
            return Ok(());
        }

        // ---- What comes here ----
        let total = links.of.len();
        let mut trouble = trouble;
        let gone = match trouble.is_none() && !links.gone.is_empty() {
            true => self.gone(&entries, &links, total).unwrap_or_else(|why| {
                // What is new still comes.
                trouble = Some(why);
                Vec::new()
            }),
            false => Vec::new(),
        };
        self.rests(&entries, &links.of, lines)?;
        self.holds_back(&mut work, total);
        let mut left = Vec::new();
        for one in work {
            let (id, came) = (one.id.clone(), self.outcome.came);
            let is_password = one.password() == Some(Much::PasswordsThere);
            left.extend(self.comes(one)?);
            if is_password && self.outcome.came > came {
                self.known.did(Much::PasswordsThere, &id, self.now);
            }
        }
        let mut again = Vec::new();
        for id in gone {
            // Two computers have seen the same item before and after a move, each only once. Another one of the same is still there.
            let own = short_of(&id);
            let twin = entries.iter().find(|entry| {
                let mut own_items = links.of.iter().filter(|(_, own)| **own == entry.id);
                // One from somebody else would hand on the next password.
                let is_there =
                    own_items.any(|(key, _)| lines.contains_key(key) && self.is_own(key));
                is_there && !entry.is_deleted && own.is_some_and(|own| link::are_twins(own, entry))
            });
            again.extend(self.goes(&id, twin.map(|twin| &twin.id))?);
        }

        // ---- What goes there ----
        self.outcome.waits = left.len();
        if let Some(trouble) = trouble {
            self.outcome.trouble = Some(trouble);
        } else if self.known.is_stopped {
            self.outcome.trouble = Some(Trouble::ChangedMore);
        } else {
            let up = self.up(&entries, &links, lines);
            for (id, why) in up.stays {
                self.stays(&id, vec![why]);
            }
            let mut new = up.go;
            if self.known.is_much(Much::NewHere, &new, total, self.now) {
                self.outcome.asks.new_here = std::mem::take(&mut new);
            }
            self.outcome.waits += new.len() + again.len();
            self.sends(left, again.into_iter().chain(new))?;
        }
        if self.outcome.asks.is_empty() && self.outcome.trouble.is_none() {
            self.known.agreed.clear();
        }
        self.finish(lines, &links.of, &entries);
        Ok(())
    }

    /// All questions go through here, so that somebody knows how long ago an item was read.
    fn ask(&mut self) -> &mut dyn There {
        self.requests += 1;
        self.there
    }

    /// In the same order. `None` for one that can't be read.
    fn get(&mut self, keys: &[Key]) -> Result<Vec<Option<Item>>, Trouble> {
        let mut all = Vec::new();
        for some in keys.chunks(AT_ONCE) {
            let got = self.ask().get(some)?;
            if got.len() != some.len() {
                return Err(Trouble::Other("1Password left something out.".into()));
            }
            for (key, got) in some.iter().zip(got) {
                all.push(match got {
                    // It may have changed since the list. The next look reads it again then, and that is no harm.
                    Got::Item(item) if item.key == *key => {
                        self.read.insert(key.clone(), self.requests);
                        Some(*item)
                    }
                    _ => None,
                });
            }
        }
        Ok(all)
    }

    /// Reads these into [`Look::kept`]. Afterwards, everything that came before the trouble is there.
    fn read(&mut self, wanted: &BTreeSet<Key>, lines: &BTreeMap<Key, Line>) -> Option<Trouble> {
        let new = wanted.iter().filter(|key| !self.kept.contains_key(*key));
        let new: Vec<Key> = new.cloned().collect();
        for some in new.chunks(AT_ONCE) {
            let got = match self.get(some) {
                Ok(got) => got,
                Err(why) => return Some(why),
            };
            for (key, got) in some.iter().zip(got) {
                match (got, lines.get(key)) {
                    (Some(item), line) => {
                        if let Some(line) = line {
                            self.known.has_read(line, item.version);
                        }
                        self.kept.insert(key.clone(), item);
                    }
                    // That can be over in a moment, and it can be the password that somebody waits for.
                    (None, Some(line)) => {
                        let about = (line.version, line.is_archived);
                        self.known.has_read(line, line.version);
                        self.known.cant_have(key, about, None, self.now);
                    }
                    (None, None) => {}
                }
            }
        }
        None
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
        // Somebody has brought it back there, or it has another password there since it was deleted here.
        let is_back = !matches!(common.state, State::There | State::NoVault);
        let is_in_use = match entry.deleted {
            // 30 days later, the checksums are gone with the content. Then any change after the deletion counts.
            Some(at) if common.fields.is_empty() => item.changed > at,
            _ => merged.takes_something_important(),
        };
        let does = match (entry.is_deleted(), item.is_archived) {
            (false, _) => Does::Merges,
            (true, true) => Does::Rests,
            (true, false) if is_back || is_in_use => Does::BringsBack,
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

    fn around(&self, id: &Id, item: &Item) -> Around<'_> {
        Around {
            vaults: &self.known.vaults,
            is_own: self.is_own(&item.key),
            keeps_login: self.known.keeps_login.contains(id),
        }
    }

    fn merge(&self, entry: &Entry, item: &Item) -> Merged {
        let mut merged = merge(entry, item, self.around(&entry.id, item));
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
        let around = self.around(&entry.id, after);
        let (merged, not_taken) = merge_answer(entry, before, after, sent, around);
        if !not_taken.is_empty() {
            let known = self.known.not_taken.entry(entry.id.clone()).or_default();
            known.extend(not_taken);
        }
        merged
    }

    /// These aren't in the list any more. Which of them are really gone?
    fn gone(&mut self, entries: &[Short], links: &Links, total: usize) -> Result<Vec<Id>, Trouble> {
        // The others are deleted on both sides, for good there.
        let is_here = |id: &Id| {
            let own = entries.iter().find(|entry| entry.id == *id);
            own.is_some_and(|own| !own.is_deleted)
        };
        let open = links.gone.iter().filter(|(_, id)| is_here(id)).cloned();
        // Nobody asks again about those that wait for a click.
        let (mut gone, open): (Vec<_>, Vec<_>) =
            open.partition(|(key, _)| self.known.gone.contains(key));
        let mut out_of_sight = Vec::new();
        for some in open.chunks(AT_ONCE) {
            let keys: Vec<Key> = some.iter().map(|(key, _)| key.clone()).collect();
            let fates = self.ask().check(&keys)?;
            for (one, fate) in some.iter().zip(fates) {
                match fate {
                    Fate::Gone => {
                        self.known.gone.insert(one.0.clone());
                        gone.push(one.clone());
                    }
                    Fate::NoVault => out_of_sight.push(one.1.clone()),
                    Fate::There | Fate::Unknown => {}
                }
            }
        }
        let mut ids = Vec::new();
        for (_, id) in gone {
            match self.has_left(&id, entries)? {
                true => out_of_sight.push(id),
                false => ids.push(id),
            }
        }
        for id in out_of_sight {
            self.settles(&id, State::NoVault, Why::NoVault)?;
        }
        if self
            .known
            .is_much(Much::DeletedThere, &ids, total, self.now)
        {
            self.outcome.asks.deleted_there = std::mem::take(&mut ids);
        }
        Ok(ids)
    }

    /// The entry stays as it is, and from now on nothing of it goes there.
    fn settles(&mut self, id: &Id, state: State, why: Why) -> Result<(), Trouble> {
        let Some(entry) = self.here.entry(id)? else {
            return Ok(());
        };
        let mut step = Step::new(id, Some(entry.state), self.now);
        step.notes.push(note_of_state(state));
        if let Applied::Yes(state) = self.here.apply(step)? {
            self.stays(id, vec![why]);
            self.known.settled.insert(id.clone(), state);
        }
        Ok(())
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
        // Nothing in the archive is news. With the time at which it was put there, it would bring back what another computer has deleted.
        let at = match item.is_archived {
            true => item.made,
            false => item.changed,
        };
        let mut step = Step::new(&id, (!is_new).then_some(entry.state), at);
        let is_other_item = entry.common.key() != Some(&item.key);
        let mut notes = Vec::new();
        if is_other_item {
            notes.push(note_of_item(&self.account, &item.key));
            let before = entry.common.item.as_ref();
            notes.extend(before.map(|(account, key)| note_of_before(account, key)));
        }
        // Only what goes there can be deleted by now, and it stays so. The next look puts the item into the archive.
        let is_deleted = entry.is_deleted() && does == Does::Merges;
        match does {
            Does::Merges if is_deleted => {
                let taken = |note: &str| {
                    let name = note.strip_prefix(crate::names::COMMON);
                    name.is_some_and(|name| merged.takes(name))
                };
                let of_both = merged.notes.iter().filter(|(note, _)| !taken(note));
                notes.extend(of_both.cloned());
            }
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
                    // A key from somebody else has the number of its item, or the same key from a file of the owner would become one with it.
                    let key = key.filter(|_| self.is_own(&item.key));
                    let key = key.and_then(|(_, key)| origin_of_key(key.as_ref()?.reveal()));
                    let origin = key.unwrap_or_else(|| item.key.origin());
                    if from != origin {
                        step.take
                            .push((field::FROM.into(), Some(Secret::new(origin))));
                    }
                }
                step.take.extend(self.shared(&entry, &item));
                step.take.extend(merged.take.iter().cloned());
                step.before.extend(merged.before.iter().cloned());
                notes.extend(merged.notes.iter().cloned());
                if item.is_archived && self.known.archiving.contains(&id) {
                    // Doma was it, for an entry that was deleted, and somebody has brought that back since.
                    notes.retain(|(name, _)| name != crate::names::STATE);
                    notes.push(note_of_state(State::PutAway));
                }
                step.brings_back = does == Does::BringsBack;
                // The first time, the owner has seen how many those are.
                let is_first = entry.common.item.is_none();
                step.had_another = !is_first && (merged.had_another || was_disturbed);
                if is_first || was_disturbed || merged.takes(field::PASSWORD) {
                    step.older = older(&entry, &item, &merged);
                }
            }
            // Who brings the entry back here wants it back everywhere, whoever has put the item there.
            Does::Rests if !matches!(entry.common.state, State::Archived | State::PutAway) => {
                notes.push(note_of_state(State::PutAway));
            }
            Does::Rests | Does::Archives => {}
        }
        step.notes = notes;
        let has_come = !step.take.is_empty() || step.brings_back;
        let mut entry = entry;
        if !step.is_empty() {
            match self.here.apply(step)? {
                Applied::Yes(state) => entry.state = state,
                Applied::Changed => return Ok(None),
                Applied::Refused(why) => {
                    let (about, why) = ((item.version, item.is_archived), Why::Refused(why));
                    self.kept.remove(&item.key);
                    self.known.cant_have(&item.key, about, Some(why), self.now);
                    return Ok(None);
                }
            }
        }
        self.outcome.came += usize::from(has_come);
        self.known.has(&item);
        self.known.archiving.remove(&id);
        if is_deleted {
            self.kept.remove(&item.key);
            return Ok(None);
        }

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
            // `op` can read them, and if it doesn't right now, the next look does.
            let is_from_app = |line: &&Line| line.is_archived && line.changed.is_some();
            let line = lines.get(key).filter(is_from_app);
            let line = line.filter(|_| self.known.unreadable.contains_key(key));
            let entry = entries.iter().find(|entry| entry.id == *id);
            let (Some(line), Some(entry)) = (line, entry) else {
                continue;
            };
            if matches!(entry.item_state, State::Archived | State::PutAway) {
                if !entry.is_deleted && self.known.settled.get(id) != Some(&entry.state) {
                    // Changed here since.
                    self.stays(id, vec![Why::Archived]);
                    self.known.settled.insert(id.clone(), entry.state);
                }
                continue;
            }
            let was_doma = entry.is_deleted || self.known.archiving.contains(id);
            let state = match was_doma {
                true => State::PutAway,
                false => State::Archived,
            };
            let at = line.changed.unwrap_or(self.now);
            let mut step = Step::new(id, Some(entry.state), at);
            step.notes.push(note_of_state(state));
            if let Some(state) = self.here.apply(step)?.state() {
                self.known.archiving.remove(id);
                self.known.settled.insert(id.clone(), state);
                self.known.stays.remove(id);
            }
        }
        Ok(())
    }

    /// The name of its vault if others can write to it, and nothing if they can't. **Only when this computer learns something about that.**
    /// Otherwise two of them that don't know the same would change it for ever, each because of the other.
    fn shared(&self, entry: &Entry, item: &Item) -> Option<(String, Option<Secret>)> {
        let is_own = self.is_own(&item.key);
        let is_news = !self.known.items.contains_key(&item.key)
            || self.known.own.get(item.key.vault()) != Some(&is_own)
            || entry.common.vault != item.vault;
        let name = if is_own { "" } else { item.vault.as_str() };
        let is_other = !self.own.is_empty() && is_news && entry.text(field::SHARED) != name;
        is_other.then(|| {
            let name = Some(Secret::new(name)).filter(|name| !name.is_empty());
            (field::SHARED.into(), name)
        })
    }

    fn stays(&mut self, id: &Id, stays: Vec<Why>) {
        match stays.is_empty() {
            true => self.known.stays.remove(id),
            false => self.known.stays.insert(id.clone(), stays),
        };
    }

    /// Its item is gone. Gives it back if somebody has changed something here that counts more. `twin` is another entry for the same login.
    fn goes(&mut self, id: &Id, twin: Option<&Id>) -> Result<Option<Id>, Trouble> {
        let entry = self.here.entry(id)?;
        let Some(entry) = entry.filter(|entry| !entry.is_deleted()) else {
            return Ok(None);
        };
        // Only logins can go there again. Everything else is in **Deleted**, with what was changed.
        if !entry.important_changes().is_empty() && entry.kind == Kind::Login {
            let has_it = match twin {
                Some(twin) => self.hands_on(&entry, twin)?,
                None => false,
            };
            if !has_it {
                return Ok(Some(id.clone()));
            }
        }
        if entry.has_something_only_here() {
            self.settles(id, State::OnlyHere, Why::OnlyHere)?;
            return Ok(None);
        }
        let mut step = Step::new(id, Some(entry.state), self.now);
        step.deletes = true;
        step.notes.push(note_of_state(State::Gone));
        let Applied::Yes(state) = self.here.apply(step)? else {
            return Ok(None);
        };
        self.outcome.came += 1;
        self.known.did(Much::DeletedThere, id, self.now);
        if let Some(key) = entry.common.key() {
            self.known.items.remove(key);
            self.known.gone.remove(key);
        }
        self.known.stays.remove(id);
        self.known.settled.insert(id.clone(), state);
        Ok(None)
    }

    /// The twin gets what somebody has typed into an entry whose item is gone, and the next look sends it. If the twin has something later, it
    /// is an earlier value there. `false`: they were never the same, and both stay.
    fn hands_on(&mut self, entry: &Entry, twin: &Id) -> Result<bool, Trouble> {
        let Some(twin) = self.here.entry(twin)? else {
            return Ok(false);
        };
        if twin.is_deleted() || !entry.was_the_same_as(&twin) {
            return Ok(false);
        }
        let mut new = entry.important_changes();
        new.retain(|(name, text)| twin.text(name) != text.reveal());
        let times = new.iter().filter_map(|(name, _)| entry.fields.get(name));
        let at = times.map(|field| field.since).max();
        let mut step = Step::new(&twin.id, Some(twin.state), at.unwrap_or(self.now));
        for (name, text) in new {
            match entry.counts_in(&twin, &name) {
                true => step.take.push((name, Some(text))),
                false => step.before.push((name, text)),
            }
        }
        Ok(step.is_empty() || matches!(self.here.apply(step)?, Applied::Yes(_)))
    }

    /// The logins that aren't there yet. SSH keys, tokens, projects and notes only live there if they came from there.
    fn up(&self, entries: &[Short], links: &Links, lines: &BTreeMap<Key, Line>) -> Up {
        let mut up = Up::default();
        let vaults: BTreeSet<&str> = lines
            .keys()
            .chain(self.away.keys())
            .map(Key::vault)
            .chain(self.own.iter().map(String::as_str))
            .collect();
        for entry in entries.iter().filter(|entry| !entry.is_deleted) {
            let is_linked = links.of.values().any(|own| *own == entry.id);
            let is_there = is_linked || self.key_of(entry, lines).is_some();
            if is_there || matches!(entry.item_state, State::OnlyHere | State::NoVault) {
                continue;
            }
            // It came with a file, and somebody has deleted the item before anybody has looked. Nobody wants that one back there.
            let from = Key::of_origin(&entry.from).filter(|_| entry.item.is_none());
            if from
                .as_ref()
                .is_some_and(|key| self.unread.contains(key.vault()))
            {
                // It is there, or it was deleted. Nobody can say.
                continue;
            }
            let was_deleted = from.is_some_and(|key| {
                vaults.contains(key.vault())
                    && !lines.contains_key(&key)
                    && !self.away.contains_key(&key)
            });
            // Who has brought it back here didn't leave it to anybody else.
            let is_back = matches!(entry.item_state, State::Gone | State::PutAway);
            let is_ripe =
                entry.is_own || is_back || self.now.duration_since(entry.made) > OTHERS_AFTER;
            match entry.kind {
                Kind::Login if was_deleted => up.stays.push((entry.id.clone(), Why::NotThere)),
                Kind::Login if entry.instead == Some(Instead::NewPassword) => {}
                Kind::Login if entry.instead == Some(Instead::Passkey) => {
                    up.stays.push((entry.id.clone(), Why::OnlyPasskey));
                }
                Kind::Login if is_ripe || !self.known.has_begun => up.go.push(entry.id.clone()),
                Kind::Login => {}
                _ if entry.item_state == State::PutAway => {
                    up.stays.push((entry.id.clone(), Why::Archived));
                }
                _ if entry.item_state == State::Gone || was_deleted => {
                    up.stays.push((entry.id.clone(), Why::NotThere));
                }
                _ => {}
            }
        }
        up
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

    /// If somebody has changed it since it was read, it begins anew with what is there now. So what they typed comes here first.
    fn sends_it(&mut self, mut work: Work) -> Result<(), Trouble> {
        for _ in 1..TRIES {
            let (id, key) = (work.id.clone(), work.item.key.clone());
            match self.send(work) {
                Err(Trouble::Faster) => {}
                done => return done,
            }
            let read = self.kept.get(&key).filter(|_| self.read.contains_key(&key));
            let item = match read.cloned() {
                Some(item) => item,
                None => self.item(&key)?,
            };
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
        let version = item.version;
        let is_fresh = |read: &usize| self.requests < read + FRESH;
        if !self.read.get(&item.key).is_some_and(is_fresh) {
            item = self.item(&item.key)?;
        }
        if does == Does::Archives {
            return self.puts_away(&id, entry, &item);
        }
        if item.version != version {
            self.kept.insert(item.key.clone(), item);
            return Err(Trouble::Faster);
        }
        let Some(entry) = self.here.entry(&id)? else {
            return Ok(());
        };
        let merged = self.merge(&entry, &item);
        if merged.send.is_empty() || entry.is_deleted() {
            // Somebody else was faster. The next look sees it as it is.
            self.known.items.remove(&item.key);
            self.kept.remove(&item.key);
            return Ok(());
        }
        let write = Write::Change {
            key: item.key.clone(),
            fields: merged.send.clone(),
        };
        let after = self.ask().write(&write).inspect_err(|_| {
            // What was read before says nothing any more.
            self.read.remove(&item.key);
        })?;
        self.outcome.went += 1;
        self.kept.remove(&item.key);
        if merged.sends(field::PASSWORD) {
            self.known.did(Much::PasswordsHere, &id, self.now);
        }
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
        if is_alone {
            self.known.keeps_login.remove(&id);
            return self.takes_answer(&id, Some(&item), &after, &merged.sends, false);
        }
        let is_mixed = is_mixed(&item, &after, &merged.send);
        if is_mixed {
            self.known.keeps_login.insert(id.clone());
        }
        self.takes_answer(&id, Some(&item), &after, &merged.sends, true)?;
        if is_mixed {
            self.mends_login(&id, &after)?;
        }
        // `op` writes over what is there, and says nothing about it. Earlier passwords are in the history of the item, and nothing else is.
        let mut stays = self.known.stays.remove(&id).unwrap_or_default();
        stays.push(Why::SameMoment);
        self.stays(&id, stays);
        Ok(())
    }

    /// The user name goes there, too. If that doesn't work now, the next look does it, because of [`Known::keeps_login`].
    fn mends_login(&mut self, id: &Id, item: &Item) -> Result<(), Trouble> {
        let entry = self.here.entry(id)?;
        let Some(entry) = entry.filter(|entry| !entry.is_deleted()) else {
            return Ok(());
        };
        let merged = self.merge(&entry, item);
        if !merged.send.is_empty() {
            let write = Write::Change {
                key: item.key.clone(),
                fields: merged.send.clone(),
            };
            let after = self.ask().write(&write)?;
            self.takes_answer(id, Some(item), &after, &merged.sends, false)?;
        }
        self.known.keeps_login.remove(id);
        Ok(())
    }

    /// The entry was deleted here.
    fn puts_away(&mut self, id: &Id, entry: Entry, item: &Item) -> Result<(), Trouble> {
        let own = self.here.entry(id)?;
        if !own.is_some_and(|own| own.is_deleted() && own.state == entry.state) {
            // It is here again. The next look sees both as they are.
            self.known.items.remove(&item.key);
            self.kept.remove(&item.key);
            return Ok(());
        }
        self.known.archiving.insert(id.clone());
        self.ask().write(&Write::Archive {
            key: item.key.clone(),
        })?;
        self.outcome.went += 1;
        self.known.did(Much::DeletedHere, id, self.now);
        // Its new version comes with the next list.
        self.kept.remove(&item.key);
        for _ in 0..TRIES {
            let Some(own) = self.here.entry(id)? else {
                break;
            };
            let mut step = Step::new(id, Some(own.state), item.changed);
            step.notes.push(note_of_state(State::PutAway));
            if let Some(state) = self.here.apply(step)?.state() {
                self.known.archiving.remove(id);
                self.known.settled.insert(id.clone(), state);
                break;
            }
        }
        Ok(())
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
                entry.common.fields.clear();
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
            let is_done = self.known.items.get(&after.key) == Some(&after.version);
            if is_done || self.known.unreadable.contains_key(&after.key) {
                break;
            }
        }
        self.outcome.came = came;
        Ok(())
    }

    fn item(&mut self, key: &Key) -> Result<Item, Trouble> {
        self.get(std::slice::from_ref(key))?
            .pop()
            .flatten()
            .ok_or_else(|| Trouble::Other("An item of 1Password can’t be read any more.".into()))
    }

    fn send_new(&mut self, id: &Id) -> Result<(), Trouble> {
        // Somebody can have deleted it while others went there.
        let entry = self.here.entry(id)?;
        let Some(entry) = entry.filter(|entry| !entry.is_deleted()) else {
            return Ok(());
        };
        let write = Write::New {
            mark: id.clone(),
            item: draft(&entry, &self.known.vaults),
        };
        let item = self.ask().write(&write)?;
        self.outcome.went += 1;
        self.known.did(Much::NewHere, id, self.now);
        self.outcome.same += 1;
        self.takes_answer(id, None, &item, &entry.sums(), false)
    }

    fn finish(
        &mut self,
        lines: &BTreeMap<Key, Line>,
        linked: &BTreeMap<Key, Id>,
        entries: &[Short],
    ) {
        let known = &mut *self.known;
        let short_of = |id: &Id| entries.iter().find(|entry| entry.id == *id);
        let is_there = |id: &Id| short_of(id).is_some() || linked.values().any(|own| own == id);
        let stays = |key: &Key| lines.contains_key(key) || self.unread.contains(key.vault());
        known.items.retain(|key, _| stays(key));
        known.seen.retain(|key, _| stays(key));
        known.unreadable.retain(|key, _| lines.contains_key(key));
        known.again.retain(|key, _| lines.contains_key(key));
        known.gone.retain(|key| !lines.contains_key(key));
        known.settled.retain(|id, _| is_there(id));
        known.not_taken.retain(|id, _| is_there(id));
        known.archiving.retain(|id| is_there(id));
        known.keeps_login.retain(|id| is_there(id));
        // Nobody has to know what isn't the same about one that is deleted.
        let is_deleted = |id: &Id| short_of(id).is_some_and(|entry| entry.is_deleted);
        known.stays.retain(|id, _| is_there(id) && !is_deleted(id));
        // If nobody could say it this time, all of them are looked at once more as soon as somebody can.
        known.own.clear();
        for line in lines.values().filter(|_| !self.own.is_empty()) {
            let is_own = self.own.contains(line.key.vault());
            known.own.insert(line.key.vault().into(), is_own);
        }
        let same = linked
            .iter()
            .filter(|(key, _)| self.known.items.contains_key(*key));
        self.outcome.same += same.count();
        let title = |id: &Id| {
            let key = linked
                .iter()
                .find(|(_, own)| *own == id)
                .map(|(key, _)| key);
            let line = key.and_then(|key| lines.get(key));
            let own = short_of(id).map(|entry| entry.title.clone());
            line.map(|line| line.title.clone())
                .or(own)
                .unwrap_or_default()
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
            let why = self.known.again.get(key).and_then(|it| it.why.clone());
            let id = linked.get(key).filter(|id| short_of(id).is_some());
            let is_from_app = line.is_archived && line.changed.is_some();
            // Its entry says that it is in the archive.
            (!is_from_app || id.is_none()).then(|| Stay {
                id: id.cloned(),
                title: line.title.clone(),
                why: why.unwrap_or(match is_from_app {
                    true => Why::OnlyInArchive,
                    false => Why::Unreadable,
                }),
            })
        });
        self.outcome.stays.extend(own.chain(unreadable));
    }
}

/// What would go there as something new.
#[derive(Default)]
struct Up {
    go: Vec<Id>,
    /// What isn't there either, and stays here.
    stays: Vec<(Id, Why)>,
}

#[allow(clippy::large_enum_variant)]
enum Sends {
    Changed(Work),
    New(Id),
}

/// Passwords from the history of the item that nobody here knows.
fn older(entry: &Entry, item: &Item, merged: &Merged) -> Vec<Secret> {
    let own = entry.fields.get(field::PASSWORD);
    if own.is_some_and(|own| own.has_forgotten) {
        return Vec::new();
    }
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

fn preview(work: &[Work], up: &Up) -> Preview {
    let was_there = up.stays.iter().filter(|(_, why)| *why != Why::OnlyPasskey);
    let mut first = Preview {
        go: up.go.len(),
        only_here: was_there.count(),
        ..Preview::default()
    };
    // Names and tags aren't worth a word.
    let is_told = |one: &Work, name: &str| doma_keys::is_secret(&one.entry.kind, name);
    for one in work {
        if one.does == Does::Archives {
            first.put_away += 1;
            continue;
        }
        let is_other = |(name, _): &(String, Option<Secret>)| {
            // What was missing isn't another one.
            is_told(one, name) && one.entry.fields.contains_key(name)
        };
        match one.is_new {
            true => first.come += 1,
            false if one.merged.take.iter().any(is_other) => first.different += 1,
            false if one.merged.sends.iter().any(|(name, _)| is_told(one, name)) => {
                first.newer += 1
            }
            false => first.same += 1,
        }
    }
    first
}
