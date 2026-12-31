//! What somebody has chosen in Firefox, as the profile has it: `firefox.toml` and `firefox-bookmarks.toml` in the folder of one computer.
//!
//! They are files of their own for the same reason as the [answers about apps](crate::answers): an older Doma refuses keys that it doesn't know.
//! `crates/firefox` says what stands in them, what opens something, and what people read about it. **What counts is with the profile service,**
//! which asks the owner before anything in here opens something in Firefox.
//!
//! **What opens something is a row of its own and comes first.** In a list, a row can be cut off, and nobody should miss a camera behind
//! *12 websites*.

use crate::error::{Error, Result};
use crate::tree::{Kind, Name, Store, Tree};
use doma_firefox::words::{self, Topic};
use doma_firefox::{
    BOOKMARKS, Broken, Changes, Key, Known, Settings, Tree as Bookmarks, Value, is_blank, steps,
};
use doma_profile::{Activation, Difference};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

/// What the key of every difference about Firefox begins with. It isn't `firefox.`, because that is the table with the two switches.
pub const KEY: &str = "in-firefox.";

/// The keys of the two rows about a file that no version has yet. What has one of them never goes into a version by itself.
pub const FIRST_SETTINGS: &str = "in-firefox.first-settings";
pub const FIRST_BOOKMARKS: &str = "in-firefox.first-bookmarks";

/// The row of all bookmarks together.
const OF_BOOKMARKS: &str = "in-firefox.bookmarks";

fn difference(key: impl Into<String>, text: impl Into<String>, sensitive: bool) -> Difference {
    Difference {
        key: key.into(),
        text: text.into(),
        activation: Activation::Immediate,
        sensitive,
        computers: Vec::new(),
    }
}

/// One change for the owner: these choices go into a version together.
#[derive(Debug)]
pub(crate) struct Row {
    pub keys: BTreeSet<Key>,
    pub difference: Difference,
}

