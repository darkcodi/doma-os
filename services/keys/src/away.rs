//! What stays in memory while the screen is locked: the names of all SSH keys, and the entries that a permission of the guard still covers,
//! until that ends. So agents work on, and nobody can use, see or ask for anything else.

use crate::core::Open;
use crate::travel::Held;
use doma_guard::Grant;
use doma_keys::{Id, Kind, Row, Secret, Used, entry_of, is_secret};
use jiff::Timestamp;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Away {
    /// Without a secret. An SSH agent that suddenly has no key makes `ssh` tell somebody that theirs is wrong.
    pub keys: Vec<Row>,
    covered: BTreeMap<Id, Covered>,
    /// What gets into `here.sealed` once it is open again.
    pub used: BTreeMap<Id, Used>,
    pub took: BTreeMap<String, Id>,
    pub takes: BTreeMap<String, Id>,
    /// What is ready for the repository.
    pub travel: Held,
}

struct Covered {
    row: Row,
    values: BTreeMap<String, Secret>,
    until: Timestamp,
}

/// Until when each entry is covered. Passwords of apps have no number in there, and they have a key of their own.
fn covers(allowed: &[Grant]) -> BTreeMap<Id, Timestamp> {
    let mut covers = BTreeMap::new();
    for grant in allowed {
        // `minutes: 0` is never covered, and nothing without a sort of use is ever allowed for a while.
        if let Some((id, Some(_))) = entry_of(&grant.item) {
            let until = covers.entry(id).or_insert(grant.until);
            *until = grant.until.max(*until);
        }
    }
    covers
}

impl Away {
    pub fn of(open: &Open, allowed: &[Grant]) -> Away {
        let rows = open.rows();
        let rows = rows.into_iter().filter(|row| row.deleted.is_none());
        let (keys, others): (Vec<Row>, Vec<Row>) = rows.partition(|row| row.kind == Kind::SshKey);
        let covers = covers(allowed);
        let all = keys.iter().chain(&others);
        let covered = all
            .filter(|row| row.kind.is_for_programs())
            .filter_map(|row| {
                let until = *covers.get(&row.id)?;
                let covered = Covered {
                    row: row.clone(),
                    values: open.values(&row.id),
                    until,
                };
                Some((row.id.clone(), covered))
            });
        Away {
            covered: covered.collect(),
            takes: open.here.takes.clone(),
            keys,
            ..Away::default()
        }
    }

    /// Lets go of what nobody may use any more. Later permissions add nothing, because it is closed.
    pub fn only(&mut self, allowed: &[Grant]) {
        let covers = covers(allowed);
        self.covered.retain(|id, covered| match covers.get(id) {
            Some(until) => {
                covered.until = *until;
                true
            }
            None => false,
        });
    }

    /// When the first of them ends.
    pub fn next_end(&self) -> Option<Timestamp> {
        self.covered.values().map(|covered| covered.until).min()
    }

    pub fn rows(&self) -> Vec<Row> {
        let is_key = |row: &&Row| row.kind == Kind::SshKey;
        let others = self.covered.values().map(|covered| &covered.row);
        let others = others.filter(|row| !is_key(row));
        self.keys.iter().chain(others).cloned().collect()
    }

    /// Only of what is covered.
    pub fn row(&self, id: &Id) -> Option<&Row> {
        self.covered.get(id).map(|covered| &covered.row)
    }

    /// One of the SSH keys, whose names are no secret.
    pub fn name(&self, id: &Id) -> Option<&Row> {
        self.keys.iter().find(|row| row.id == *id)
    }

    pub fn value(&self, id: &Id, field: &str) -> Option<&Secret> {
        self.covered.get(id)?.values.get(field)
    }
}

impl Open {
    /// Every field of an entry with its value.
    fn values(&self, id: &Id) -> BTreeMap<String, Secret> {
        let Some(entry) = self.vault.get(&crate::core::path(id)) else {
            return BTreeMap::new();
        };
        let value = |name: &str| Some((name.to_owned(), Secret::new(entry.get(name)?)));
        entry.names().filter_map(value).collect()
    }
}

/// For the shelf: whoever starts this service again while the screen is locked still knows the names of the keys.
pub fn names(keys: &[Row]) -> Vec<u8> {
    debug_assert!(keys.iter().all(|row| {
        is_secret(&row.kind, doma_keys::field::PRIVATE_KEY) && row.passkeys.is_empty()
    }));
    serde_json::to_vec(keys).unwrap_or_default()
}
