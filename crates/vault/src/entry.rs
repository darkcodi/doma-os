//! One entry, such as a login, and how two versions of it become one.
//!
//! Each field remembers when it got its value and on which computer, and keeps its earlier ones. So two computers that
//! changed the same entry without knowing of each other never lose anything: another field each, and both changes count.
//! The same field, and the newer value counts, with the other one right behind it in **Earlier values**.
//!
//! [`Entry::merge`] gives the same result in whatever order and however often versions arrive. Nobody has to know what
//! the two computers had in common before.

use doma_keys::{Kind, field, is_secret};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroize;

/// A field keeps at least so many values, the one that counts among them.
pub const MOST_VALUES: usize = 11;
/// And each earlier one at least so long after another has taken its place, in milliseconds. A program can fake the click in the balloon of
/// Firefox. Eleven of those must not push out the right password.
pub const KEPT_EARLIER: u64 = 30 * 24 * 60 * 60 * 1000;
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
    /// A computer has let go of the content, because the 30 days are over or the owner said so. Then all of them do. Otherwise two
    /// computers that count another day would send each other the content and the empty entry for ever.
    ///
    /// It is the time of the newest value that it had. **If somebody has changed something after that, nobody has let go of it:** a laptop that
    /// was off for months can have a password that no other computer has ever seen. The entry then stays in **Deleted** for 30 more days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    let_go: Option<Stamp>,
}

/// Both were the same thing. This one is deleted, and the other one has everything of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Became {
    /// The same time as in [`Deleted`]. If somebody deletes it again later, that is something else.
    at: Stamp,
    name: String,
}

/// What an entry has in common with an item that lives somewhere else, such as in 1Password. No secret for whoever has the vault.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Elsewhere {
    /// The higher one counts, whichever computer has written it.
    pub version: u64,
    pub text: String,
}

