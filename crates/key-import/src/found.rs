//! What the readers put together, before it is an entry.

use doma_keys::{Kind, NewEntry, Secret, field};
use jiff::Timestamp;
use zeroize::Zeroizing;

pub struct Found {
    pub kind: Kind,
    /// Where it is from, such as `1password:<vault>/<item>`. Importing the same again changes the entry and makes no second one.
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

/// No name of a field is longer. It stands in front of its value in the window.
const LONGEST_NAME: usize = 80;

impl Found {
    pub fn new(kind: Kind, from: String) -> Found {
        Found {
            kind,
            from,
            fields: Vec::new(),
            earlier: Vec::new(),
            made: 0,
            changed: 0,
        }
    }

    /// Adds a field unless it is empty. A second one by the same name gets a number.
    pub fn add(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        // Sections and fields have names that somebody has typed.
        let name: String = name.chars().filter(|c| !c.is_control()).collect();
        let name: String = name.chars().take(LONGEST_NAME).collect();
        let mut free = name.clone();
        for number in 2.. {
            if !self.has(&free) {
                break;
            }
            free = format!("{name} {number}");
        }
        self.fields.push((free, Zeroizing::new(text.to_owned())));
    }

    /// Takes a one-time code over, if Doma Keys can work with it. Otherwise it stays as a hidden field, and `remarks` says so.
    pub fn add_code(&mut self, text: &str, shown: &str, remarks: &mut Vec<String>) {
        match doma_keys::Code::parse(text) {
            _ if text.is_empty() => {}
            Ok(_) if !self.has(field::CODE) => self.add(field::CODE, text),
            Ok(_) => self.add(&format!("{}One-time code", field::HIDDEN), text),
            Err(_) => {
                self.add(&format!("{}One-time code", field::HIDDEN), text);
                remarks.push(format!(
                    "{shown}: Doma Keys can't work out its one-time codes. Their secret is kept as a hidden field."
                ));
            }
        }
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
        let mut entry = NewEntry::new(self.kind, "");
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

/// A name from a file for the screen. Whoever shows it cleans it, too.
pub fn short(text: &str) -> String {
    let clean = text.chars().filter(|c| !c.is_control());
    clean.take(60).collect()
}
