//! One entry and its item at 1Password become the same. **Nothing here opens a file, asks a server or looks at a clock.**
//!
//! Each field is compared with what both had last ([`Common`]):
//!
//! | Here | There | What happens |
//! | --- | --- | --- |
//! | as before | another value | It comes here. The one from before is an earlier value |
//! | another value | as before | It goes there. 1Password keeps the one from before in the history of the item |
//! | the same new value | the same new value | Nothing, only what both have |
//! | another value | yet another value | The later one counts, and 1Password's if nobody can say which. **The one that loses is the first earlier value** |
//!
//! So nobody has to remember what was sent, whether an answer arrived, or that another computer has done the same already. A user name and its
//! password belong together: if both sides have changed something of the two, both come from the same side.
//!
//! **What only this side has never goes into a vault that others can read,** such as a one-time code for the login of the family. Another value
//! of something that is there already does.

use crate::names::{
    Common, Had, Spot, State, Theirs, is_important, is_own_tag, is_shared, note_of_field,
    note_of_state, note_of_their_key, note_of_vault, place_for, sum, with_own_tags,
};
use doma_keys::one_password::{At, FAVORITE, Item, Put, Sort, Why};
use doma_keys::{Id, Kind, Secret, field, host};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

/// An entry as the vault has it, with its values.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: Id,
    pub kind: Kind,
    /// Every field that there is or was.
    pub fields: BTreeMap<String, Field>,
    /// Since when it is deleted.
    pub deleted: Option<Timestamp>,
    pub common: Common,
    /// See [`crate::Short::state`].
    pub state: u64,
}

#[derive(Debug, Clone)]
pub struct Field {
    /// `None` if it was taken away.
    pub text: Option<Secret>,
    /// When this value came, by the clock of whoever has set it.
    pub since: Timestamp,
    /// The newest first.
    pub earlier: Vec<Secret>,
    /// Somebody has typed this value, here or on another computer. It comes neither from a file nor from 1Password.
    pub is_typed: bool,
    /// Somebody had Doma forget what was there before.
    pub has_forgotten: bool,
}

impl Entry {
    /// One that isn't there yet.
    pub fn new(id: Id, kind: Kind) -> Entry {
        Entry {
            id,
            kind,
            fields: BTreeMap::new(),
            deleted: None,
            common: Common::default(),
            state: 0,
        }
    }

    pub(crate) fn is_deleted(&self) -> bool {
        self.deleted.is_some()
    }

    pub(crate) fn text(&self, name: &str) -> &str {
        let text = self.fields.get(name).and_then(|field| field.text.as_ref());
        text.map(Secret::reveal).unwrap_or_default()
    }

