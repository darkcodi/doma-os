//! One entry, such as a login, and how two versions of it become one.
//!
//! Each field remembers when it got its value and on which computer, and keeps its earlier ones. So two computers that
//! changed the same entry without knowing of each other never lose anything: another field each, and both changes count.
//! The same field, and the newer value counts, with the other one right behind it in **Earlier values**.
//!
//! [`Entry::merge`] gives the same result in whatever order and however often versions arrive. Nobody has to know what
//! the two computers had in common before.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroize;

/// A field keeps so many values, the one that counts among them.
pub const MOST_VALUES: usize = 11;
/// So long, a deleted entry can come back, in milliseconds.
pub const KEPT_DELETED: u64 = 30 * 24 * 60 * 60 * 1000;

/// When something was changed, and on which computer. The later one counts, and the name decides between equal times.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stamp {
    /// Milliseconds since 1970.
    pub time: u64,
    pub by: String,
}

/// What a field had at some time.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Value {
    pub at: Stamp,
    /// `None` if the field was taken away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Value")
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// Whether it was deleted, or brought back after that.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Deleted {
    at: Stamp,
    is: bool,
}

/// A login, a key, a token, a project or a note.
///
/// Fields have names such as `user`, `password` or `env/DATABASE_URL`. An older Doma keeps those that it doesn't know,
/// so that a newer one on the other computer still finds them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub kind: String,
    pub made: Stamp,
    /// The newest value first.
    fields: BTreeMap<String, Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<Deleted>,
    /// The owner had Doma forget everything from before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forgotten: Option<Stamp>,
    /// What only a newer Doma understands.
    #[serde(flatten)]
    more: BTreeMap<String, serde_json::Value>,
}

impl Entry {
    pub fn new(kind: &str, at: Stamp) -> Entry {
        Entry {
            kind: kind.into(),
            made: at,
            fields: BTreeMap::new(),
            deleted: None,
            forgotten: None,
            more: BTreeMap::new(),
        }
    }

    /// The time for a change that is made now. Later than everything in the entry, even if the clock of the other
    /// computer is ahead. Otherwise a change that somebody has just made wouldn't count.
    pub fn next(&self, now: u64, by: &str) -> Stamp {
        let newest = self.newest().map_or(0, |at| at.time + 1);
        Stamp {
            time: now.max(newest),
            by: by.into(),
        }
    }

    fn newest(&self) -> Option<&Stamp> {
        let values = self.fields.values().flatten().map(|value| &value.at);
        values
            .chain(self.deleted.as_ref().map(|deleted| &deleted.at))
            .chain(&self.forgotten)
            .max()
    }

    pub fn get(&self, field: &str) -> Option<&str> {
        self.fields.get(field)?.first()?.text.as_deref()
    }

