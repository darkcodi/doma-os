//! Reads what other programs have saved: 1Password, tables of browsers and other password managers, `.env` files and
//! SSH keys.
//!
//! Nothing here opens a file, so the caller can read one from a stranger where nothing else is within reach.

mod csv;
mod env;
mod onepux;
mod ssh;

pub use csv::table;
pub use env::env;
pub use onepux::onepux;
pub use ssh::{SshKey, ssh_key};

use crate::entry::{Entry, Stamp};
use crate::{Result, Vault};
use zeroize::Zeroizing;

/// An entry that isn't in the vault yet.
#[derive(Clone, Default)]
pub struct Found {
    pub kind: String,
    /// Where it is from, such as `1password:<id>`. Importing the same again changes the entry and makes no second one.
    pub from: String,
    pub fields: Vec<(String, Zeroizing<String>)>,
    /// Earlier values, with the second since 1970 when each of them stopped to count.
    pub earlier: Vec<(String, Zeroizing<String>, u64)>,
    /// Seconds since 1970, or 0.
    pub made: u64,
    pub changed: u64,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.fields.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Found")
            .field("kind", &self.kind)
            .field("fields", &names)
            .finish_non_exhaustive()
    }
}

/// What a file has.
#[derive(Debug, Default)]
pub struct Import {
    pub found: Vec<Found>,
    /// What Doma Keys can't take over, in words.
    pub left_out: Vec<String>,
}

/// What came of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub new: usize,
    pub changed: usize,
    pub same: usize,
}

impl Found {
    fn new(kind: &str, from: String) -> Found {
        Found {
            kind: kind.into(),
            from,
            ..Found::default()
        }
    }

    /// Adds a field unless it is empty. A second one by the same name gets a number.
    fn add(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let taken = |fields: &[(String, Zeroizing<String>)], name: &str| {
            fields.iter().any(|(field, _)| field == name)
        };
        let mut free = name.to_owned();
        for number in 2.. {
            if !taken(&self.fields, &free) {
                break;
            }
            free = format!("{name} {number}");
        }
        self.fields.push((free, Zeroizing::new(text.to_owned())));
    }

    fn has(&self, name: &str) -> bool {
        self.fields.iter().any(|(field, _)| field == name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let field = self.fields.iter().find(|(field, _)| field == name);
        field.map(|(_, text)| text.as_str())
    }
}

impl Vault {
    /// Puts everything into the vault. What came from the same place before is changed, and keeps its earlier values.
    pub fn import(&mut self, found: &[Found], now: u64) -> Result<Imported> {
        let mut done = Imported::default();
        let mut new = Vec::new();
        for found in found {
            let there = self
                .entries()
                .find(|(_, entry)| {
                    entry.deleted().is_none() && entry.get("from") == Some(&found.from)
                })
                .map(|(name, entry)| (name.to_owned(), entry.clone()));
            let Some((name, old)) = there else {
                new.push(self.entry_of(found, now));
                continue;
            };
            let same = |field: &(String, Zeroizing<String>)| {
                let (name, text) = field;
                let earlier = old.earlier(name).iter();
                // What was changed here in the meantime is newer than the file.
                old.get(name) == Some(text)
                    || earlier.into_iter().any(|v| v.text.as_deref() == Some(text))
            };
            let new: Vec<_> = found.fields.iter().filter(|field| !same(field)).collect();
            if new.is_empty() {
                done.same += 1;
                continue;
            }
            self.change(&name, now, |entry, at| {
                for (field, text) in new {
                    entry.set(field, Some(text), at.clone());
                }
            })?;
            done.changed += 1;
        }
        done.new = self.add_all(new)?.len();
        Ok(done)
    }

    fn entry_of(&self, found: &Found, now: u64) -> Entry {
        let at = |seconds: u64| Stamp {
            // A program could name any time. One that is still to come would win over every change.
            time: match seconds.saturating_mul(1000) {
                0 => now,
                time => time.min(now),
            },
            by: "import".into(),
        };
        let mut entry = Entry::new(&found.kind, at(found.made));
        for (name, text) in &found.fields {
            entry.put(name, Some(text), at(found.changed));
        }
        entry.put("from", Some(&found.from), at(found.changed));
        for (name, text, until) in &found.earlier {
            // Before the value that counts, whatever the other program says.
            let mut earlier = at((*until).max(1));
            let newest = at(found.changed).time.saturating_sub(1);
            earlier.time = earlier.time.min(newest);
            entry.put(name, Some(text), earlier);
        }
        entry
    }
}
