//! Which entry belongs to which item. **Two items never get the same one, however equal they are,** and a title alone says nothing.
//!
//! | How an item without an entry finds one | For items in |
//! | --- | --- |
//! | Its number, which an import has written down | Every vault |
//! | The number of the entry, which Doma has put into the item | The owner's own vaults |
//! | It has moved from another vault, and is the same otherwise | The same |
//! | The same SSH key | The same |
//! | The same site and user name | The same |
//! | The same content, such as in another account | The same |
//!
//! **An item in a vault that others can write to gets an entry of its own.** Somebody who guesses the site and the user name would get the
//! one-time code, the notes and every later password of the entry that looks like it.

use super::{Look, Short};
use crate::merge::Entry;
use crate::names::{State, Theirs, mark, origin_of_key};
use doma_keys::one_password::{Item, Key, Line, Sort, Trouble};
use doma_keys::{Id, Kind, Secret, field, host};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The number of the entry for an item. **Two computers that see the same new item make the same entry,** and nobody ever has to find out
/// that two of them are one. It says nothing to anybody who doesn't know the numbers of the account.
pub fn id_for(account: &str, key: &Key) -> Id {
    numbered(account, key, 1)
}

/// The second one is for an item that comes back after its entry has moved on with another item.
fn numbered(account: &str, key: &Key, number: u32) -> Id {
    let mut text = format!("os.doma keys, entry for an item of 1password, 1\n{account}/{key}");
    if number > 1 {
        text.push_str(&format!("\n{number}"));
    }
    let digits = hex::encode(&Sha256::digest(text)[..16]);
    Id::parse(&digits).expect("16 bytes are the number of an entry")
}

/// The item of each entry, and those that aren't in the list any more.
#[derive(Default)]
pub(super) struct Links {
    pub of: BTreeMap<Key, Id>,
    pub gone: Vec<(Key, Id)>,
}