    /// The names of all fields that have a value.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let there = self.fields.iter();
        there
            .filter(|(_, values)| values.first().is_some_and(|value| value.text.is_some()))
            .map(|(name, _)| name.as_str())
    }

    /// What the field had before, the newest first.
    pub fn earlier(&self, field: &str) -> &[Value] {
        match self.fields.get(field).map(Vec::as_slice) {
            Some([_, earlier @ ..]) => earlier,
            _ => &[],
        }
    }

    /// When the value that counts was set.
    pub fn since(&self, field: &str) -> Option<&Stamp> {
        self.fields.get(field)?.first().map(|value| &value.at)
    }

    /// Changes a field, or takes it away. Nothing happens if it says the same already.
    pub fn set(&mut self, field: &str, text: Option<&str>, at: Stamp) {
        if self.get(field) == text {
            return;
        }
        self.put(field, text, at);
    }

    /// The same for a value from another program, which may be an earlier one.
    pub fn put(&mut self, field: &str, text: Option<&str>, at: Stamp) {
        let value = Value {
            at,
            text: text.map(Into::into),
        };
        let values = self.fields.entry(field.into()).or_default();
        values.push(value);
        in_order(values);
    }

    pub fn delete(&mut self, at: Stamp) {
        self.deleted = Some(Deleted { at, is: true });
    }

    pub fn bring_back(&mut self, at: Stamp) {
        self.deleted = Some(Deleted { at, is: false });
    }

    /// Since when it is deleted. An entry that somebody has changed after that on the other computer is there again.
    pub fn deleted(&self) -> Option<&Stamp> {
        let deleted = self.deleted.as_ref().filter(|deleted| deleted.is)?;
        let changed = self.fields.values().flatten().any(|v| v.at > deleted.at);
        (!changed).then_some(&deleted.at)
    }

    /// Keeps only what counts now.
    pub fn forget_earlier(&mut self, at: Stamp) {
        for values in self.fields.values_mut() {
            values.truncate(1);
            // What counts has to survive the rule below, on both computers.
            for value in values {
                value.at = at.clone();
            }
        }
        self.forgotten = Some(at);
    }

    /// Both versions as one.
    pub fn merge(&self, other: &Entry) -> Entry {
        let mut both = self.clone();
        both.made = self.made.clone().min(other.made.clone());
        for (name, values) in &other.fields {
            let mine = both.fields.entry(name.clone()).or_default();
            mine.extend(values.iter().cloned());
        }
        both.deleted = self.deleted.clone().max(other.deleted.clone());
        both.forgotten = self.forgotten.clone().max(other.forgotten.clone());
        if other.newest() > self.newest() {
            both.kind.clone_from(&other.kind);
            both.more.extend(other.more.clone());
        } else {
            both.more = other.more.clone();
            both.more.extend(self.more.clone());
        }
        let floor = both.forgotten.clone();
        both.fields.retain(|_, values| {
            values.retain(|value| floor.as_ref().is_none_or(|floor| value.at >= *floor));
            in_order(values);
            !values.is_empty()
        });
        both
    }

    /// Lets go of what was deleted long ago. That it is deleted stays, or a computer that was off for months would
    /// bring it back.
    pub fn tidy(&mut self, now: u64) {
        if self
            .deleted()
            .is_some_and(|at| at.time + KEPT_DELETED < now)
        {
            self.fields.clear();
        }
    }
}