/// The name in [`Entry::elsewhere`] for the number of that item. **Two entries with two numbers never become one,** however equal they are.
pub const ITEM: &str = "item";
/// How the names of checksums begin that say what a field and that item had in common last. They have the number of this entry in them, so
/// no other entry can have them, and they go with its content.
pub const COMMON: &str = "common/";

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
    /// The owner had Doma forget what a field had before this value. **It is the time of the value and not that of the click:** the other
    /// computer may have changed the field in between, and that change has to stay.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    forgotten: BTreeMap<String, Stamp>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    elsewhere: BTreeMap<String, Elsewhere>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    became: Option<Became>,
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
            forgotten: BTreeMap::new(),
            elsewhere: BTreeMap::new(),
            became: None,
            more: BTreeMap::new(),
        }
    }

    /// The time for a change that is made now. Later than everything in the entry, even if the clock of the other
    /// computer is ahead. Otherwise a change that somebody has just made wouldn't count.
    pub fn next(&self, now: u64, by: &str) -> Stamp {
        let newest = self.newest().map_or(0, |at| at.time.saturating_add(1));
        Stamp {
            time: now.max(newest),
            by: by.into(),
        }
    }

    fn newest_value(&self) -> Option<&Stamp> {
        self.fields.values().flatten().map(|value| &value.at).max()
    }

    fn newest(&self) -> Option<&Stamp> {
        let values = self.fields.values().flatten().map(|value| &value.at);
        values
            .chain(self.deleted.as_ref().map(|deleted| &deleted.at))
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

    /// Every field that there is or was, with all of its values, the newest one first.
    pub fn fields(&self) -> impl Iterator<Item = (&str, &[Value])> {
        let fields = self.fields.iter();
        fields.map(|(name, values)| (name.as_str(), values.as_slice()))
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
        self.deleted = Some(Deleted {
            at,
            is: true,
            let_go: None,
        });
    }

    pub fn bring_back(&mut self, at: Stamp) {
        self.deleted = Some(Deleted {
            at,
            is: false,
            let_go: None,
        });
    }

    /// Lets go of the content of an entry that is deleted, on every computer. That it is deleted stays, or a computer that was off for months
    /// would bring it back. Where it came from stays, too, or the next import would. A change that somebody has made after deleting it
    /// brings it back all the same.
    pub fn erase(&mut self) {
        let newest = self.newest_value().unwrap_or(&self.made).clone();
        if self.deleted().is_some()
            && let Some(deleted) = &mut self.deleted
        {
            deleted.let_go = Some(newest);
            self.empty();
        }
    }

    fn empty(&mut self) {
        self.fields.retain(|name, _| name == field::FROM);
        for values in self.fields.values_mut() {
            values.truncate(1);
        }
        self.forgotten.clear();
        self.elsewhere.retain(|name, _| !name.starts_with(COMMON));
    }

    /// Whether its content is gone for good.
    pub fn is_erased(&self) -> bool {
        let let_go = self
            .deleted
            .as_ref()
            .and_then(|deleted| deleted.let_go.as_ref());
        self.deleted().is_some()
            && let_go.is_some_and(|let_go| self.newest_value().is_none_or(|at| at <= let_go))
    }

    pub fn elsewhere(&self, name: &str) -> Option<&Elsewhere> {
        self.elsewhere.get(name)
    }

    /// Every note of that kind, by its name.
    pub fn all_elsewhere(&self) -> impl Iterator<Item = (&str, &Elsewhere)> {
        let all = self.elsewhere.iter();
        all.map(|(name, note)| (name.as_str(), note))
    }

    /// Remembers something about the same item somewhere else. An older version than the one that is there changes nothing.
    pub fn note_elsewhere(&mut self, name: &str, version: u64, text: &str) {
        let new = Elsewhere {
            version,
            text: text.into(),
        };
        let one = self.elsewhere.entry(name.into());
        let one = one.or_insert_with(|| new.clone());
        *one = new.max(one.clone());
    }

    /// The name of the entry that this one became a part of. A change on a computer that didn't know of that brings it back.
    pub fn became(&self) -> Option<&str> {
        let deleted = self.deleted()?;
        let became = self.became.as_ref()?;
        (became.at == *deleted).then_some(became.name.as_str())
    }

    /// `other` has everything of this one by now. **Its content stays for 30 days all the same:** another computer may have put something
    /// into this one at the same moment, and that has to get into `other`, too.
    pub(crate) fn becomes(&mut self, other: &str, at: Stamp) {
        self.delete(at.clone());
        self.became = Some(Became {
            at,
            name: other.into(),
        });
    }

    /// The content of another one gets into this one.
    pub(crate) fn with_content_of(&self, other: &Entry) -> Entry {
        let mut other = other.clone();
        (other.deleted, other.became) = (None, None);
        other.elsewhere.retain(|name, _| !name.starts_with(COMMON));
        self.merge(&other)
    }

    pub(crate) fn is_another_item(&self, other: &Entry) -> bool {
        let item = |entry: &Entry| entry.elsewhere(ITEM).map(|item| item.text.clone());
        matches!((item(self), item(other)), (Some(one), Some(two)) if one != two)
    }

    /// Whether both are the same thing, which two computers have put in without knowing of each other.
    pub fn is_same_as(&self, other: &Entry) -> bool {
        let same = |name: &str| self.get(name).is_some() && self.get(name) == other.get(name);
        let both = |name: &str| self.get(name).is_some() && other.get(name).is_some();
        if self.kind != other.kind || self.is_another_item(other) {
            return false;
        }
        // One computer has seen that item before it got another number there, and the other one after that.
        let item = |entry: &Entry| entry.elsewhere(ITEM).map(|item| item.text.clone());
        if item(self).is_some() && item(self) == item(other) {
            return true;
        }
        // Somebody else can put anything into a vault that the owner shares with them, also something that looks like an entry of the owner. As
        // one, it would change that.
        let is_shared = |entry: &Entry| entry.get(field::SHARED).is_some();
        if is_shared(self) || is_shared(other) {
            return false;
        }
        match Kind::parse(&self.kind) {
            // Two files with the same name on two computers are two keys.
            Kind::SshKey if both(field::PUBLIC_KEY) => same(field::PUBLIC_KEY),
            Kind::Login => {
                // Two items of the same export are two, too.
                let two = both(field::FROM) && !same(field::FROM);
                let login = [field::WEBSITE, field::USER, field::PASSWORD];
                same(field::FROM) || !two && login.into_iter().all(same)
            }
            _ => same(field::FROM),
        }
    }

    /// Whether becoming one with `other` puts a secret value into its earlier ones.
    pub(crate) fn has_another_secret(&self, other: &Entry) -> bool {
        let kind = Kind::parse(&self.kind);
        let mut names = self.names().filter(|name| is_secret(&kind, name));
        names.any(|name| {
            other
                .get(name)
                .is_some_and(|text| Some(text) != self.get(name))
        })
    }

    /// Since when it is deleted. An entry that somebody has changed after that on the other computer is there again.
    pub fn deleted(&self) -> Option<&Stamp> {
        let deleted = self.deleted.as_ref().filter(|deleted| deleted.is)?;
        let changed = self.fields.values().flatten().any(|v| v.at > deleted.at);
        (!changed).then_some(&deleted.at)
    }

    /// Keeps only what counts now.
    pub fn forget_earlier(&mut self) {
        for (name, values) in &mut self.fields {
            values.truncate(1);
            if let Some(value) = values.first() {
                self.forgotten.insert(name.clone(), value.at.clone());
            }
        }
    }

    /// Whether somebody has done that with this field.
    pub fn has_forgotten(&self, field: &str) -> bool {
        self.forgotten.contains_key(field)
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
        both.became = self.became.clone().max(other.became.clone());
        for (name, theirs) in &other.elsewhere {
            both.note_elsewhere(name, theirs.version, &theirs.text);
        }
        for (name, theirs) in &other.forgotten {
            let mine = both
                .forgotten
                .entry(name.clone())
                .or_insert_with(|| theirs.clone());
            *mine = mine.clone().max(theirs.clone());
        }
        if other.newest() > self.newest() {
            both.kind.clone_from(&other.kind);
            both.more.extend(other.more.clone());
        } else {
            both.more = other.more.clone();
            both.more.extend(self.more.clone());
        }
        let forgotten = &both.forgotten;
        both.fields.retain(|name, values| {
            let floor = forgotten.get(name);
            values.retain(|value| floor.is_none_or(|floor| value.at >= *floor));
            in_order(values);
            !values.is_empty()
        });
        if both.is_erased() {
            both.empty();
        }
        both
    }

    /// Lets go of what was deleted long ago. `seen` is when this computer has first seen that it is deleted. Both have to be 30 days ago:
    /// the clock of the computer that has deleted it can be wrong, and so can this one's.
    pub fn tidy(&mut self, seen: u64, now: u64) {
        let is_over = |since: u64| since.saturating_add(KEPT_DELETED) < now;
        if !self.is_erased() && is_over(seen) && self.deleted().is_some_and(|at| is_over(at.time)) {
            self.erase();
        }
    }
}

