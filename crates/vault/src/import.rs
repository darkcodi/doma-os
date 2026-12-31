//! Many entries at once, as `doma-key-import` reads them out of a file.
//!
//! **Bringing the same file again changes and doubles nothing,** and neither does another file with the same logins, such as the table of a
//! browser after an export of 1Password. What the owner has changed or deleted here in the meantime stays like that.

use crate::entry::{Entry, ITEM, Stamp};
use crate::{Error, Result, Vault};
use doma_keys::{Kind, NewEntry, Secret, field, host};
use jiff::Timestamp;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Who has made a change, for **Earlier values**. The same on every computer, so the same file on two of them makes the same entries.
const BY: &str = "import";

/// The other computers refuse a set with more than 20,000 files, and a file of more than 1 MB. So nothing comes in that could never travel.
const MOST: usize = 15_000;
const LARGEST: usize = 512 << 10;

/// What came of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub new: usize,
    pub changed: usize,
    pub same: usize,
    /// The owner has deleted these here, so they stay deleted.
    pub deleted: usize,
    /// So many entries of an encrypted copy don't open.
    pub unread: usize,
    /// The names of the changed ones.
    pub touched: Vec<String>,
}

/// Finds the entry that a new one belongs to. Passwords are in here only as checksums.
#[derive(Default)]
struct Index {
    from: HashMap<(String, String), Vec<String>>,
    same: HashMap<[u8; 32], Vec<String>>,
}

/// The program that gives numbers to its entries: `1password` or `firefox`. A table has none, and there we make one up out of what the row
/// says.
fn numbered(from: &str) -> Option<&str> {
    let (program, _) = from.split_once(':')?;
    (program != "table").then_some(program)
}