fn in_order(values: &mut Vec<Value>) {
    values.sort_by(|a, b| b.cmp(a));
    values.dedup();
    values.truncate(MOST_VALUES);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: u64, by: &str) -> Stamp {
        Stamp {
            time,
            by: by.into(),
        }
    }

    fn login() -> Entry {
        let mut login = Entry::new("login", at(1, "pc"));
        login.set("title", Some("GitHub"), at(1, "pc"));
        login.set("password", Some("one"), at(1, "pc"));
        login
    }

    #[test]
    fn two_fields_on_two_computers_both_count() {
        let (mut pc, mut laptop) = (login(), login());
        pc.set("password", Some("two"), at(5, "pc"));
        laptop.set("note", Some("work"), at(4, "laptop"));
        let both = pc.merge(&laptop);
        assert_eq!(both, laptop.merge(&pc));
        assert_eq!(both.get("password"), Some("two"));
        assert_eq!(both.get("note"), Some("work"));
    }

    #[test]
    fn the_same_field_keeps_both_values() {
        let (mut pc, mut laptop) = (login(), login());
        pc.set("password", Some("from the pc"), at(5, "pc"));
        laptop.set("password", Some("from the laptop"), at(6, "laptop"));
        let both = pc.merge(&laptop);
        assert_eq!(both.get("password"), Some("from the laptop"));
        let earlier = both.earlier("password").iter();
        let earlier: Vec<_> = earlier.map(|value| value.text.as_deref()).collect();
        assert_eq!(earlier, [Some("from the pc"), Some("one")]);
    }

    #[test]
    fn a_clock_that_is_wrong_doesnt_undo_a_change() {
        let mut entry = login();
        // The laptop thinks that it is next year.
        entry.set("password", Some("two"), entry.next(1_000_000, "laptop"));
        entry.set("password", Some("three"), entry.next(5_000, "pc"));
        assert_eq!(entry.get("password"), Some("three"));
        assert_eq!(entry.since("password"), Some(&at(1_000_001, "pc")));
    }

    #[test]
    fn deleted_stays_deleted_unless_somebody_changes_it() {
        let (mut pc, old) = (login(), login());
        pc.delete(at(10, "pc"));
        assert!(pc.merge(&old).deleted().is_some());
        let mut laptop = login();
        laptop.set("password", Some("two"), at(11, "laptop"));
        let both = pc.merge(&laptop);
        assert!(both.deleted().is_none());
        assert_eq!(both.get("title"), Some("GitHub"));

        // After 30 days its content is gone, also if a computer comes along that still has it.
        let late = 11 + KEPT_DELETED;
        pc.tidy(late);
        assert_eq!(pc.names().count(), 0);
        let mut again = pc.merge(&old);
        again.tidy(late);
        assert_eq!(again, pc);
        // A change on a laptop that was away for so long brings back all of it, not only the changed field.
        let mut back = pc.merge(&laptop);
        back.tidy(late);
        assert_eq!(back.get("title"), Some("GitHub"));

        pc = login();
        pc.delete(at(10, "pc"));
        pc.bring_back(at(12, "pc"));
        assert!(pc.merge(&old).deleted().is_none());
    }

    #[test]
    fn forgotten_values_dont_come_back() {
        let old = login();
        let mut entry = login();
        entry.set("password", Some("two"), at(5, "pc"));
        entry.forget_earlier(at(6, "pc"));
        let both = entry.merge(&old);
        assert!(both.earlier("password").is_empty());
        assert_eq!(both.get("password"), Some("two"));
        assert_eq!(both.get("title"), Some("GitHub"));
    }

    #[test]
    fn a_newer_doma_loses_nothing_to_an_older_one() {
        let text = r#"{"kind":"login","made":{"time":1,"by":"pc"},"fields":{"hologram":[{"at":{"time":1,"by":"pc"},
            "text":"x"}]},"shared-with":["sam"]}"#;
        let newer: Entry = serde_json::from_str(text).unwrap();
        let mut older = newer.clone();
        older.set("title", Some("T"), at(9, "laptop"));
        let text = serde_json::to_string(&older).unwrap();
        assert!(text.contains("shared-with") && text.contains("hologram"));
    }

    /// Whatever two computers do, in whatever order they hear of it, they end up with the same.
    #[test]
    fn order_and_repetition_dont_matter() {
        let mut random = 7u64;
        let mut next = |below: u64| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (random >> 33) % below
        };
        for _ in 0..2_000 {
            let versions: Vec<Entry> = (0..3)
                .map(|computer| {
                    let mut entry = login();
                    for _ in 0..next(20) {
                        let when = at(2 + next(12), &format!("c{computer}"));
                        // One computer never gives the same time to two changes.
                        let when = entry.next(when.time, &when.by);
                        match next(8) {
                            0 => entry.delete(when),
                            1 => entry.bring_back(when),
                            2 => entry.forget_earlier(when),
                            3 => entry.set("note", None, when),
                            n => entry.set(
                                ["password", "note"][n as usize % 2],
                                Some(&next(99).to_string()),
                                when,
                            ),
                        }
                    }
                    entry
                })
                .collect();
            let [a, b, c] = versions.as_slice() else {
                unreachable!()
            };
            assert_eq!(a.merge(b), b.merge(a));
            assert_eq!(a.merge(a), *a);
            assert_eq!(a.merge(b).merge(c), a.merge(&b.merge(c)));
            assert_eq!(a.merge(b).merge(b), a.merge(b));
        }
    }
}
