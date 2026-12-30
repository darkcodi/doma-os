//! What the readers put together, before it is an entry.

use doma_keys::{Kind, NewEntry, Secret, field};
use jiff::Timestamp;
use zeroize::Zeroizing;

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

#[derive(Debug, Default)]
pub struct Import {
    pub found: Vec<Found>,
    pub left_out: Vec<String>,
}

impl Found {
    pub fn new(kind: &str, from: String) -> Found {
        Found {
            kind: kind.into(),
            from,
            ..Found::default()
        }
    }

    /// Adds a field unless it is empty. A second one by the same name gets a number.
    pub fn add(&mut self, name: &str, text: &str) {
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

    pub fn has(&self, name: &str) -> bool {
        self.fields.iter().any(|(field, _)| field == name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let field = self.fields.iter().find(|(field, _)| field == name);
        field.map(|(_, text)| text.as_str())
    }

    pub fn entry(self) -> NewEntry {
        let time = |seconds: u64| {
            let seconds = i64::try_from(seconds).ok().filter(|seconds| *seconds > 0)?;
            Timestamp::from_second(seconds).ok()
        };
        let mut entry = NewEntry::new(Kind::parse(&self.kind), "");
        for (name, text) in self.fields {
            entry = entry.with_secret(&name, Secret::from(text));
        }
        entry = entry.with(field::FROM, &self.from);
        let earlier = self.earlier.into_iter();
        entry.earlier = earlier
            .map(|(name, text, until)| (name, Secret::from(text), time(until).unwrap_or_default()))
            .collect();
        entry.made = time(self.made);
        entry.changed = time(self.changed);
        entry
    }
}