/// Checksums of what makes two entries the same thing, wherever they come from: site, name and password, or the key itself. One for each site
/// of a login and the first one first, because a browser has another login for each of them.
fn identities<'a>(
    kind: &str,
    names: impl Iterator<Item = &'a str>,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Vec<[u8; 32]> {
    let some = |name| get(name).filter(|text: &&str| !text.is_empty());
    let sum = |parts: [&str; 3]| -> [u8; 32] {
        let mut sum = Sha256::new_with_prefix(kind);
        for part in parts {
            sum.update([0]);
            sum.update(part.len().to_be_bytes());
            sum.update(part);
        }
        sum.finalize().into()
    };
    match (
        Kind::parse(kind),
        some(field::PASSWORD),
        some(field::PUBLIC_KEY),
    ) {
        (Kind::Login, Some(password), _) => {
            let user = some(field::USER).unwrap_or_default();
            let is_site = |name: &&str| {
                let rest = name.strip_prefix(field::WEBSITE);
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            };
            let sites = names.filter(is_site).filter_map(some);
            // Somebody has typed it in large letters, and a browser never does.
            let sites = sites.map(|site| host(site).to_ascii_lowercase());
            sites.map(|site| sum([&site, user, password])).collect()
        }
        // Without the comment behind it.
        (Kind::SshKey, _, Some(line)) => {
            let mut words = line.split_whitespace();
            let key = words.next().zip(words.next());
            key.map(|(kind, key)| sum([kind, key, ""]))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

impl Index {
    fn add(&mut self, name: &str, entry: &Entry) {
        // Also where it was from before: an item that moves to another vault gets another number, and an older file has the first one.
        let earlier = entry.earlier(field::FROM).iter();
        let earlier = earlier.filter_map(|value| value.text.as_deref());
        let mut origins: BTreeSet<String> = entry
            .get(field::FROM)
            .into_iter()
            .chain(earlier)
            .filter(|from| !from.is_empty())
            .map(Into::into)
            .collect();
        // An entry that stays the same as an item of 1Password can come from anywhere. The item is `<account>/<vault>/<number>`.
        let item = entry.elsewhere(ITEM);
        if let Some((_, item)) = item.and_then(|item| item.text.split_once('/')) {
            origins.insert(format!("1password:{item}"));
        }
        for from in origins {
            let from = (entry.kind.clone(), from);
            self.from.entry(from).or_default().push(name.into());
        }
        // The owner's own key goes away with its file after this, and somebody else can change the one in a shared vault.
        let is_theirs = entry.kind == Kind::SshKey.as_str() && entry.get(field::SHARED).is_some();
        let same = identities(&entry.kind, entry.names(), |name| entry.get(name));
        for same in same.into_iter().filter(|_| !is_theirs) {
            self.same.entry(same).or_default().push(name.into());
        }
    }
}

impl Vault {
    /// Puts everything into the vault, or nothing if the disk is full. What came from the same place before is changed, and keeps its
    /// earlier values.
    pub fn import(&mut self, entries: &[NewEntry], now: u64) -> Result<Imported> {
        let mut index = Index::default();
        for (name, entry) in self.entries() {
            index.add(name, entry);
        }
        let there = self.entries().count();
        let mut done = Imported::default();
        // New ones and changed ones, by their names.
        let mut work: BTreeMap<String, Entry> = BTreeMap::new();
        for new in entries {
            // Passwords of apps have a place of their own, and nobody here knows what else a newer Doma has.
            let size: usize = new.fields.iter().map(|(_, text)| text.reveal().len()).sum();
            if matches!(new.kind, Kind::App | Kind::Other(_)) || size > LARGEST {
                return Err(Error::Other(
                    "There is something in this import that Doma Keys can't keep.".into(),
                ));
            }
            let from = new.plain(field::FROM);
            let own = |name: &String| work.get(name).or_else(|| self.get(name));
            let is_there = |name: &&String| own(name).is_some_and(|own| own.deleted().is_none());
            let by_from = index
                .from
                .get(&(new.kind.as_str().to_owned(), from.to_owned()));
            let by_from = by_from.map_or(&[][..], Vec::as_slice);
            let names = new.fields.iter().map(|(name, _)| name.as_str());
            let same = identities(new.kind.as_str(), names, |name| {
                new.get(name).map(Secret::reveal)
            });
            let same = same.iter().filter_map(|same| index.same.get(same));
            let same: Vec<&String> = same.flatten().collect();
            let one_of_from = by_from.iter().find(is_there);
            let one_of_same = same.iter().copied().filter(is_there).find(|name| {
                // A program that has two entries with the same password means two.
                let theirs = own(name).and_then(|own| own.get(field::FROM));
                let item = own(name).and_then(|own| own.elsewhere(ITEM));
                match numbered(from) {
                    None => true,
                    Some("1password") if item.is_some() => false,
                    program => theirs.and_then(numbered) != program || theirs == Some(from),
                }
            });
            // The number of a table is made of its title, so what is in the row says more.
            let found = match numbered(from) {
                Some(_) => one_of_from.or(one_of_same),
                None => one_of_same.or(one_of_from),
            };
            let Some(name) = found.cloned() else {
                if !by_from.is_empty() {
                    done.deleted += 1;
                    continue;
                }
                if there + done.new >= MOST {
                    return Err(Error::Other(
                        "These are too many entries for Doma Keys.".into(),
                    ));
                }
                let (name, entry) = (Vault::new_name()?, entry_of(new, now));
                index.add(&name, &entry);
                work.insert(name, entry);
                done.new += 1;
                continue;
            };
            // The file of a key says nothing about it but the key, so it doesn't get another name because of its file.
            let is_only_a_key = new.kind == Kind::SshKey && new.changed.is_none();
            let is_own = by_from.contains(&name) && !is_only_a_key;
            let Some(old) = own(&name) else { continue };
            let mut entry = old.clone();
            take_in(&mut entry, new, is_own, now);
            if entry == *old {
                done.same += 1;
                continue;
            }
            let was_there = self.get(&name).is_some() && !done.touched.contains(&name);
            match was_there {
                true => {
                    done.changed += 1;
                    done.touched.push(name.clone());
                }
                // The same thing twice in one file.
                false => done.same += 1,
            }
            work.insert(name, entry);
        }
        self.put_all(work)?;
        Ok(done)
    }
}

/// Changes an entry that is there. If it is from somewhere else (`is_own` is false), it only gets what it doesn't have yet.
fn take_in(entry: &mut Entry, new: &NewEntry, is_own: bool, now: u64) {
    let had = |entry: &Entry, name: &str, text: &Secret| {
        let earlier = entry.earlier(name).iter();
        let mut earlier = earlier.filter_map(|value| value.text.as_deref());
        entry.get(name) == Some(text.reveal()) || earlier.any(|text_of| text_of == text.reveal())
    };
    for (name, text) in &new.fields {
        let is_new_field = entry.since(name).is_none();
        // A real number is worth more than one that we made up for a table.
        let is_better = name == field::FROM
            && numbered(text.reveal()).is_some()
            && entry.get(name).and_then(numbered).is_none();
        // What was there before the last change here isn't news.
        if had(entry, name, text) || !is_own && !is_new_field && !is_better {
            continue;
        }
        let told = new.changed.and_then(milliseconds);
        let newest = entry.since(name).map_or(0, |at| at.time);
        let at = match told {
            // The file is older than what is here. Its value isn't lost, and it doesn't count.
            Some(told) if told < newest => stamp(told),
            _ => entry.next(now, BY),
        };
        entry.put(name, Some(text.reveal()), at);
    }
    if !is_own {
        return;
    }
    for (name, text, until) in &new.earlier {
        if !had(entry, name, text) {
            let gone = new.changed.and_then(milliseconds).unwrap_or(now);
            put_earlier(entry, name, text, *until, gone.min(now));
        }
    }
}

/// A value from before. **It never becomes the one that counts:** if the file has none for this field, somebody has taken it away there, at
/// the time `gone`.
fn put_earlier(entry: &mut Entry, name: &str, text: &Secret, until: Timestamp, gone: u64) {
    if entry.since(name).is_none() {
        entry.put(name, None, stamp(gone));
    }
    let newest = entry.since(name).map_or(gone, |at| at.time);
    let until = milliseconds(until).unwrap_or(1);
    // Whatever time the other program says.
    entry.put(
        name,
        Some(text.reveal()),
        stamp(until.min(newest.saturating_sub(1))),
    );
}

fn milliseconds(time: Timestamp) -> Option<u64> {
    u64::try_from(time.as_millisecond()).ok()
}

fn stamp(time: u64) -> Stamp {
    Stamp {
        time: time.max(1),
        by: BY.into(),
    }
}

fn entry_of(new: &NewEntry, now: u64) -> Entry {
    // A file can name any time. One that is still to come would win over every change.
    let at = |time: Option<Timestamp>| match time {
        None => stamp(now),
        Some(time) => stamp(milliseconds(time).unwrap_or(1).min(now)),
    };
    let mut entry = Entry::new(new.kind.as_str(), at(new.made));
    for (name, text) in &new.fields {
        entry.put(name, Some(text.reveal()), at(new.changed));
    }
    for (name, text, until) in &new.earlier {
        put_earlier(&mut entry, name, text, *until, at(new.changed).time);
    }
    entry
}