impl Look<'_> {
    pub(super) fn is_own(&self, key: &Key) -> bool {
        self.own.contains(key.vault())
    }

    /// The item of an entry. None if it was in another account, or if everybody knows already that it is gone. **One that comes back from
    /// Recently Deleted or out of the archive has its number from before.**
    pub(super) fn key_of<'b>(
        &self,
        entry: &'b Short,
        lines: &BTreeMap<Key, Line>,
    ) -> Option<&'b Key> {
        let (account, key) = entry.item.as_ref()?;
        let line = lines.get(key);
        let is_its = match entry.item_state {
            State::There | State::Archived => true,
            // Who brings it back here wants it back everywhere, and nobody here can take it out of the archive.
            State::PutAway => entry.is_deleted || line.is_some_and(|line| !line.is_archived),
            State::Gone | State::OnlyHere | State::NoVault => line.is_some(),
        };
        (*account == self.account && is_its).then_some(key)
    }

    /// Those that somebody has written down.
    pub(super) fn links(&self, entries: &[Short], lines: &BTreeMap<Key, Line>) -> Links {
        let mut of: BTreeMap<Key, (bool, bool, &Id)> = BTreeMap::new();
        for entry in entries {
            let Some(key) = self.key_of(entry, lines) else {
                continue;
            };
            if self.known.left_out.contains(key.vault()) {
                continue;
            }
            // Two computers have made one each, and soon they are one. The other rule for that takes the smaller number, too.
            // Of two that are deleted, the one that has the item now says what becomes of it. The other one would take it for something that
            // somebody has brought back.
            let has_left = entry.is_deleted && entry.item_state != State::There;
            let new = (entry.is_deleted, has_left, &entry.id);
            let old = of.entry(key.clone()).or_insert(new);
            *old = new.min(*old);
        }
        let of = of.into_iter().map(|(key, (.., id))| (key, id.clone()));
        let of: BTreeMap<Key, Id> = of.collect();
        let is_gone = |key: &Key| !lines.contains_key(key) && !self.unread.contains(key.vault());
        let gone = of.iter().filter(|(key, _)| is_gone(key));
        let gone = gone.map(|(key, id)| (key.clone(), id.clone())).collect();
        Links { of, gone }
    }

    /// Items in the archive that an entry has left behind there. Nobody has to see them a second time.
    pub(super) fn left_behind(
        &self,
        entries: &[Short],
        lines: &BTreeMap<Key, Line>,
    ) -> BTreeSet<Key> {
        let mut all = BTreeSet::new();
        for entry in entries {
            all.extend(entry.before.iter());
            if entry.item_state == State::PutAway && self.key_of(entry, lines).is_none() {
                all.extend(entry.item.as_ref().map(|(_, key)| key));
            }
        }
        // One that came back has its number from before, so an entry can have it in both places. Then what happens to it is news.
        for entry in entries {
            if let Some(key) = self.key_of(entry, lines) {
                all.remove(key);
            }
        }
        let is_archived = |key: &&Key| lines.get(*key).is_some_and(|line| line.is_archived);
        all.into_iter().filter(is_archived).cloned().collect()
    }

    /// Finds the entry of each item that has none yet, or makes up its number.
    pub(super) fn link(
        &mut self,
        entries: &[Short],
        lines: &BTreeMap<Key, Line>,
        links: &mut Links,
    ) -> Result<(), Trouble> {
        let new = self.kept.values();
        let new = new.filter(|item| !links.of.contains_key(&item.key));
        let mut new: Vec<Item> = new.cloned().collect();
        // A copy that somebody makes in the app has the number of the entry in it, too. The first one is the right one.
        new.sort_by(|a, b| (a.made, &a.key).cmp(&(b.made, &b.key)));
        new.retain(|item| !self.is_locked(item));
        let (mut new, others): (Vec<Item>, Vec<Item>) =
            new.into_iter().partition(|item| self.is_own(&item.key));

        new.retain(|item| !self.by_mark(item, entries, links));
        self.by_move(entries, lines, &mut new, links)?;

        let is_free = |entry: &&Short| {
            self.key_of(entry, lines).is_none() && !links.of.values().any(|id| *id == entry.id)
        };
        let mut free: Vec<&Short> = entries.iter().filter(is_free).collect();
        let mut rest = Vec::new();
        for (item, is_own) in new
            .into_iter()
            .map(|item| (item, true))
            .chain(others.into_iter().map(|item| (item, false)))
        {
            let origins = origins(&item, is_own);
            let kind = crate::names::kind(&item.category).0;
            let own = free
                .iter()
                .filter(|entry| origins.contains(&entry.from) && entry.kind == kind);
            let own = own.min_by_key(|entry| (entry.is_deleted, &entry.id));
            match own.map(|own| own.id.clone()) {
                Some(own) => {
                    free.retain(|entry| entry.id != own);
                    links.of.insert(item.key.clone(), own);
                }
                None => rest.push((item, is_own)),
            }
        }

        let (rest, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(_, is_own)| *is_own);
        let rest = rest.into_iter().map(|(item, _)| {
            let theirs = Theirs::of(&item, &Default::default());
            (item, theirs)
        });
        let rest: Vec<(Item, Theirs)> = rest.collect();
        // With the same password first, then the same in everything, and otherwise only if there is no doubt.
        let mut unsure = Vec::new();
        for (item, theirs) in &rest {
            let password = text_of(theirs, field::PASSWORD);
            let has_it = |entry: &Entry| {
                !password.is_empty() && entry.text(field::PASSWORD) == password
                    || entry.has_the_same_content(item)
            };
            let mut own = None;
            for entry in &free {
                let is_alike = is_same_login(entry, item, theirs) || is_same_title(entry, theirs);
                if own.is_some() || !is_alike {
                    continue;
                }
                let is_login = is_same_login(entry, item, theirs);
                let there = self.here.entry(&entry.id)?;
                let is_it = there.is_some_and(|there| match is_login {
                    true => has_it(&there),
                    false => there.has_the_same_content(item),
                });
                own = is_it.then(|| entry.id.clone());
            }
            match own {
                Some(own) => {
                    free.retain(|entry| entry.id != own);
                    links.of.insert(item.key.clone(), own);
                }
                None => unsure.push((item, theirs)),
            }
        }
        for (item, theirs) in &unsure {
            let fits: Vec<&&Short> = free
                .iter()
                .filter(|entry| is_same_login(entry, item, theirs))
                .collect();
            let alike = unsure.iter().filter(|(other, theirs)| {
                fits.iter().any(|entry| is_same_login(entry, other, theirs))
            });
            let id = match fits[..] {
                [one] if alike.count() == 1 => one.id.clone(),
                _ => self.new_id(entries, &item.key),
            };
            links.of.insert(item.key.clone(), id);
        }
        for (item, _) in others {
            let id = self.new_id(entries, &item.key);
            links.of.insert(item.key, id);
        }
        Ok(())
    }

    /// Its entry is there, and this Doma can't read it.
    fn is_locked(&mut self, item: &Item) -> bool {
        let own = id_for(&self.account, &item.key);
        let mark = mark(item).filter(|_| self.is_own(&item.key));
        let is_locked = std::iter::once(own).chain(mark);
        let is_locked = is_locked.into_iter().any(|id| self.locked.contains(&id));
        if is_locked {
            self.outcome.stays.push(doma_keys::one_password::Stay {
                id: None,
                title: item.title.clone(),
                why: doma_keys::one_password::Why::Locked,
            });
        }
        is_locked
    }

    /// An entry that belongs to something else never gets a second item, whatever has happened to that one.
    fn new_id(&self, entries: &[Short], key: &Key) -> Id {
        let mut ids = (1..).map(|number| numbered(&self.account, key, number));
        let is_free = |id: &Id| !entries.iter().any(|entry| entry.id == *id);
        ids.find(is_free)
            .expect("there are more numbers than entries")
    }

    /// Doma has made it out of this entry, and nobody has heard that it arrived. Or the other computer has, and the entry is still on its way:
    /// then it gets the same number here.
    fn by_mark(&self, item: &Item, entries: &[Short], links: &mut Links) -> bool {
        let Some(mut id) = mark(item) else {
            return false;
        };
        let find = |id: &Id| entries.iter().find(|entry| entry.id == *id);
        let mut own = find(&id);
        // It has become one with another entry, which has the item now. Otherwise the item would count as deleted here, and go into the archive.
        let gave_way = own.filter(|own| own.is_deleted);
        let other = gave_way.and_then(|own| links.of.get(&own.item.as_ref()?.1));
        if let Some(other) = other.filter(|other| **other != id) {
            id = other.clone();
            own = find(&id);
        }
        let kind = crate::names::kind(&item.category).0;
        // Somebody has made a copy of the item, or has typed a number.
        let is_gone = |key: &Key| links.gone.iter().any(|(gone, _)| gone == key);
        // Its item before is over, and this one was made as somebody has brought the entry back, here or on the other computer. **Unless it is a
        // copy for another account.** That one has the same number in it, and would bring back what was deleted with a name and a password that
        // aren't its own.
        let before = own.filter(|own| own.item_state != State::There);
        let is_back = before.is_some_and(|own| is_same_account(own, item));
        let mut of = links.of.iter();
        let is_taken = !is_back && of.any(|(key, own)| *own == id && !is_gone(key));
        let is_copy = before.is_some() && !is_back;
        if is_taken || is_copy || own.is_some_and(|own| own.kind != kind) {
            return false;
        }
        // Its item before is gone, and then this one was made.
        links.of.retain(|_, own| *own != id);
        links.gone.retain(|(_, own)| *own != id);
        links.of.insert(item.key.clone(), id);
        true
    }

    /// It has moved to another vault and has another number there. **Also out of a vault that the owner has left out.**
    fn by_move(
        &mut self,
        entries: &[Short],
        lines: &BTreeMap<Key, Line>,
        new: &mut Vec<Item>,
        links: &mut Links,
    ) -> Result<(), Trouble> {
        let mut missing = links.gone.clone();
        missing.extend(entries.iter().filter_map(|entry| {
            let key = self.key_of(entry, lines)?;
            let is_missing = self.known.left_out.contains(key.vault())
                && !self.away.contains_key(key)
                && !self.unread.contains(key.vault());
            (is_missing && !entry.is_deleted).then(|| (key.clone(), entry.id.clone()))
        }));
        for is_sure in [true, false] {
            for at in (0..missing.len()).rev() {
                if new.is_empty() {
                    return Ok(());
                }
                let (_, id) = &missing[at];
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
                    let (old, id) = missing.remove(at);
                    links.of.remove(&old);
                    links.gone.retain(|(key, _)| *key != old);
                    links.of.insert(item.key, id);
                }
            }
        }
        Ok(())
    }

    /// Whether this one has moved into a vault that the owner has left out. It is in use there, so it isn't deleted here.
    pub(super) fn has_left(&mut self, id: &Id, entries: &[Short]) -> Result<bool, Trouble> {
        let own = entries.iter().find(|entry| entry.id == *id);
        let title = own.map(|own| own.title.trim()).unwrap_or_default();
        let has_an_entry = |key: &Key| {
            let mut items = entries.iter().filter_map(|entry| entry.item.as_ref());
            items.any(|(_, own)| own == key)
        };
        let fits = self.away.values().filter(|line| {
            line.title.trim() == title && !line.is_archived && !has_an_entry(&line.key)
        });
        let keys: Vec<Key> = fits.map(|line| line.key.clone()).collect();
        let Some(entry) = self.here.entry(id)?.filter(|_| !keys.is_empty()) else {
            return Ok(false);
        };
        let items = self.get(&keys)?;
        let is_it = |item: &Item| entry.has_become(item, true) || entry.has_become(item, false);
        Ok(items.iter().flatten().any(is_it))
    }
}