    /// `website`, and then `website 2`, `website 10`, each in a line. With the time of the last change of any of them.
    fn list(&self, start: &str) -> Option<Field> {
        let number = |name: &str| match name.strip_prefix(start)? {
            "" => Some(1),
            rest => rest.strip_prefix(' ')?.parse::<u32>().ok(),
        };
        let own = self.fields.iter();
        let mut own: Vec<(u32, &Field)> = own
            .filter_map(|(name, field)| Some((number(name)?, field)))
            .collect();
        own.sort_by_key(|(number, _)| *number);
        let last = own.iter().max_by_key(|(_, field)| field.since)?.1;
        let (since, is_typed) = (last.since, last.is_typed);
        let mut text = Zeroizing::new(String::new());
        for line in own.iter().filter_map(|(_, field)| field.text.as_ref()) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(line.reveal());
        }
        Some(Field {
            text: Some(Secret::from(text)).filter(|text| !text.is_empty()),
            since,
            earlier: Vec::new(),
            is_typed,
            has_forgotten: false,
        })
    }

    /// What the item can have, too. All websites are one field, and so are all tags.
    pub(crate) fn shared(&self) -> BTreeMap<String, Field> {
        let is_list = |name: &str| {
            name.starts_with(field::WEBSITE) || name.split(' ').next() == Some(field::TAG)
        };
        let own = self.fields.iter();
        let mut shared: BTreeMap<String, Field> = own
            .filter(|(name, _)| is_shared(name) && !is_list(name))
            .map(|(name, field)| (name.clone(), field.clone()))
            .collect();
        for name in [field::WEBSITE, field::TAG] {
            if let Some(list) = self.list(name) {
                shared.insert(name.into(), list);
            }
        }
        shared
    }

    /// Everything that a new item gets, as [`Merged::sends`]. The tags of Doma don't count.
    pub(crate) fn sums(&self) -> Vec<(String, String)> {
        let shared = self.shared();
        let shared = shared.iter().filter(|(name, _)| *name != field::TAG);
        let sums = shared.filter_map(|(name, own)| {
            let text = own.text.as_ref().filter(|text| !text.is_empty())?;
            let sum = sum(&self.id, name, place_for(name).1, text.reveal());
            Some((name.clone(), sum))
        });
        sums.collect()
    }

    /// The passwords, codes and notes that somebody has changed here since both were the same.
    pub(crate) fn important_changes(&self) -> Vec<(String, Secret)> {
        let shared = self.shared();
        let names = shared.iter().filter(|(name, _)| is_important(name));
        let changed = names.filter_map(|(name, field)| {
            let had = self.common.fields.get(name).map(|had| had.sum.as_str());
            let text = field.text.as_ref().filter(|text| !text.is_empty())?;
            let is_new = had.is_none_or(|had| self.sort_of(name, text, had).is_none());
            is_new.then(|| (name.clone(), text.clone()))
        });
        changed.collect()
    }

    /// Whether another entry for the same site and user name has or had the password that this one had in common with its item. Then the two
    /// were the same once: the item was moved, or somebody has made it twice.
    pub(crate) fn was_the_same_as(&self, twin: &Entry) -> bool {
        let had = self.common.fields.get(field::PASSWORD);
        let Some(had) = had.filter(|had| !had.sum.is_empty()) else {
            return false;
        };
        let own = twin.fields.get(field::PASSWORD);
        let mut all = own
            .into_iter()
            .flat_map(|own| own.text.iter().chain(&own.earlier));
        all.any(|text| self.sort_of(field::PASSWORD, text, &had.sum).is_some())
    }

    /// Somebody has changed this field here. Whether that counts in such a twin, too: it still has the value from before, or an earlier one.
    pub(crate) fn counts_in(&self, twin: &Entry, name: &str) -> bool {
        let had = self.common.fields.get(name).map(|had| had.sum.as_str());
        let theirs = twin
            .fields
            .get(name)
            .and_then(|field| Some((field.since, field.text.as_ref()?)));
        let Some((since, text)) = theirs.filter(|(_, text)| !text.is_empty()) else {
            return true;
        };
        had.is_some_and(|had| self.sort_of(name, text, had).is_some())
            || self.fields.get(name).is_some_and(|own| own.since > since)
    }

    /// Whether it has a secret that was never at 1Password, such as a passkey that Doma has made. **Then nothing over there may delete it.**
    pub(crate) fn has_something_only_here(&self) -> bool {
        let is_their_key = || {
            let had = self.common.fields.get(field::PUBLIC_KEY);
            let own = Secret::new(self.text(field::PUBLIC_KEY));
            let is_same = |had: &Had| self.sort_of(field::PUBLIC_KEY, &own, &had.sum).is_some();
            self.common.has_their_key && had.is_some_and(is_same)
        };
        let mut own = self.fields.iter().filter(|(name, field)| {
            let has_text = field.text.as_ref().is_some_and(|text| !text.is_empty());
            has_text && !is_shared(name) && *name != field::SHARED
        });
        own.any(|(name, _)| match name.as_str() {
            field::PRIVATE_KEY => !is_their_key(),
            name => doma_keys::is_secret(&self.kind, name),
        })
    }

    /// Whether both have exactly the same, and more than a title. Such as after somebody has taken everything along into another account.
    pub(crate) fn has_the_same_content(&self, item: &Item) -> bool {
        let is_empty =
            |text: &Option<Secret>| text.as_ref().is_some_and(|text| text.reveal().is_empty());
        let mut theirs = Theirs::of(item, &Common::default());
        theirs
            .fields
            .retain(|name, spot| name != field::TAG && !is_empty(&spot.text));
        let mut own = self.shared();
        own.retain(|name, own| {
            name != field::TAG && own.text.as_ref().is_some_and(|text| !text.is_empty())
        });
        let is_same = |name: &String, spot: &Spot| {
            let sum_of = |text: Option<&Secret>| {
                text.map(|text| sum(&self.id, name, spot.sort, text.reveal()))
            };
            let own = own.get(name).and_then(|own| sum_of(own.text.as_ref()));
            own.is_some() && own == sum_of(spot.text.as_ref())
        };
        self.kind == theirs.kind
            && own.len() > 1
            && own.len() == theirs.fields.len()
            && theirs.fields.iter().all(|(name, spot)| is_same(name, spot))
    }

    /// Whether this is the value with that checksum. What sort of field it was went with the item.
    fn sort_of(&self, name: &str, text: &Secret, had: &str) -> Option<Sort> {
        let mut sorts = [place_for(name).1, Sort::Address, Sort::Code].into_iter();
        sorts.find(|sort| sum(&self.id, name, *sort, text.reveal()) == had)
    }

    /// Whether this item has what the entry had last. It is the same one in another vault then, where it got a new number. With `is_sure`, all
    /// of it. Otherwise only name, website and user name, because somebody can have changed the password since.
    pub(crate) fn has_become(&self, item: &Item, is_sure: bool) -> bool {
        let theirs = Theirs::of(item, &Common::default());
        let own = self.common.fields.iter();
        let mut own = own.filter(|(name, had)| !had.sum.is_empty() && *name != field::TAG);
        let mut there = theirs.fields.iter().filter(|(name, _)| *name != field::TAG);
        let sum_of = |name: &str, spot: &Spot| {
            let text = spot.text.as_ref()?;
            Some(sum(&self.id, name, spot.sort, text.reveal()))
        };
        let has = |name: &str, had: &str| {
            let spot = theirs.fields.get(name);
            spot.and_then(|spot| sum_of(name, spot)).as_deref() == Some(had)
        };
        if !is_sure {
            let mut same = [field::TITLE, field::WEBSITE, field::USER].into_iter();
            return self.kind == theirs.kind
                && same.all(|name| {
                    let had = self.common.fields.get(name);
                    had.is_some_and(|had| !had.sum.is_empty() && has(name, &had.sum))
                });
        }
        // A title alone could be anything.
        self.kind == theirs.kind
            && self.common.fields.len() > 1
            && own.all(|(name, had)| has(name, &had.sum))
            && there.all(|(name, _)| self.common.fields.contains_key(name))
    }
}