fn in_order(values: &mut Vec<Value>) {
    values.sort_by(|a, b| b.cmp(a));
    values.dedup();
    // Compared with the newest value and not with the clock, so that both computers let go of the same ones.
    let newest = values.first().map_or(0, |value| value.at.time);
    let is_kept = |at: usize| {
        at < MOST_VALUES || values[at - 1].at.time.saturating_add(KEPT_EARLIER) >= newest
    };
    let kept = (0..values.len()).take_while(|at| is_kept(*at)).count();
    values.truncate(kept);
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
        for (seen, now) in [(10, late - 11), (late, late), (late, 5)] {
            pc.tidy(seen, now);
            assert!(!pc.is_erased(), "seen at {seen}, and now it is {now}");
        }
        pc.tidy(10, late);
        assert_eq!(pc.names().count(), 0);
        assert_eq!(pc.merge(&old), pc);
        assert_eq!(old.merge(&pc), pc);
        // A change on a laptop that was away for so long brings back all of it, not only the changed field.
        let mut back = pc.merge(&laptop);
        back.tidy(10, late);
        assert_eq!(back.get("title"), Some("GitHub"));
        assert_eq!(back.get("password"), Some("two"));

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
        entry.forget_earlier();
        let both = entry.merge(&old);
        assert!(both.earlier("password").is_empty());
        assert_eq!(both.get("password"), Some("two"));
        assert_eq!(both.get("title"), Some("GitHub"));
    }

    /// At 10, the laptop gets a new password for the bank, without a network. At 11, the owner clicks **Forget earlier values** on the PC,
    /// which still has the old one.
    #[test]
    fn forgetting_never_loses_a_change_that_this_computer_hasnt_seen() {
        let (mut pc, mut laptop) = (login(), login());
        laptop.set("password", Some("new"), at(10, "laptop"));
        pc.forget_earlier();
        pc.set("note", Some("later"), at(11, "pc"));
        for both in [pc.merge(&laptop), laptop.merge(&pc)] {
            assert_eq!(both.get("password"), Some("new"));
        }
    }

    #[test]
    fn many_changes_at_once_dont_push_out_the_right_password() {
        let day = KEPT_EARLIER / 30;
        let mut entry = login();
        for guess in 0..40 {
            let when = at(day + guess, "pc");
            entry.set("password", Some(&format!("guess {guess}")), when);
        }
        let has = |entry: &Entry| {
            entry
                .earlier("password")
                .iter()
                .any(|v| v.text.as_deref() == Some("one"))
        };
        assert!(has(&entry));
        // A month after another has taken its place, it may go.
        entry.set("password", Some("last"), at(40 * day, "pc"));
        assert!(!has(&entry));
        assert_eq!(entry.earlier("password").len(), MOST_VALUES - 1);
    }

    #[test]
    fn what_is_erased_still_says_where_it_came_from() {
        let mut entry = login();
        entry.set(field::FROM, Some("1password:1"), at(1, "pc"));
        entry.note_elsewhere(ITEM, 1, "account/vault/item");
        entry.note_elsewhere("common/password", 3, "checksum");
        entry.note_elsewhere("state", 3, "gone");
        let old = entry.clone();
        entry.erase();
        assert_eq!(entry, old, "only what is deleted");
        entry.delete(at(2, "pc"));
        entry.erase();
        for entry in [entry.clone(), entry.merge(&old), old.merge(&entry)] {
            assert_eq!(entry.names().collect::<Vec<_>>(), [field::FROM]);
            assert_eq!(entry.elsewhere(ITEM).unwrap().text, "account/vault/item");
            assert!(entry.elsewhere("common/password").is_none());
            assert_eq!(entry.elsewhere("state").unwrap().text, "gone");
            assert!(!serde_json::to_string(&entry).unwrap().contains("\"one\""));
        }
        entry.bring_back(at(3, "pc"));
        assert!(entry.deleted().is_none() && !entry.is_erased());
    }

    /// The laptop was off when the PC has deleted something and let go of it. It has a password that was never anywhere else.
    #[test]
    fn what_nobody_else_has_seen_isnt_gone_with_the_rest() {
        let (mut pc, mut laptop) = (login(), login());
        laptop.set("password", Some("only here"), at(5, "laptop"));
        pc.delete(at(10, "pc"));
        pc.erase();
        assert!(pc.is_erased());
        for mut both in [pc.merge(&laptop), laptop.merge(&pc)] {
            assert!(both.deleted().is_some() && !both.is_erased());
            assert_eq!(both.get("password"), Some("only here"));
            assert_eq!(both.get("title"), Some("GitHub"));
            // Another 30 days later, it is gone everywhere.
            both.tidy(20, 21 + KEPT_DELETED);
            assert!(both.is_erased());
            assert!(laptop.merge(&both).is_erased());
            assert_eq!(laptop.merge(&both), both.merge(&laptop));
        }
        // What it had seen itself goes at once.
        assert!(pc.merge(&login()).is_erased());
    }

    #[test]
    fn the_higher_version_of_what_is_elsewhere_counts() {
        let (mut pc, mut laptop) = (login(), login());
        pc.note_elsewhere("common/password", 4, "new");
        pc.note_elsewhere("common/password", 3, "older");
        laptop.note_elsewhere("common/password", 2, "old");
        laptop.note_elsewhere("common/user", 1, "user");
        for both in [pc.merge(&laptop), laptop.merge(&pc)] {
            assert_eq!(both.elsewhere("common/password").unwrap().text, "new");
            assert_eq!(both.elsewhere("common/user").unwrap().text, "user");
        }
    }

    #[test]
    fn only_the_same_thing_becomes_one() {
        let make = |kind: &str, fields: &[(&str, &str)]| {
            let mut entry = Entry::new(kind, at(1, "pc"));
            for (name, text) in fields {
                entry.set(name, Some(text), at(1, "pc"));
            }
            entry
        };
        let gh = make("token", &[("from", "gh:github.com"), ("token", "a")]);
        let other = make("token", &[("from", "gh:github.com"), ("token", "b")]);
        assert!(gh.is_same_as(&other) && gh.has_another_secret(&other));
        assert!(!gh.is_same_as(&make("note", &[("from", "gh:github.com")])));
        assert!(!make("token", &[]).is_same_as(&make("token", &[])));
        // The same file name on two computers.
        let key = |line| {
            make(
                "ssh-key",
                &[("from", "~/.ssh/id_ed25519"), ("public-key", line)],
            )
        };
        assert!(key("ssh-ed25519 A").is_same_as(&key("ssh-ed25519 A")));
        assert!(!key("ssh-ed25519 A").is_same_as(&key("ssh-ed25519 B")));
        let login = |user, password| {
            let fields = [
                ("website", "shop.example"),
                ("user", user),
                ("password", password),
            ];
            make("login", &fields)
        };
        assert!(login("sam", "x").is_same_as(&login("sam", "x")));
        assert!(!login("sam", "x").is_same_as(&login("sam", "y")));
        assert!(!login("sam", "x").is_same_as(&login("kim", "x")));
        // Three equal items in 1Password are three entries here.
        let (mut one, mut two) = (login("sam", "x"), login("sam", "x"));
        one.note_elsewhere(ITEM, 1, "1");
        assert!(one.is_same_as(&two));
        two.note_elsewhere(ITEM, 1, "2");
        assert!(!one.is_same_as(&two));
        // It was moved to another vault there, and has another number since then.
        two.set("password", Some("another"), at(3, "pc"));
        one.note_elsewhere(ITEM, 2, "2");
        assert!(one.is_same_as(&two));
        two.note_elsewhere("common/password", 9, "with the number of the other one");
        assert!(
            one.with_content_of(&two)
                .elsewhere("common/password")
                .is_none()
        );
        let from = |from| {
            let mut entry = login("sam", "x");
            entry.set("from", Some(from), at(1, "pc"));
            entry
        };
        assert!(!from("1password:1").is_same_as(&from("1password:2")));
        assert!(from("1password:1").is_same_as(&from("1password:1")));
        assert!(from("1password:1").is_same_as(&login("sam", "x")));
    }

    #[test]
    fn what_somebody_else_can_change_never_becomes_one_with_what_the_owner_has() {
        let mut own = Entry::new("ssh-key", at(1, "pc"));
        own.set("public-key", Some("ssh-ed25519 A"), at(1, "pc"));
        let mut theirs = own.clone();
        assert!(own.is_same_as(&theirs));
        theirs.set(field::SHARED, Some("Team"), at(1, "1password"));
        assert!(!own.is_same_as(&theirs) && !theirs.is_same_as(&own));
        // Two computers have both seen this item.
        theirs.note_elsewhere(ITEM, 1, "account/vault/item");
        assert!(theirs.is_same_as(&theirs.clone()));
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
                    for _ in 0..next(60) {
                        // Over months, so that some values are old enough to go.
                        let when = at((2 + next(12)) * KEPT_EARLIER / 5, &format!("c{computer}"));
                        // One computer never gives the same time to two changes.
                        let when = entry.next(when.time, &when.by);
                        match next(8) {
                            0 => entry.delete(when),
                            1 => entry.bring_back(when),
                            2 => entry.forget_earlier(),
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