/// What an import writes down for it. A file without the numbers of the vaults has only that of the item.
fn origins(item: &Item, is_own: bool) -> Vec<String> {
    let mut all = vec![item.key.origin(), format!("1password:{}", item.key.item())];
    // Everybody can read the public half of a key.
    if is_own {
        all.extend(origin_of(item));
    }
    all
}

/// That of the SSH key in it.
pub(super) fn origin_of(item: &Item) -> Option<String> {
    let mut pieces = item.pieces.iter();
    pieces.find_map(|piece| match piece.sort {
        Sort::PublicKey => origin_of_key(piece.value.as_ref()?.reveal()),
        _ => None,
    })
}

fn text_of<'a>(theirs: &'a Theirs, name: &str) -> &'a str {
    let text = theirs.fields.get(name).and_then(|spot| spot.text.as_ref());
    text.map(Secret::reveal).unwrap_or_default()
}

fn first_host(websites: &[String]) -> String {
    let site = websites.first().map(|site| host(site));
    site.unwrap_or_default().to_ascii_lowercase()
}

fn is_same_login(entry: &Short, item: &Item, theirs: &Theirs) -> bool {
    let site = first_host(&item.websites);
    (&entry.kind, &theirs.kind) == (&Kind::Login, &Kind::Login)
        && !entry.is_deleted
        && !item.is_archived
        && !site.is_empty()
        && !entry.user.is_empty()
        && first_host(&entry.websites) == site
        && entry.user == text_of(theirs, field::USER)
}

/// Also if the entry is deleted, or if neither has a site.
fn is_same_account(entry: &Short, item: &Item) -> bool {
    let theirs = Theirs::of(item, &Default::default());
    let (site, user) = (first_host(&item.websites), text_of(&theirs, field::USER));
    let is_bare = site.is_empty() && user.is_empty();
    (first_host(&entry.websites), entry.user.as_str()) == (site, user)
        && (!is_bare || entry.title == text_of(&theirs, field::TITLE))
}

fn is_same_title(entry: &Short, theirs: &Theirs) -> bool {
    !entry.is_deleted && entry.kind == theirs.kind && entry.title == text_of(theirs, field::TITLE)
}

/// Two entries for the same login.
pub(super) fn are_twins(one: &Short, other: &Short) -> bool {
    let site = first_host(&one.websites);
    one.id != other.id
        && (&one.kind, &other.kind) == (&Kind::Login, &Kind::Login)
        && !site.is_empty()
        && site == first_host(&other.websites)
        && one.user == other.user
}