/// What has to happen to make both the same. All of it for this side is one step: the entry and what both had are one file.
#[derive(Debug, Default)]
pub(crate) struct Merged {
    /// Fields of the entry with their new values.
    pub take: Vec<(String, Option<Secret>)>,
    /// Values from there that don't count, although they were new. They are the first earlier ones.
    pub before: Vec<(String, Secret)>,
    /// For [`Common::read`].
    pub notes: Vec<(String, String)>,
    pub send: Vec<Put>,
    /// What goes there, by its name here and with the checksum of the value.
    pub sends: Vec<(String, String)>,
    /// What is another one here and can't go there.
    pub stays: Vec<Why>,
    /// Both sides had changed the same.
    pub had_another: bool,
}

impl Merged {
    pub fn takes(&self, name: &str) -> bool {
        self.take.iter().any(|(own, _)| own == name)
    }

    pub fn takes_something_important(&self) -> bool {
        self.take.iter().any(|(name, _)| is_important(name))
    }

    pub fn sends(&self, name: &str) -> bool {
        self.sends.iter().any(|(own, _)| own == name)
    }

    /// Takes out what 1Password had already once and has made something else of. Otherwise it would go there again at every look.
    pub fn without_those(&mut self, not_taken: &BTreeMap<String, String>) {
        let sends = std::mem::take(&mut self.sends);
        for ((name, sum), put) in sends.into_iter().zip(std::mem::take(&mut self.send)) {
            match not_taken.get(&name) == Some(&sum) {
                true => self.stays.push(Why::Field(name)),
                false => {
                    self.sends.push((name, sum));
                    self.send.push(put);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Theirs is new.
    Here,
    /// Ours is new.
    There,
    /// Both are.
    Both,
}

struct Pair<'a> {
    own: Option<&'a Field>,
    spot: Option<&'a Spot>,
    sort: Sort,
    had: Option<&'a Had>,
    /// Empty if there is nothing.
    own_sum: String,
    their_sum: String,
}

impl Pair<'_> {
    fn text(&self) -> Option<&Secret> {
        let text = self.own.and_then(|own| own.text.as_ref());
        text.filter(|text| !text.is_empty())
    }

    fn their_text(&self) -> Option<&Secret> {
        self.spot.and_then(|spot| spot.text.as_ref())
    }

    fn way(&self) -> Option<Way> {
        if self.own_sum == self.their_sum {
            return None;
        }
        Some(match self.had {
            Some(had) if had.sum == self.own_sum => Way::Here,
            Some(had) if had.sum == self.their_sum => Way::There,
            Some(_) => Way::Both,
            // Nobody knows what both had. What only one side has is new there.
            None if self.own_sum.is_empty() => Way::Here,
            None if self.their_sum.is_empty() => Way::There,
            None => Way::Both,
        })
    }

    /// Both have changed it. Whether ours counts: only if it is later than anything that has happened to the item. The first time, somebody has
    /// to have typed it, because the time of an import says nothing. Or theirs is one that this entry had before.
    fn ours_counts(&self, id: &Id, name: &str, item: &Item) -> bool {
        let Some(own) = self.own else { return false };
        let is_later = own.since > item.changed;
        let is_from_before =
            |text: &Secret| sum(id, name, self.sort, text.reveal()) == self.their_sum;
        match self.had {
            Some(_) => is_later,
            None => is_later && own.is_typed || own.earlier.iter().any(is_from_before),
        }
    }

    fn had_nothing(&self) -> bool {
        self.had.is_none_or(|had| had.sum.is_empty())
    }

    /// Nothing is there, and nothing was.
    fn is_new_there(&self) -> bool {
        self.had_nothing() && self.their_sum.is_empty()
    }

    /// One of the two has filled in what was missing on both.
    fn is_filled_in(&self) -> bool {
        self.had_nothing() && (self.own_sum.is_empty() || self.their_sum.is_empty())
    }
}

const LOGIN: [&str; 2] = [field::USER, field::PASSWORD];

/// What isn't in the item itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around<'a> {
    /// The names of all vaults.
    pub vaults: &'a BTreeSet<String>,
    /// Nobody else can write to its vault.
    pub is_own: bool,
    /// The phone was there in the same second, and now the item has its user name and our password. So ours count, both of them.
    pub keeps_login: bool,
}

/// See [above](self). `item` was read a moment ago.
pub(crate) fn merge(entry: &Entry, item: &Item, around: Around) -> Merged {
    let common = &entry.common;
    let theirs = Theirs::of(item, common);
    let mut own = entry.shared();
    let all_tags = own.get(field::TAG).and_then(|tags| tags.text.clone());
    if let Some(tags) = own.get_mut(field::TAG) {
        let real = tags.text.iter().flat_map(|text| text.reveal().lines());
        let real: Vec<&str> = real
            .filter(|tag| !is_own_tag(tag, item, common, around.vaults))
            .collect();
        tags.text = Some(Secret::new(real.join("\n")));
    }

    let mut merged = Merged::default();
    let mut keeps_tags = false;
    let names: BTreeSet<&String> = own
        .keys()
        .chain(theirs.fields.keys())
        .chain(common.fields.keys())
        .collect();
    let mut pairs = BTreeMap::new();
    for name in names {
        let (own, spot) = (own.get(name), theirs.fields.get(name));
        // Something is there, and nobody says what. It isn't empty, and nothing can be said about it.
        if spot.is_some_and(|spot| spot.text.is_none()) {
            continue;
        }
        let sort = spot.map_or_else(|| place_for(name).1, |spot| spot.sort);
        let sum_of = |text: Option<&Secret>| {
            let text = text.map(Secret::reveal).filter(|text| !text.is_empty());
            text.map_or_else(String::new, |text| sum(&entry.id, name, sort, text))
        };
        let had = common.fields.get(name);
        let mut pair = Pair {
            own_sum: sum_of(own.and_then(|own| own.text.as_ref())),
            their_sum: sum_of(spot.and_then(|spot| spot.text.as_ref())),
            own,
            spot,
            sort,
            had,
        };
        // It is gone there, and what sort it was went with it.
        if let (None, Some(had), Some(text)) = (spot, had, pair.text())
            && entry.sort_of(name, text, &had.sum).is_some()
        {
            pair.own_sum.clone_from(&had.sum);
        }
        pairs.insert(name.clone(), pair);
    }

    // A user name of one side and a password of the other open nothing. But a name that was missing until now belongs to any password.
    let user = pairs.get(field::USER);
    let is_pair = user.is_none_or(|user| !user.is_filled_in());
    let ways: Vec<Way> = LOGIN
        .iter()
        .filter_map(|name| pairs.get(*name)?.way())
        .collect();
    let ours_new = ways.iter().any(|way| *way != Way::Here);
    let theirs_new = ways.iter().any(|way| *way != Way::There);
    let login_counts = (around.keeps_login || is_pair && ours_new && theirs_new).then(|| {
        let mut both = LOGIN
            .iter()
            .filter_map(|name| Some((name, pairs.get(*name)?)));
        around.keeps_login
            || both
                .any(|(name, pair)| pair.way().is_some() && pair.ours_counts(&entry.id, name, item))
    });

    for (name, pair) in &pairs {
        let note = |merged: &mut Merged, sum: &str| {
            let had = Had {
                sum: sum.to_owned(),
                piece: pair.spot.map(Spot::piece).unwrap_or_default().into(),
            };
            // A field that was never there needs no note.
            if pair.had != Some(&had) && (pair.had.is_some() || !had.sum.is_empty()) {
                merged.notes.push(note_of_field(name, &had));
            }
        };
        let Some(way) = pair.way() else {
            note(&mut merged, &pair.own_sum);
            continue;
        };
        let is_login = LOGIN.contains(&name.as_str());
        let ours_counts = match (login_counts.filter(|_| is_login), way) {
            (Some(ours), _) => ours,
            (None, Way::Here) => false,
            (None, Way::There) => true,
            (None, Way::Both) => pair.ours_counts(&entry.id, name, item),
        };
        let both_have = pair.text().is_some() && pair.their_text().is_some();
        if both_have && (way == Way::Both || is_login && login_counts.is_some()) {
            merged.had_another |= doma_keys::is_secret(&entry.kind, name);
            if let Some(text) = pair.their_text().filter(|_| ours_counts) {
                merged.before.push((name.clone(), text.clone()));
            }
        }
        if ours_counts {
            keeps_tags |= name == field::TAG;
            let can_go = match !around.is_own && pair.is_new_there() {
                true => Err(Why::Shared(name.clone())),
                false => put(name, pair, &theirs, item),
            };
            match can_go {
                Ok(put) => {
                    merged.sends.push((name.clone(), pair.own_sum.clone()));
                    merged.send.push(put);
                }
                // The note stays as it was, so it is still known that this one is new here.
                Err(why) => merged.stays.push(why),
            }
            continue;
        }
        note(&mut merged, &pair.their_sum);
        match name.as_str() {
            // Below, with those that only an entry has.
            field::TAG => {}
            field::WEBSITE => {
                let all = with_own_websites(&entry.id, pair);
                merged.take.extend(lines(entry, name, all.as_ref()));
            }
            field::PUBLIC_KEY => {
                merged.take.push((name.clone(), pair.their_text().cloned()));
                // One without the other is no key.
                let private = theirs.private_key.clone();
                merged.take.push((field::PRIVATE_KEY.into(), private));
                merged.notes.push(note_of_their_key());
            }
            _ => merged.take.push((name.clone(), pair.their_text().cloned())),
        }
    }

    let real = match own.get(field::TAG).filter(|_| keeps_tags) {
        Some(tags) => tags.text.clone(),
        None => theirs
            .fields
            .get(field::TAG)
            .and_then(|spot| spot.text.clone()),
    };
    let was_favorite = all_tags
        .iter()
        .any(|tags| tags.reveal().lines().any(|tag| tag == FAVORITE));
    let real = real.as_ref().map(Secret::reveal).unwrap_or_default();
    let tags = with_own_tags(item, real, was_favorite);
    let tags = Secret::new(tags.join("\n"));
    if all_tags.as_ref() != Some(&tags) {
        merged.take.extend(lines(entry, field::TAG, Some(&tags)));
    }
    if common.vault != item.vault {
        merged.notes.push(note_of_vault(&item.vault));
    }
    let state = match item.is_archived {
        true => State::Archived,
        false => State::There,
    };
    if common.state != state {
        merged.notes.push(note_of_state(state));
    }
    merged
}

/// Their websites, and behind them those that are only here, because `op` can't add a second one.
fn with_own_websites(id: &Id, pair: &Pair) -> Option<Secret> {
    let theirs = pair.their_text().map(Secret::reveal).unwrap_or_default();
    let own = pair.text().map(Secret::reveal).unwrap_or_default();
    let own: Vec<&str> = own.lines().collect();
    // What both had stands in front here.
    let both_had = match pair.had.filter(|had| !had.sum.is_empty()) {
        Some(had) => {
            let is_it = |many: &usize| {
                sum(id, field::WEBSITE, pair.sort, &own[..*many].join("\n")) == had.sum
            };
            (1..=own.len()).find(is_it).unwrap_or(own.len())
        }
        // Nobody knows. The first one of each side is the same site most of the time, only as another address.
        None => 1,
    };
    let is_there = |site: &str| theirs.lines().any(|there| host(there) == host(site));
    let only_here = own.iter().skip(both_had).filter(|site| !is_there(site));
    let all: Vec<&str> = theirs.lines().chain(only_here.copied()).collect();
    (!all.is_empty()).then(|| Secret::new(all.join("\n")))
}

/// `website`, `website 2` and so on for these lines. What is there already stays out, and what is too many is taken away.
fn lines(entry: &Entry, name: &str, text: Option<&Secret>) -> Vec<(String, Option<Secret>)> {
    let lines: Vec<&str> = text
        .map(Secret::reveal)
        .unwrap_or_default()
        .lines()
        .collect();
    let numbered = |at: usize| match at {
        0 => name.to_owned(),
        at => format!("{name} {}", at + 1),
    };
    let new = lines.iter().enumerate();
    let new = new.filter(|(at, line)| entry.text(&numbered(*at)) != **line);
    let new = new.map(|(at, line)| (numbered(at), Some(Secret::new(*line))));
    let start = format!("{name} ");
    let is_too_many = |own: &str| {
        let number = match own.strip_prefix(&start) {
            Some(number) => number.parse().unwrap_or(0),
            None => usize::from(own == name),
        };
        number > lines.len()
    };
    let there = entry
        .fields
        .iter()
        .filter(|(_, field)| field.text.is_some());
    let gone = there.filter(|(own, _)| is_too_many(own));
    new.chain(gone.map(|(own, _)| (own.clone(), None)))
        .collect()
}

/// The change for the item, or why there can't be one.
fn put(name: &str, pair: &Pair, theirs: &Theirs, item: &Item) -> Result<Put, Why> {
    if theirs.kind == Kind::SshKey {
        return Err(Why::SshKey);
    }
    if item.is_archived {
        return Err(Why::Archived);
    }
    if theirs.is_fixed {
        return Err(Why::NotAllowed);
    }
    let no = || Why::Field(name.to_owned());
    let (at, sort) = match pair.spot {
        Some(spot) => (spot.at.clone(), spot.sort),
        None => place_for(name),
    };
    let can_be_written = !matches!(
        sort,
        Sort::Address | Sort::PrivateKey | Sort::PublicKey | Sort::Other
    );
    if !can_be_written || at == At::Piece(String::new()) {
        return Err(no());
    }
    let mut value = pair.text().cloned();
    if at == At::Website {
        // `op` changes only the first one, and would lose the others with JSON.
        let own = value.as_ref().map(Secret::reveal).unwrap_or_default();
        let there = pair.their_text().map(Secret::reveal).unwrap_or_default();
        let (mut own, there) = (own.lines(), there.lines().skip(1));
        let first = own.next();
        if first.is_none() || !own.eq(there) {
            return Err(no());
        }
        value = first.map(Secret::new);
    } else if name == field::WEBSITE
        && value
            .as_ref()
            .is_some_and(|text| text.reveal().contains('\n'))
    {
        return Err(no());
    }
    if at == At::Title && value.is_none() {
        return Err(no());
    }
    Ok(Put { at, sort, value })
}

/// The item after a change of ours. `sent` has what went there, as [`Merged::sends`], and `before` is the item from before that.
///
/// **What went there is what both have now,** also if somebody has typed something else here meanwhile: that is new again, and isn't a second
/// change of the same. But if the item still has its value from before, or none, 1Password hasn't taken it. Those are the second result.
pub(crate) fn merge_answer(
    entry: &Entry,
    before: Option<&Item>,
    after: &Item,
    sent: &[(String, String)],
    around: Around,
) -> (Merged, BTreeMap<String, String>) {
    let of = |item: &Item| -> BTreeMap<String, Had> {
        let fields = Theirs::of(item, &entry.common).fields.into_iter();
        let had = fields.filter_map(|(name, spot)| {
            let text = spot.text.as_ref()?.reveal();
            let sum = match text.is_empty() {
                true => String::new(),
                false => sum(&entry.id, &name, spot.sort, text),
            };
            let piece = spot.piece().to_owned();
            Some((name, Had { sum, piece }))
        });
        had.collect()
    };
    let (before, now) = (before.map(of).unwrap_or_default(), of(after));
    let sum_in = |fields: &BTreeMap<String, Had>, name: &str| {
        let had = fields.get(name).map(|had| had.sum.clone());
        had.unwrap_or_default()
    };
    let mut known = entry.clone();
    let (mut notes, mut not_taken) = (Vec::new(), BTreeMap::new());
    for (name, sum) in sent {
        let there = sum_in(&now, name);
        if there != *sum && (there.is_empty() || there == sum_in(&before, name)) {
            not_taken.insert(name.clone(), sum.clone());
            continue;
        }
        let piece = now.get(name).map(|had| had.piece.clone());
        let had = Had {
            sum: sum.clone(),
            piece: piece.unwrap_or_default(),
        };
        notes.push((name, note_of_field(name, &had)));
        known.common.fields.insert(name.clone(), had);
    }
    let mut merged = merge(&known, after, around);
    merged.without_those(&not_taken);
    // It was already so in `known`, and nobody has written it down yet.
    for (name, note) in notes {
        let is_there = merged.notes.iter().any(|(own, _)| *own == note.0);
        if !is_there {
            debug_assert!(is_shared(name));
            merged.notes.push(note);
        }
    }
    (merged, not_taken)
}

/// Whether the item has our new password now, and a user name that the phone has typed in the same second. The two open nothing.
pub(crate) fn is_mixed(before: &Item, after: &Item, puts: &[Put]) -> bool {
    let user = |item: &Item| {
        let mut pieces = item.pieces.iter().filter(|piece| piece.sort == Sort::User);
        pieces.find_map(|piece| piece.value.clone())
    };
    let sends = |sort: Sort| puts.iter().any(|put| put.sort == sort);
    sends(Sort::Password) && !sends(Sort::User) && user(before) != user(after)
}

/// Whether nothing else of the item has changed with this write.
pub(crate) fn only_these(before: &Item, after: &Item, puts: &[Put]) -> bool {
    let is_put = |at: &At| puts.iter().any(|put| put.at == *at);
    let pieces = |item: &Item| -> BTreeMap<(String, String, String), Option<Secret>> {
        let pieces = item.pieces.iter().filter(|piece| {
            let in_section = format!("{}/{}", piece.section, piece.label);
            // An empty one can come and go.
            !is_put(&At::Piece(piece.id.clone()))
                && !is_put(&At::New(piece.label.clone()))
                && !is_put(&At::New(in_section))
                && piece.value.as_ref().is_none_or(|value| !value.is_empty())
        });
        let named = pieces.map(|piece| {
            let name = (piece.section.clone(), piece.id.clone(), piece.label.clone());
            (name, piece.value.clone())
        });
        named.collect()
    };
    let tags = |item: &Item| item.tags.iter().cloned().collect::<BTreeSet<String>>();
    before.category == after.category
        && before.files == after.files
        && before.is_archived == after.is_archived
        && (is_put(&At::Title) || before.title == after.title)
        && (is_put(&At::Tags) || tags(before) == tags(after))
        && (is_put(&At::Website) || before.websites == after.websites)
        && before.websites.get(1..) == after.websites.get(1..)
        && pieces(before) == pieces(after)
}

/// What an entry can never be told apart by, and what the window says about it: attached files, and a login without a password.
pub(crate) fn always_stays(entry: &Entry, item: &Item) -> Vec<Why> {
    let mut stays: Vec<Why> = item.files.iter().cloned().map(Why::File).collect();
    let has_passkey = entry
        .fields
        .iter()
        .any(|(name, field)| name.starts_with(field::PASSKEY) && field.text.is_some());
    let has_password = item.pieces.iter().any(|piece| {
        piece.sort == Sort::Password && piece.value.as_ref().is_none_or(|v| !v.is_empty())
    });
    if item.category == "LOGIN" && !has_password && !has_passkey {
        stays.push(Why::NoPassword);
    }
    stays
}
