//! [`doma_keys::Core`] on top of `doma-vault` and the guard: the only place where an entry is opened. Package 1.
//!
//! [`Open`] is what is in memory while it is open. `core` has it behind a lock, and lends it to `travel.rs` and `checks.rs` for one request
//! at a time. **Neither of them may wait for the owner or the network meanwhile,** or everything else would stand still.

use doma_keys::{Hint, Id, Kind, Row, Secret, Used};
use doma_vault::{Entry, Vault};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    /// How often a password was in the leaks of others, with the time of the value that was looked up.
    pub leaked: BTreeMap<String, (Timestamp, u32)>,
    /// *Only I can read this repository.*
    pub only_i_read_it: bool,
    pub draft: Option<Secret>,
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

fn time(at: &doma_vault::Stamp) -> Timestamp {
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
        Some(Row {
            changed: since.map_or(made, time),
            deleted: entry.deleted().map(time),
            used: self.here.used.get(id.as_str()).cloned(),
            ..Row::of(id.clone(), &kind, &names, get, made)
        })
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
        let (set, state) = (folder.path().join("set"), folder.path().join("state"));
        std::fs::create_dir_all(&state).unwrap();
        let words = doma_secrets::RecoveryKey::generate();
        let mut vault = Vault::set_up(&set, &state, "pc", &words).unwrap();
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