/// All rows between two states of `firefox.toml`. What one side can't say anything about is in none of them.
fn rows(from: &Known, to: &Known) -> Vec<Row> {
    let known = |side: &Known, other: &Known| -> Settings {
        let known = side.settings.iter();
        let known = known.filter(|(key, _)| !other.unknown.has(key));
        known
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    let (mut from, to) = (known(from, to), known(to, from));
    let changes = doma_firefox::changes(&from, &to);
    let mut found = Vec::new();
    let mut said = Changes::new();
    // The window that asks looks for the names of extensions. Here, only the keys and how many go at once are of use.
    for opening in doma_firefox::openings(&from, &changes, &|_| None) {
        let only = opening.keys.first().filter(|_| opening.keys.len() == 1);
        let (key, text) = match only {
            Some(key) => (key.to_string(), alone(key, &from, &to)),
            None => {
                let part = opening.keys.first().map(|key| key.part().name());
                let key = format!("gone {}", part.unwrap_or_default());
                (key, opening.lines.join(", "))
            }
        };
        for key in &opening.keys {
            said.extend(
                changes
                    .get_key_value(key)
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
        found.push(Row {
            keys: opening.keys,
            difference: difference(format!("{KEY}{key}"), text, true),
        });
    }
    doma_firefox::apply(&mut from, &said);
    let mut rest: BTreeMap<Topic, BTreeSet<Key>> = BTreeMap::new();
    for key in doma_firefox::changes(&from, &to).into_keys() {
        rest.entry(Topic::of(&key)).or_default().insert(key);
    }
    for row in words::differences(&from, &to) {
        found.push(Row {
            keys: rest.remove(&row.topic).unwrap_or_default(),
            difference: difference(format!("{KEY}{}", row.topic), row.text, row.opens),
        });
    }
    found
}

/// The words for one choice, without what has changed beside it.
fn alone(key: &Key, from: &Settings, to: &Settings) -> String {
    let own = |(key, value): (&Key, &Value)| (key.clone(), value.clone());
    // The default engine is called by its name, which is in another entry.
    let engines = to
        .iter()
        .filter(|(other, _)| matches!(other, Key::Engine(_)));
    let around: Settings = match key {
        Key::DefaultEngine => engines.map(own).collect(),
        _ => Settings::new(),
    };
    let with = |side: &Settings| -> Settings {
        let all = around.iter().chain(side.get_key_value(key));
        all.map(own).collect()
    };
    let rows = words::differences(&with(from), &with(to));
    rows.into_iter().map(|row| row.text).collect()
}

/// `firefox.toml` in two states that both say something.
#[derive(Debug)]
pub(crate) struct Both {
    from: Known,
    to: Known,
    old: String,
    new: String,
    pub rows: Vec<Row>,
    /// Only comments, the order or the spelling are different.
    pub is_only_text: bool,
}

impl Both {
    fn of(old: String, new: String) -> Result<Both, Broken> {
        let (from, to) = (doma_firefox::read(&old)?, doma_firefox::read(&new)?);
        let rows = rows(&from.known, &to.known);
        Ok(Both {
            is_only_text: rows.is_empty() && from.notes == to.notes,
            from: from.known,
            to: to.known,
            old,
            new,
            rows,
        })
    }

    /// What both sides say about one choice, to notice when it changes once more.
    pub(crate) fn about(&self, key: &Key) -> String {
        let of = |side: &Known| format!("{:?}", side.settings.get(key));
        format!("{key} {} {}", of(&self.from), of(&self.to))
    }

    /// Whether this is all that has changed.
    pub(crate) fn is_all(&self, keys: &BTreeSet<&Key>) -> bool {
        let mut all = self.rows.iter().flat_map(|row| &row.keys);
        all.all(|key| keys.contains(key))
    }

    /// The old text with these choices as they are now.
    pub(crate) fn with(&self, name: &Name, keys: &BTreeSet<&Key>) -> Result<String> {
        doma_firefox::take(&self.old, &self.new, |key| keys.contains(key))
            .map_err(|_| Error::NotAlone(name.to_string()))
    }
}

/// How one of the two files counts among the changes.
#[derive(Debug)]
pub(crate) enum News {
    Rows(Both),
    /// The file is one change.
    Whole(Difference),
}

/// The text of a file, empty if it isn't there. `None`: it is a link, or no text.
fn text(store: &Store, name: &Name, tree: &Tree) -> Option<String> {
    match tree.get(name) {
        None => Some(String::new()),
        Some(entry) if entry.kind == Kind::Link => None,
        Some(entry) => store.text(name, entry).ok(),
    }
}

/// `None`: there is nothing to say but that the file is another one. That goes for one that is gone or empty, too, because **a file that says
/// nothing takes nothing away** in Firefox.
pub(crate) fn news(store: &Store, name: &Name, old: &Tree, new: &Tree) -> Option<News> {
    let (old, new) = (text(store, name, old)?, text(store, name, new)?);
    if is_blank(&new) {
        return None;
    }
    if name.bytes().ends_with(BOOKMARKS.as_bytes()) {
        let read = |text: &str| {
            doma_firefox::read_bookmarks(text)
                .ok()
                .map(|read| read.tree)
        };
        let is_first = is_blank(&old);
        let row = of_bookmarks(&read(&old)?, &read(&new)?)?;
        let key = if is_first {
            FIRST_BOOKMARKS
        } else {
            OF_BOOKMARKS
        };
        return Some(News::Whole(Difference {
            key: key.into(),
            ..row
        }));
    }
    if !is_blank(&old) {
        return Both::of(old, new).ok().map(News::Rows);
    }
    let to = doma_firefox::read(&new).ok()?.known;
    let opens = rows(&Known::default(), &to)
        .iter()
        .any(|row| row.difference.sensitive);
    let row = difference(FIRST_SETTINGS, words::FIRST_SETTINGS, opens);
    Some(News::Whole(row))
}

fn of_bookmarks(from: &Bookmarks, to: &Bookmarks) -> Option<Difference> {
    let row = words::bookmarks(from, to)?;
    let many = doma_firefox::many_bookmarks_are_gone(from, to);
    Some(difference(OF_BOOKMARKS, row.text, row.opens || many))
}

/// What a `firefox.toml` or a `firefox-bookmarks.toml` brings that somebody else has written, such as another computer or the owner of another
/// repository. `file` is one of these two names, and `from` is what is here, or empty.
///
/// **Whoever reads this decides about it.** So what opens something comes first, each with a line of its own and with what can't be made up: the
/// ID of an extension, not only the name that the file has for it, and where each changed bookmark leads now.
pub fn differences(file: &str, from: &str, to: &str) -> Vec<Difference> {
    if is_blank(to) {
        return Vec::new();
    }
    if file == BOOKMARKS {
        let read = |text: &str| {
            doma_firefox::read_bookmarks(text)
                .ok()
                .map(|read| read.tree)
        };
        let Some(to) = read(to) else {
            return Vec::new();
        };
        let from = read(from).unwrap_or_default();
        let first = of_bookmarks(&from, &to);
        let lines = words::bookmark_questions(&steps(&from, &to)).into_iter();
        // The first line only counts, as the row does.
        let lines = lines
            .skip(1)
            .map(|line| difference(OF_BOOKMARKS, line, true));
        return first.into_iter().chain(lines).collect();
    }
    let Ok(to) = doma_firefox::read(to) else {
        return Vec::new();
    };
    let from = doma_firefox::read(from).map(|read| read.known);
    let named = |row: Row| match row.keys.first() {
        Some(Key::Extension(id)) if row.difference.sensitive && row.keys.len() == 1 => Difference {
            text: format!("{} ({})", row.difference.text, doma_permissions::plain(id)),
            ..row.difference
        },
        _ => row.difference,
    };
    let rows = rows(&from.unwrap_or_default(), &to.known);
    rows.into_iter().map(named).collect()
}

/// The same for two states of the folder.
pub(crate) fn between(store: &Store, name: &Name, from: &Tree, to: &Tree) -> Vec<Difference> {
    let file = match name.bytes().ends_with(BOOKMARKS.as_bytes()) {
        true => BOOKMARKS,
        false => doma_firefox::SETTINGS,
    };
    let from = text(store, name, from).unwrap_or_default();
    let to = text(store, name, to).unwrap_or_default();
    differences(file, &from, &to)
}

/// Whether Firefox keeps this as it is while somebody visits another version. Without containers, all tabs in one would close.
pub(crate) fn stays_on_a_visit(change: &Difference) -> bool {
    let what = change.key.strip_prefix(KEY);
    what.and_then(|what| what.strip_prefix("setting ")) == Some(doma_firefox::list::USE_CONTAINERS)
}

/// What a version is called after this change. No site, no title and no name is in it. `None`: it isn't about Firefox.
pub(crate) fn for_a_message(change: &Difference) -> Option<&'static str> {
    match change.key.as_str() {
        OF_BOOKMARKS | FIRST_BOOKMARKS => Some(words::BOOKMARKS_VERSION),
        key => key.starts_with(KEY).then_some(words::SETTINGS_VERSION),
    }
}

/// The other text, if one of them has nothing in it. That one takes nothing away.
pub(crate) fn only_one_says<'t>(here: &'t str, there: &'t str) -> Option<&'t str> {
    match (is_blank(here), is_blank(there)) {
        (true, _) => Some(there),
        (_, true) => Some(here),
        _ => None,
    }
}

/// Two `firefox-bookmarks.toml` as one. Nobody has to answer anything, because whatever both have changed is there twice afterwards. `None` if one
/// of them can't be read.
pub(crate) fn merge_bookmarks(base: &str, here: &str, there: &str) -> Option<String> {
    if let Some(only) = only_one_says(here, there) {
        return Some(only.into());
    }
    let read = |text: &str| {
        doma_firefox::read_bookmarks(text)
            .ok()
            .map(|read| read.tree)
    };
    let base = read(base).unwrap_or_default();
    let tree = doma_firefox::merge_bookmarks(&base, &read(here)?, &read(there)?);
    doma_firefox::write_bookmarks(here, &tree.for_profile().0).ok()
}

/// One side of a question about a line that both sides have changed. `None`: the value itself is good enough.
pub(crate) fn answer(line: &str, value: &Json) -> Option<String> {
    let Some(Key::Preference(name)) = doma_firefox::key_of(line) else {
        return None;
    };
    let value = match value {
        Json::Bool(flag) => Some(Value::Flag(*flag)),
        Json::Number(number) => Some(Value::Number(number.as_i64()?)),
        Json::String(text) => Some(Value::Text(text.clone())),
        _ => None,
    };
    Some(
        match doma_firefox::list::find(&name)?.says(value.as_ref()) {
            doma_firefox::list::Said::On => "On".into(),
            doma_firefox::list::Said::Off => "Off".into(),
            doma_firefox::list::Said::Is(what) => what,
            doma_firefox::list::Said::Nothing => "Nothing".into(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::SETTINGS;
    use serde_json::json;

    const BLOCKER: &str = "[extension.\"uBlock0@raymondhill.net\"]\nname = \"uBlock Origin\"\n";
    const PAGE: &str = "[firefox-settings]\n\"browser.startup.page\" = 3\n";

    fn site(at: usize, rule: &str) -> String {
        format!("[site.\"https://a{at}.example\"]\ncamera = \"{rule}\"\n")
    }

    fn said(from: &str, to: &str) -> Vec<(bool, String)> {
        let all = differences(SETTINGS, from, to).into_iter();
        all.map(|one| (one.sensitive, one.text)).collect()
    }

    fn both(from: &str, to: &str) -> Both {
        Both::of(from.into(), to.into()).unwrap()
    }

    #[test]
    fn what_opens_something_is_a_row_of_its_own_and_comes_first() {
        let sites: String = (0..3).map(|at| site(at, "block")).collect();
        let to = [PAGE, &sites, &site(3, "allow"), &site(4, "allow"), BLOCKER].concat();
        let opens = |text: &str| (true, text.to_owned());
        assert_eq!(
            said("", &to),
            [
                opens("Firefox: uBlock Origin added (uBlock0@raymondhill.net)"),
                opens("Firefox: https://a3.example: camera allowed"),
                opens("Firefox: https://a4.example: camera allowed"),
                (false, "Firefox: Open previous windows and tabs".into()),
                (false, "Firefox: 3 websites".into()),
            ]
        );
        let rows = both(PAGE, &to).rows;
        assert_eq!(rows[0].difference.text, "Firefox: uBlock Origin added");
        let keys: Vec<&str> = rows.iter().map(|row| row.difference.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "in-firefox.extension uBlock0@raymondhill.net",
                "in-firefox.site camera https://a3.example",
                "in-firefox.site camera https://a4.example",
                "in-firefox.sites",
            ]
        );
        let sizes: Vec<usize> = rows.iter().map(|row| row.keys.len()).collect();
        assert_eq!(sizes, [1, 1, 1, 3]);
    }

    #[test]
    fn an_engine_that_becomes_the_default_has_its_name() {
        let docs = "[firefox-search]\ndefault = \"ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e\"\n[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]\nname = \"Docs\"\nurl = \"https://docs.example/?q={searchTerms}\"\n";
        assert_eq!(
            said("", docs),
            [
                (true, "Firefox: searches with Docs (docs.example)".into()),
                (
                    true,
                    "Firefox: search engine Docs added (docs.example)".into()
                ),
            ]
        );
    }

    #[test]
    fn many_that_go_at_once_are_one_row() {
        let many: String = (0..8).map(|at| site(at, "allow")).collect();
        let rest = [site(7, "allow"), site(8, "block")].concat();
        assert_eq!(
            said(&many, &rest),
            [
                (true, "Firefox: 7 of 8 websites removed".into()),
                (
                    false,
                    "Firefox: https://a8.example: camera not allowed".into()
                ),
            ]
        );
        let rows = both(&many, &rest).rows;
        assert_ne!(rows[0].difference.key, rows[1].difference.key);
    }

    /// Every version from before this has no such file.
    #[test]
    fn a_file_that_says_nothing_takes_nothing_away() {
        for nothing in ["", "# Mine\n", "[", "[later]\nx = 1\n"] {
            assert_eq!(
                said(BLOCKER, nothing).len(),
                usize::from(nothing.contains("later"))
            );
            let marks = differences(
                BOOKMARKS,
                "[folders]\ntoolbar = [{ url = \"https://a.example/\" }]",
                nothing,
            );
            assert_eq!(marks.len(), usize::from(nothing.contains("later")));
        }
        // What is broken here can't make anything there look old.
        assert_eq!(said("[", PAGE).len(), 1);
    }

    #[test]
    fn a_line_that_cant_be_read_is_in_no_row() {
        let odd = PAGE.replace('3', "\"x\"");
        let both = both(PAGE, &format!("{odd}{BLOCKER}"));
        let rows: Vec<&str> = both
            .rows
            .iter()
            .map(|row| row.difference.text.as_str())
            .collect();
        assert_eq!(rows, ["Firefox: uBlock Origin added"]);
        let odd = self::both(PAGE, &odd);
        assert!(odd.rows.is_empty() && !odd.is_only_text);
        assert!(self::both(PAGE, &format!("# Mine\n{PAGE}")).is_only_text);
    }

    #[test]
    fn some_rows_go_into_a_version_and_the_others_wait() {
        let to = [PAGE, BLOCKER, &site(1, "block")]
            .concat()
            .replace('3', "1");
        let both = both(&format!("# Mine\n{PAGE}"), &to);
        let blocker = &both.rows[0].keys;
        let keys: BTreeSet<&Key> = blocker.iter().collect();
        assert!(!both.is_all(&keys));
        let name = Name::from(SETTINGS);
        let text = both.with(&name, &keys).unwrap();
        assert_eq!(text, format!("# Mine\n{PAGE}\n{BLOCKER}"));
        let all: BTreeSet<&Key> = both.rows.iter().flat_map(|row| &row.keys).collect();
        assert!(both.is_all(&all));
    }

    #[test]
    fn a_bookmark_that_leads_elsewhere_is_named() {
        let file = |url: &str, more: &str| {
            format!("[folders]\ntoolbar = [\n  {{ name = \"Bank\", url = \"{url}\" }},\n{more}]\n")
        };
        let doma = "  { name = \"Doma\", url = \"https://doma.example/\" },\n";
        let old = file("https://bank.example/", "");
        let of = |from: &str, to: &str| {
            let all = differences(BOOKMARKS, from, to).into_iter();
            all.map(|one| one.text).collect::<Vec<_>>()
        };
        assert_eq!(of("", &old), ["Bookmarks: 1 added"]);
        assert_eq!(
            of(&old, &file("https://bonk.example/", doma)),
            [
                "Bookmarks: 1 added, 1 changed",
                "Bookmark Bank: bonk.example instead of bank.example",
            ]
        );
        assert_eq!(of(&old, &old), [""; 0]);
    }

    #[test]
    fn a_version_says_nothing_about_what_somebody_does() {
        let to = [PAGE, BLOCKER, &site(1, "allow")].concat();
        for one in differences(SETTINGS, "", &to) {
            assert_eq!(for_a_message(&one), Some("Firefox settings"));
        }
        let marks = "[folders]\ntoolbar = [{ url = \"https://a.example/\" }]\n";
        for one in differences(BOOKMARKS, "", marks) {
            assert_eq!(for_a_message(&one), Some("Bookmarks in Firefox"));
        }
        let switch = difference(
            "firefox.settings",
            "Firefox settings in your profile: off",
            false,
        );
        assert_eq!(for_a_message(&switch), None);
    }

    #[test]
    fn both_sides_of_a_question_are_in_plain_words() {
        let page = "firefox-settings.\"browser.startup.page\"";
        assert_eq!(answer(page, &json!(3)).as_deref(), Some("On"));
        assert_eq!(answer(page, &json!(1)).as_deref(), Some("Off"));
        assert_eq!(answer(page, &Json::Null).as_deref(), Some("Off"));
        let density = "firefox-settings.\"browser.uidensity\"";
        assert_eq!(answer(density, &json!(2)).as_deref(), Some("Touch"));
        assert_eq!(answer("extension.\"a@b\".enabled", &json!(false)), None);
    }
}
