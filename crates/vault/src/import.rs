//! Many entries at once, as `doma-key-import` reads them out of a file.

use crate::entry::{Entry, Stamp};
use crate::{Result, Vault};
use doma_keys::{NewEntry, Secret, field};
use jiff::Timestamp;

/// What came of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub new: usize,
    pub changed: usize,
    pub same: usize,
    /// The owner has deleted these here, so they stay deleted.
    pub deleted: usize,
}

impl Vault {
    /// Puts everything into the vault. What came from the same place before is changed, and keeps its earlier values.
    pub fn import(&mut self, entries: &[NewEntry], now: u64) -> Result<Imported> {
        let mut done = Imported::default();
        let mut new = Vec::new();
        for entry in entries {
            let from = entry.plain(field::FROM);
            let is_same = |old: &Entry| {
                !from.is_empty()
                    && old.get(field::FROM) == Some(from)
                    && old.kind == entry.kind.as_str()
            };
            let same = || self.entries().filter(|(_, old)| is_same(old));
            let was_there = same().next().is_some();
            let there = same()
                .find(|(_, old)| old.deleted().is_none())
                .map(|(name, old)| (name.to_owned(), old.clone()));
            let Some((name, old)) = there else {
                match was_there {
                    true => done.deleted += 1,
                    false => new.push(self.entry_of(entry, now)),
                }
                continue;
            };
            let knows = |field: &(String, Secret)| {
                let (name, text) = field;
                let earlier = old.earlier(name).iter();
                // What was changed here in the meantime is newer than the file.
                old.get(name) == Some(text.reveal())
                    || earlier
                        .into_iter()
                        .any(|v| v.text.as_deref() == Some(text.reveal()))
            };
            let new: Vec<_> = entry.fields.iter().filter(|field| !knows(field)).collect();
            if new.is_empty() {
                done.same += 1;
                continue;
            }
            self.change(&name, now, |entry, at| {
                for (field, text) in new {
                    entry.set(field, Some(text.reveal()), at.clone());
                }
            })?;
            done.changed += 1;
        }
        done.new = self.add_all(new)?.len();
        Ok(done)
    }

    fn entry_of(&self, new: &NewEntry, now: u64) -> Entry {
        let at = |time: Option<Timestamp>| Stamp {
            // A program could name any time. One that is still to come would win over every change.
            time: match time.map(|time| u64::try_from(time.as_millisecond()).unwrap_or(1)) {
                None => now,
                Some(time) => time.clamp(1, now),
            },
            by: "import".into(),
        };
        let mut entry = Entry::new(new.kind.as_str(), at(new.made));
        for (name, text) in &new.fields {
            entry.put(name, Some(text.reveal()), at(new.changed));
        }
        for (name, text, until) in &new.earlier {
            // Before the value that counts, whatever the other program says.
            let mut earlier = at(Some(*until));
            let newest = at(new.changed).time.saturating_sub(1);
            earlier.time = earlier.time.min(newest);
            entry.put(name, Some(text.reveal()), earlier);
        }
        entry
    }
}
