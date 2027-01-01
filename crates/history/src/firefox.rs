//! What somebody has chosen in Firefox, as the profile has it: `firefox.toml` and `firefox-bookmarks.toml` in the folder of one computer.
//!
//! They are files of their own for the same reason as the [answers about apps](crate::answers): an older Doma refuses keys that it doesn't know.
//! `crates/firefox` says what stands in them, what opens something, and what people read about it. **What counts is with the profile service,**
//! which asks the owner before anything in here opens something in Firefox.
//!
//! **What opens something is a row of its own and comes first.** In a list, a row can be cut off, and nobody should miss a camera behind
//! *12 websites*.
//!
//! **A file that says nothing takes nothing away** in Firefox: one that is gone, that is empty, or that has only the two [switches](Switch).

use crate::error::{Error, Result};
use crate::layers;
use crate::parts::{self, Parts};
use crate::repository::Repository;
use crate::tree::{Kind, Name, Store, Tree};
use doma_firefox::words::{self, Topic};
use doma_firefox::{
    BOOKMARKS, Broken, Changes, Container, ExtensionKind, Key, Known, Read, SETTINGS, Settings,
    Switch, Tree as Bookmarks, USUAL_CONTAINERS, Value, is_blank, is_silent, list, steps, turn,
};
use doma_profile::{Activation, Difference};
use std::collections::{BTreeMap, BTreeSet};

/// What the key of every difference about Firefox begins with.
pub const KEY: &str = "in-firefox.";

/// The keys of the two rows about a file that no version has yet. What has one of them never goes into a version by itself.
pub const FIRST_SETTINGS: &str = "in-firefox.first-settings";
pub const FIRST_BOOKMARKS: &str = "in-firefox.first-bookmarks";

/// The row of all bookmarks together.
const OF_BOOKMARKS: &str = "in-firefox.bookmarks";

/// Both files about Firefox that count on this computer. One that isn't there has no text, and neither has one that is a link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts {
    pub settings: String,
    pub bookmarks: String,
}

/// The same before and after a step, as they were read and written. What is on the disk by now can be from somebody else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moved {
    pub from: Texts,
    pub to: Texts,
}

impl Texts {
    pub(crate) fn of(store: &Store, tree: &Tree, computer: Option<&str>) -> Texts {
        let own = computer.map(|computer| format!("hosts/{computer}"));
        let own = own.filter(|own| tree.keys().any(|name| name.is_in(own)));
        let read = |file: &str| {
            let name = match &own {
                Some(own) => format!("{own}/{file}"),
                None => file.into(),
            };
            let name = Name::new(name)?;
            text(store, &name, tree)
        };
        Texts {
            settings: read(SETTINGS).unwrap_or_default(),
            bookmarks: read(BOOKMARKS).unwrap_or_default(),
        }
    }
}

impl Moved {
    pub(crate) fn between(
        store: &Store,
        from: &Tree,
        to: &Tree,
        computer: Option<&str>,
    ) -> Moved {
        Moved {
            from: Texts::of(store, from, computer),
            to: Texts::of(store, to, computer),
        }
    }
}

impl Repository {
    /// Both files about Firefox in the last version.
    pub fn firefox_in_the_last_version(&self) -> Result<Texts> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let last = turn.tree(&store, turn.head()?.as_ref())?;
        Ok(Texts::of(&store, &last, turn.computer()))
    }
}

fn difference(key: impl Into<String>, text: impl Into<String>, sensitive: bool) -> Difference {
    Difference {
        key: key.into(),
        text: text.into(),
        activation: Activation::Immediate,
        sensitive,
        computers: Vec::new(),
    }
}

/// What can go into a version by itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Choice {
    In(Key),
    Switch(Switch),
}

/// One change for the owner: these choices go into a version together.
#[derive(Debug)]
pub(crate) struct Row {
    pub choices: BTreeSet<Choice>,
    pub difference: Difference,
    /// For somebody who has to decide about it, if one line isn't enough.
    more: Vec<String>,
}

impl Row {
    fn new(choices: BTreeSet<Choice>, key: impl std::fmt::Display, text: String) -> Row {
        Row {
            choices,
            difference: difference(format!("{KEY}{key}"), text, false),
            more: Vec::new(),
        }
    }
}

/// The two switches. **Turning one on puts something private into a file that every program can read.**
fn switches(from: &Read, to: &Read) -> Vec<Row> {
    let mut rows = Vec::new();
    for one in Switch::ALL {
        let is_on = one.is_on(to.switches);
        if is_on != one.is_on(from.switches) {
            let what = if is_on { "on" } else { "off" };
            let mut row = Row::new(
                BTreeSet::from([Choice::Switch(one)]),
                format!("switch {}", one.name()),
                format!("{}: {what}", words::switch(one)),
            );
            row.difference.sensitive = is_on;
            rows.push(row);
        }
    }
    rows
}

/// All rows between two states of `firefox.toml` that both say something.
fn rows(from: &Read, to: &Read) -> Vec<Row> {
    let mut rows = switches(from, to);
    rows.extend(in_firefox(&from.known, &to.known));
    // The others keep their order.
    rows.sort_by_key(|row| !row.difference.sensitive);
    rows
}

/// What one side can't say anything about is in none of them.
fn in_firefox(from: &Known, to: &Known) -> Vec<Row> {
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
    let mut gone: BTreeMap<_, Option<BTreeSet<Key>>> = BTreeMap::new();
    // The window that asks looks for the names of extensions. Here, only the keys and how many go at once are of use.
    for opening in doma_firefox::openings(&from, &changes, &|_| None) {
        let Some(first) = opening.keys.first() else {
            continue;
        };
        let part = first.part();
        let much = gone.entry(part);
        let much = much.or_insert_with(|| doma_firefox::much_is_gone(&from, &changes, part));
        let is_among_many = much.as_ref().is_some_and(|gone| gone.contains(first));
        let (key, text) = match opening.keys.len() {
            1 => (first.to_string(), alone(first, &from, &to)),
            _ => (part.name().into(), opening.lines.join(", ")),
        };
        for key in &opening.keys {
            let change = changes.get_key_value(key);
            said.extend(change.map(|(key, value)| (key.clone(), value.clone())));
        }
        // Whoever commits by itself leaves these alone.
        let key = if is_among_many {
            format!("gone {key}")
        } else {
            key
        };
        let is_home = *first == Key::preference(list::HOME_PAGE);
        let mut row = Row::new(BTreeSet::new(), key, text);
        row.difference.sensitive = true;
        if is_home && opening.lines.len() > 1 {
            row.more = opening.lines;
        }
        row.choices = opening.keys.into_iter().map(Choice::In).collect();
        found.push(row);
    }
    doma_firefox::apply(&mut from, &said);
    let mut rest: BTreeMap<Topic, BTreeSet<Choice>> = BTreeMap::new();
    for key in doma_firefox::changes(&from, &to).into_keys() {
        let of_topic = rest.entry(Topic::of(&key)).or_default();
        of_topic.insert(Choice::In(key));
    }
    for one in words::differences(&from, &to) {
        let choices = rest.remove(&one.topic).unwrap_or_default();
        let mut row = Row::new(choices, one.topic, one.text);
        row.difference.sensitive = one.opens;
        found.push(row);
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

/// `firefox.toml` in two states that both say something, or neither.
#[derive(Debug)]
pub(crate) struct Both {
    from: Read,
    to: Read,
    old: String,
    new: String,
    pub rows: Vec<Row>,
    /// What is different, if nobody has chosen anything else.
    pub only: Option<&'static str>,
}

impl Both {
    fn of(old: String, new: String) -> Result<Both, Broken> {
        let (from, to) = (doma_firefox::read(&old)?, doma_firefox::read(&new)?);
        let rows = match is_silent(&new) {
            true => switches(&from, &to),
            false => rows(&from, &to),
        };
        let only = rows.is_empty().then(|| only(&old, &new)).flatten();
        Ok(Both {
            from,
            to,
            old,
            new,
            rows,
            only,
        })
    }

    /// What both sides say about one choice, to notice when it changes once more.
    pub(crate) fn about(&self, choice: &Choice) -> String {
        let of = |side: &Read| match choice {
            Choice::In(key) => format!("{key} {:?}", side.known.settings.get(key)),
            Choice::Switch(one) => format!("{one:?} {}", one.is_on(side.switches)),
        };
        format!("{} {}", of(&self.from), of(&self.to))
    }

    /// Whether this is all that has changed.
    pub(crate) fn is_all(&self, choices: &BTreeSet<&Choice>) -> bool {
        let mut all = self.rows.iter().flat_map(|row| &row.choices);
        all.all(|one| choices.contains(one))
    }

    /// The old text with these choices as they are now.
    pub(crate) fn with(&self, name: &Name, choices: &BTreeSet<&Choice>) -> Result<String> {
        let is_taken = |key: &Key| choices.contains(&Choice::In(key.clone()));
        let mut text = doma_firefox::take(&self.old, &self.new, is_taken);
        for one in Switch::ALL {
            if choices.contains(&Choice::Switch(one)) {
                text = text.and_then(|text| turn(&text, one, one.is_on(self.to.switches)));
            }
        }
        let text = text.map_err(|_| Error::NotAlone(name.to_string()))?;
        // Doma writes each click behind the one before. In another order, the same lines would be a change that nobody has made.
        match self.is_all(choices) && has_no_more_than(&self.new, &text) {
            true => Ok(self.new.clone()),
            false => Ok(text),
        }
    }
}

/// Whether a text says the same as the other one, and nobody has written a comment into it that the other one hasn't. The order can be another
/// one, and a comment can be missing: it goes with the last line of its table.
fn has_no_more_than(text: &str, other: &str) -> bool {
    let mut lines: BTreeMap<&str, usize> = BTreeMap::new();
    for line in other.lines() {
        *lines.entry(line.trim_end()).or_default() += 1;
    }
    let mut own = text.lines().map(str::trim_end);
    let is_there = |line: &str| match lines.get_mut(line) {
        Some(left) if *left > 0 => {
            *left -= 1;
            true
        }
        _ => line.is_empty(),
    };
    own.all(is_there) && parts::parts(text) == parts::parts(other)
}

/// What to call it if the settings are the same. `None`: something else is different, such as a line of a newer Doma.
fn only(old: &str, new: &str) -> Option<&'static str> {
    let (mut old, mut new) = (parts::parts(old)?, parts::parts(new)?);
    if old == new {
        return Some("Comments and order");
    }
    let forget_names = |parts: &mut Parts| {
        parts.retain(|address, _| {
            let is_name = matches!(&address.path[..], [group, _, name] if group == "extension" && name == "name");
            !is_name
        });
    };
    forget_names(&mut old);
    forget_names(&mut new);
    (old == new).then_some("Names of extensions")
}

/// How one of the two files counts among the changes.
#[derive(Debug)]
pub(crate) enum News {
    Rows(Box<Both>),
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

/// `None`: there is nothing to say but that the file is another one. That goes for one that is gone or empty, too, because it takes nothing away.
pub(crate) fn news(store: &Store, name: &Name, old: &Tree, new: &Tree) -> Option<News> {
    let (old, new) = (text(store, name, old)?, text(store, name, new)?);
    if layers::is_bookmarks(name) {
        if is_blank(&new) {
            return None;
        }
        let row = of_bookmarks(&bookmarks(&old)?, &bookmarks(&new)?)?;
        let key = if is_blank(&old) {
            FIRST_BOOKMARKS
        } else {
            OF_BOOKMARKS
        };
        return Some(News::Whole(Difference {
            key: key.into(),
            ..row
        }));
    }
    let (was_silent, is_silent) = (is_silent(&old), is_silent(&new));
    if was_silent == is_silent {
        let both = Both::of(old, new).ok()?;
        // An empty file with another comment is just another file.
        let says = !both.rows.is_empty() || !is_silent;
        return says.then(|| News::Rows(Box::new(both)));
    }
    // In one of the two directions, single choices make no sense.
    let is_first = was_silent;
    let (from, to) = (
        doma_firefox::read(&old).ok()?,
        doma_firefox::read(&new).ok()?,
    );
    let switches = switches(&from, &to);
    let mut opens = switches.iter().any(|row| row.difference.sensitive);
    let mut texts = Vec::new();
    if is_first {
        texts.push(words::FIRST_SETTINGS.to_string());
        let mut all = in_firefox(&Known::default(), &to.known).into_iter();
        opens |= all.any(|row| row.difference.sensitive);
    }
    let key = match switches.first() {
        _ if is_first => FIRST_SETTINGS.to_string(),
        Some(row) => row.difference.key.clone(),
        None => return None,
    };
    texts.extend(switches.into_iter().map(|row| row.difference.text));
    Some(News::Whole(difference(key, texts.join(", "), opens)))
}

fn bookmarks(text: &str) -> Option<Bookmarks> {
    let read = doma_firefox::read_bookmarks(text).ok();
    read.map(|read| read.tree)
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
    if file == BOOKMARKS {
        let Some(to) = bookmarks(to).filter(|_| !is_blank(to)) else {
            return Vec::new();
        };
        let from = bookmarks(from).unwrap_or_default();
        let first = of_bookmarks(&from, &to);
        let lines = words::bookmark_questions(&steps(&from, &to)).into_iter();
        // The first line only counts, as the row does.
        let lines = lines
            .skip(1)
            .map(|line| difference(OF_BOOKMARKS, line, true));
        return first.into_iter().chain(lines).collect();
    }
    let from = doma_firefox::read(from).unwrap_or_default();
    let rows = match doma_firefox::read(to) {
        Ok(read) if is_silent(to) => switches(&from, &read),
        Ok(read) => rows(&from, &read),
        Err(_) => Vec::new(),
    };
    let lines = rows.into_iter().flat_map(|row| {
        let one = row.difference;
        match row.more.is_empty() {
            true => vec![one],
            false => {
                let lines = row.more.into_iter();
                let with = |text| Difference {
                    text,
                    ..one.clone()
                };
                lines.map(with).collect()
            }
        }
    });
    lines.collect()
}

/// The same for two states of the folder.
pub(crate) fn between(store: &Store, name: &Name, from: &Tree, to: &Tree) -> Vec<Difference> {
    let file = match layers::is_bookmarks(name) {
        true => BOOKMARKS,
        false => SETTINGS,
    };
    let from = text(store, name, from).unwrap_or_default();
    let to = text(store, name, to).unwrap_or_default();
    differences(file, &from, &to)
}

/// What a visit to another version changes in Firefox, or the way back. Bookmarks stay as they are.
pub(crate) fn on_a_visit(store: &Store, name: &Name, from: &Tree, to: &Tree) -> Vec<Difference> {
    let of = |tree: &Tree| text(store, name, tree).unwrap_or_default();
    let (from, to) = (of(from), of(to));
    // A version from before says nothing. So Firefox stays as it is there, and on the way back it is so already.
    if layers::is_bookmarks(name) || is_silent(&from) || is_silent(&to) {
        return Vec::new();
    }
    let (Ok(from), Ok(mut to)) = (doma_firefox::read(&from), doma_firefox::read(&to)) else {
        return Vec::new();
    };
    if !Switch::Settings.is_on(to.switches) {
        return Vec::new();
    }
    stays(&from.known.settings, &mut to.known.settings);
    let rows = in_firefox(&from.known, &to.known);
    rows.into_iter().map(|row| row.difference).collect()
}

/// Puts into the settings of another version what Firefox keeps although that version doesn't have it: containers with everything in them, and
/// extensions, which are only turned off.
fn stays(from: &Settings, to: &mut Settings) {
    let keep = |to: &mut Settings, key: Key| match from.get(&key) {
        Some(value) => _ = to.insert(key, value.clone()),
        None => _ = to.remove(&key),
    };
    // Without them, all tabs in one would close.
    keep(to, Key::preference(list::USE_CONTAINERS));
    let usual = USUAL_CONTAINERS.iter().map(|(number, ..)| *number);
    let numbers: BTreeSet<u32> = from
        .keys()
        .filter_map(|key| match key {
            Key::Container(number) => Some(*number),
            _ => None,
        })
        .chain(usual.clone())
        .collect();
    let gone = Value::Container(Container::Gone);
    let is_there = |side: &Settings, number: u32| match side.get(&Key::Container(number)) {
        Some(one) => *one != gone,
        None => usual.clone().any(|usual| usual == number),
    };
    let mut is_kept = false;
    for number in numbers {
        if is_there(from, number) && !is_there(to, number) {
            is_kept = true;
            keep(to, Key::Container(number));
        }
    }
    if is_kept {
        keep(to, Key::ContainerOrder);
    }
    for (key, value) in from {
        if let Value::Extension(one) = value
            && !to.contains_key(key)
        {
            let mut one = one.clone();
            // Which theme is on says another line.
            one.enabled &= one.kind == ExtensionKind::Theme;
            to.insert(key.clone(), Value::Extension(one));
        }
    }
}

/// Another version's `firefox.toml` with the switches of today. They say what of Firefox gets into this profile, which is about the owner and not
/// about the setup of that time. `None`: they are the same, or nobody can say.
pub(crate) fn with_switches_of(now: &str, version: &str) -> Option<String> {
    if is_blank(now) {
        return None;
    }
    let of = |text: &str| doma_firefox::read(text).ok().map(|read| read.switches);
    let (now, then) = (of(now)?, of(version)?);
    let mut text = (now != then).then(|| version.to_string())?;
    for one in Switch::ALL {
        text = turn(&text, one, one.is_on(now)).ok()?;
    }
    Some(text)
}

/// What a version is called after this change. No site, no title and no name is in it. `None`: it isn't about Firefox.
pub(crate) fn for_a_message(change: &Difference) -> Option<&'static str> {
    match change.key.as_str() {
        OF_BOOKMARKS | FIRST_BOOKMARKS => Some(words::BOOKMARKS_VERSION),
        key => key.starts_with(KEY).then_some(words::SETTINGS_VERSION),
    }
}

/// Two `firefox.toml` as one, if one of them says nothing. That one takes nothing away, and only the switches are put together. `None`: both say
/// something, or one of them can't be read.
pub(crate) fn only_one_says(base: &str, here: &str, there: &str) -> Option<String> {
    let mut text = match (is_silent(here), is_silent(there)) {
        (false, false) => return None,
        (true, false) => there,
        (_, true) => here,
    }
    .to_string();
    let read = |text: &str| doma_firefox::read(text).ok().map(|read| read.switches);
    let base = read(base).unwrap_or_default();
    // An empty file has turned nothing on.
    let of = |side: &str| match is_blank(side) {
        true => Some(base),
        false => read(side),
    };
    let (ours, theirs) = (of(here)?, of(there)?);
    for one in Switch::ALL {
        let is_ours = one.is_on(ours) != one.is_on(base);
        let is_on = one.is_on(if is_ours { ours } else { theirs });
        text = turn(&text, one, is_on).ok()?;
    }
    Some(text)
}

/// Two `firefox-bookmarks.toml` as one. Nobody has to answer anything, because whatever both have changed is there twice afterwards. `None` if one
/// of them can't be read, or if the other side has something in it that would get lost: a newer Doma can have written it.
pub(crate) fn merge_bookmarks(base: &str, here: &str, there: &str) -> Option<String> {
    match (is_blank(here), is_blank(there)) {
        (true, _) => return Some(there.into()),
        (_, true) => return Some(here.into()),
        _ => {}
    }
    let theirs = doma_firefox::read_bookmarks(there).ok()?;
    let theirs = theirs.is_whole.then_some(theirs.tree)?;
    let base = bookmarks(base).unwrap_or_default();
    let tree = doma_firefox::merge_bookmarks(&base, &bookmarks(here)?, &theirs);
    doma_firefox::write_bookmarks(here, &tree.for_profile().0).ok()
}

/// Both sides of `firefox.toml`, for the words of the questions about it.
#[derive(Debug)]
pub(crate) struct Sides {
    here: Read,
    there: Read,
    /// Whatever has a name.
    all: Settings,
}

impl Sides {
    pub(crate) fn of(here: &str, there: &str) -> Sides {
        let read = |text: &str| doma_firefox::read(text).unwrap_or_default();
        let (here, there) = (read(here), read(there));
        let mut all = there.known.settings.clone();
        all.extend(here.known.settings.clone());
        Sides { here, there, all }
    }

    /// What the question about this line is called.
    pub(crate) fn label(&self, line: &str) -> String {
        words::label(line, &self.all)
    }

    /// What both sides say about it. `None`: there are no words for it.
    pub(crate) fn say(&self, line: &str) -> [Option<String>; 2] {
        [&self.here, &self.there].map(|side| words::side(line, side))
    }

    /// Whether both have chosen the same, and only the lines are different: one of them says what is so without a line, too.
    pub(crate) fn agree(&self, line: &str) -> bool {
        let Some(key) = doma_firefox::key_of(line) else {
            return false;
        };
        let of = |side: &Read| -> Option<Settings> {
            let is_known = !side.known.unknown.has(&key);
            let value = side.known.settings.get(&key).cloned();
            is_known.then(|| {
                value
                    .map(|value| (key.clone(), value))
                    .into_iter()
                    .collect()
            })
        };
        // The rows of buttons are one value.
        !matches!(key, Key::Toolbar(_) | Key::ContainerOrder)
            && of(&self.here)
                .zip(of(&self.there))
                .is_some_and(|(here, there)| doma_firefox::changes(&here, &there).is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCKER: &str = "[extension.\"uBlock0@raymondhill.net\"]\nname = \"uBlock Origin\"\n";
    const PAGE: &str = "[firefox-settings]\n\"browser.startup.page\" = 3\n";
    const OFF: &str = "[firefox]\nsettings = false\n";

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
                opens("Firefox: “uBlock Origin” added (uBlock0@raymondhill.net)"),
                opens("Firefox: camera allowed for https://a3.example"),
                opens("Firefox: camera allowed for https://a4.example"),
                (false, "Firefox: Open previous windows and tabs".into()),
                (false, "Firefox: 3 websites".into()),
            ]
        );
        let rows = both(PAGE, &to).rows;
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
        let sizes: Vec<usize> = rows.iter().map(|row| row.choices.len()).collect();
        assert_eq!(sizes, [1, 1, 1, 3]);
    }

    #[test]
    fn an_engine_that_becomes_the_default_has_its_name() {
        let docs = "[firefox-search]\ndefault = \"ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e\"\n[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]\nname = \"Docs\"\nurl = \"https://docs.example/?q={searchTerms}\"\n";
        assert_eq!(
            said("", docs),
            [
                (true, "Firefox: searches with “Docs” (docs.example)".into()),
                (
                    true,
                    "Firefox: search engine “Docs” added (docs.example)".into()
                ),
            ]
        );
    }

    /// A row can be cut off at its end, but whoever decides sees each of them.
    #[test]
    fn each_new_home_page_has_a_line() {
        let pages = "[firefox-settings]\n\"browser.startup.homepage\" = \"https://good.example/|https://evil.example/\"\n";
        assert_eq!(
            said("", pages),
            [
                (true, "Firefox: Homepage: https://good.example/".into()),
                (true, "Firefox: Homepage: https://evil.example/".into()),
            ]
        );
        assert_eq!(both(BLOCKER, &format!("{BLOCKER}{pages}")).rows.len(), 1);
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
                    "Firefox: camera not allowed for https://a8.example".into()
                ),
            ]
        );
        let rows = both(&many, &rest).rows;
        assert_eq!(rows[0].difference.key, "in-firefox.gone sites");
        assert_eq!(rows[1].difference.key, "in-firefox.sites");
    }

    /// The service commits none of these by itself, so each has the key for it.
    #[test]
    fn a_blocker_among_many_that_go_has_a_row() {
        let named = |at: usize| format!("[extension.\"a{at}@b\"]\nname = \"A{at}\"\n");
        let many: String = (0..7).map(named).collect();
        let rows = both(&format!("{PAGE}{many}{BLOCKER}"), PAGE).rows;
        assert_eq!(rows.len(), 8);
        let all = |is: &dyn Fn(&Row) -> bool| rows.iter().all(is);
        assert!(all(
            &|row| row.choices.len() == 1 && row.difference.sensitive
        ));
        assert!(all(&|row| row
            .difference
            .key
            .starts_with("in-firefox.gone extension ")));
        let blocker = "Firefox: “uBlock Origin” removed (uBlock0@raymondhill.net)";
        assert!(rows.iter().any(|row| row.difference.text == blocker));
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
    fn a_switch_is_a_row_and_turning_it_on_puts_something_private_there() {
        let off = (false, "Firefox settings in your profile: off".to_string());
        let on = (true, "Firefox settings in your profile: on".to_string());
        for (from, to, row) in [
            ("", OFF, &off),
            (BLOCKER, OFF, &off),
            (PAGE, &format!("{PAGE}{OFF}"), &off),
            (OFF, "[firefox]\nsettings = true\n", &on),
            // Taking the line out, or the whole file, is the same.
            (OFF, "[firefox]\n", &on),
            (OFF, "", &on),
            (&format!("{PAGE}{OFF}"), PAGE, &on),
        ] {
            assert_eq!(said(from, to), std::slice::from_ref(row), "{from} {to}");
        }
        let marks = said(OFF, &format!("{OFF}bookmarks = false\n"));
        assert_eq!(
            marks,
            [(false, "Firefox bookmarks in your profile: off".into())]
        );
        // It goes into a version alone, and so does everything else.
        let both = both(PAGE, &format!("{PAGE}{BLOCKER}{OFF}"));
        let name = Name::from(SETTINGS);
        let texts: Vec<String> = both
            .rows
            .iter()
            .map(|row| both.with(&name, &row.choices.iter().collect()).unwrap())
            .collect();
        assert_eq!(
            texts,
            [format!("{PAGE}\n{BLOCKER}"), format!("{PAGE}\n{OFF}")]
        );
    }

    #[test]
    fn a_line_that_cant_be_read_is_in_no_row() {
        let odd = PAGE.replace('3', "\"x\"");
        let rows = both(PAGE, &format!("{odd}{BLOCKER}")).rows;
        let rows: Vec<&str> = rows
            .iter()
            .map(|row| row.difference.text.as_str())
            .collect();
        assert_eq!(
            rows,
            ["Firefox: “uBlock Origin” added (uBlock0@raymondhill.net)"]
        );
        let odd = both(PAGE, &odd);
        assert!(odd.rows.is_empty() && odd.only.is_none());
    }

    #[test]
    fn what_nobody_has_chosen_is_called_by_what_it_is() {
        let only = |from: &str, to: &str| {
            let both = both(from, to);
            assert!(both.rows.is_empty(), "{to}");
            both.only
        };
        let comments = Some("Comments and order");
        assert_eq!(only(PAGE, &format!("# Mine\n{PAGE}")), comments);
        let other = BLOCKER.replace("uBlock Origin", "Old toolbar thing");
        assert_eq!(only(BLOCKER, &other), Some("Names of extensions"));
        // A newer Doma knows what this is.
        assert_eq!(only(PAGE, &format!("{PAGE}[later]\nx = 1\n")), None);
        let usual = format!("{PAGE}\"general.autoScroll\" = false\n");
        assert_eq!(only(PAGE, &usual), None);
    }

    #[test]
    fn some_rows_go_into_a_version_and_the_others_wait() {
        let to = [PAGE, BLOCKER, &site(1, "block")]
            .concat()
            .replace('3', "1");
        let both = both(&format!("# Mine\n{PAGE}"), &to);
        let blocker: BTreeSet<&Choice> = both.rows[0].choices.iter().collect();
        assert!(!both.is_all(&blocker));
        let name = Name::from(SETTINGS);
        let text = both.with(&name, &blocker).unwrap();
        assert_eq!(text, format!("# Mine\n{PAGE}\n{BLOCKER}"));
        let all: BTreeSet<&Choice> = both.rows.iter().flat_map(|row| &row.choices).collect();
        assert!(both.is_all(&all));
    }

    /// As the service writes one click after the other. Otherwise the version and the file would say the same in another order, and that would stay
    /// a change for ever.
    #[test]
    fn clicks_in_any_order_leave_nothing_behind() {
        let start = "# Mine.\n[firefox-settings]\n\"browser.sessionstore.newTabOnRestore\" = true\n\n[extension.\"a@a.example\"]\nname = \"A\"\n\n[site.\"https://a.example\"]\ncamera = \"block\"\n";
        let all = doma_firefox::read(
            "[firefox-settings]\n\"browser.startup.page\" = 3\n\"browser.uidensity\" = 2\n\"browser.contentblocking.category\" = \"strict\"\n[firefox-window]\nzoom = 125\n[firefox-search]\ndefault = \"ddg\"\n[extension.\"a@a.example\"]\nname = \"A\"\nenabled = false\n[extension.\"b@b.example\"]\nname = \"B\"\n[container.6]\nname = \"Shop\"\ncolor = \"red\"\nicon = \"cart\"\n[site.\"https://a.example\"]\nmicrophone = \"block\"\ncamera = \"block\"\n[open-file.\"application/pdf\"]\ndo = \"ask\"\n",
        );
        let all = all.unwrap().known.settings;
        let from = doma_firefox::read(start).unwrap().known.settings;
        let mut clicks: Vec<Changes> = doma_firefox::changes(&from, &all)
            .into_iter()
            .filter(|(_, value)| value.is_some())
            .map(|change| Changes::from([change]))
            .collect();
        clicks.push(Changes::from([(
            Key::preference("browser.sessionstore.newTabOnRestore"),
            None,
        )]));
        assert_eq!(clicks.len(), 11);
        let name = Name::from(SETTINGS);
        let is_whole = |order: &[usize]| {
            let write = |text: String, at: &usize| doma_firefox::write(&text, &clicks[*at]);
            let new = order
                .iter()
                .try_fold(start.to_string(), write)
                .expect("each click can be written");
            let both = both(start, &new);
            let choices = both.rows.iter().flat_map(|row| &row.choices).collect();
            assert_eq!(both.with(&name, &choices).unwrap(), new, "{order:?}");
        };
        let count = clicks.len();
        for one in 0..count {
            for two in (0..count).filter(|two| *two != one) {
                is_whole(&[one, two]);
                for three in (0..count).filter(|three| ![one, two].contains(three)) {
                    is_whole(&[one, two, three]);
                }
            }
        }
        // What somebody has written by hand beside them still waits.
        let new = doma_firefox::write(start, &clicks[0]).unwrap() + "# And this.\n";
        let both = both(start, &new);
        let choices = both.rows.iter().flat_map(|row| &row.choices).collect();
        assert_ne!(both.with(&name, &choices).unwrap(), new);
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
                "Bookmark “Bank”: bonk.example instead of bank.example",
                "Bookmark “Doma” added: doma.example",
            ]
        );
        assert_eq!(of(&old, &old), [""; 0]);
    }

    /// During a visit, Doma takes nothing out of Firefox that somebody would miss for good.
    #[test]
    fn what_firefox_keeps_on_a_visit_is_no_change() {
        let known = |text: &str| doma_firefox::read(text).unwrap().known;
        let shop = "[container.6]\nname = \"Shop\"\ncolor = \"red\"\nicon = \"cart\"\nplace = 1\n";
        let theme = "[extension.\"t@t\"]\nname = \"T\"\nkind = \"theme\"\n";
        let quiet = "[extension.\"q@q\"]\nname = \"Q\"\nenabled = false\n";
        let from = known(&[PAGE, BLOCKER, shop, theme, quiet].concat());
        let on_the_way = |to: &str| -> Vec<String> {
            let mut to = known(to);
            stays(&from.settings, &mut to.settings);
            let rows = in_firefox(&from, &to).into_iter();
            rows.map(|row| row.difference.text).collect()
        };
        let off = "Firefox: “uBlock Origin” off (uBlock0@raymondhill.net)";
        assert_eq!(on_the_way(PAGE), [off]);
        let without = "[container.4]\ngone = true\n";
        assert_eq!(on_the_way(&[PAGE, without].concat()), [off]);
        let none = "[firefox-settings]\n\"privacy.userContext.enabled\" = false\n";
        assert_eq!(
            on_the_way(none),
            [off, "Firefox: turned off: Open previous windows and tabs"]
        );
        // What that version has beside them comes.
        let more = shop.replace("6", "7").replace("Shop", "Work");
        assert_eq!(
            on_the_way(&[PAGE, BLOCKER, &more].concat()),
            ["Firefox: container “Work” added"]
        );
    }

    #[test]
    fn the_switches_of_today_stay() {
        assert_eq!(with_switches_of(PAGE, PAGE), None);
        let off = with_switches_of(OFF, PAGE).unwrap();
        assert_eq!(off, format!("{PAGE}\n{OFF}"));
        assert_eq!(with_switches_of(PAGE, &off).as_deref(), Some(PAGE));
        assert!(with_switches_of(OFF, "").unwrap().ends_with(OFF));
        // Nobody knows what somebody has chosen today.
        assert_eq!(with_switches_of("", &off), None);
        assert_eq!(with_switches_of("[", &off), None);
    }

    #[test]
    fn a_side_that_says_nothing_only_brings_its_switches() {
        let only = |base: &str, here: &str, there: &str| only_one_says(base, here, there);
        assert_eq!(only(PAGE, PAGE, BLOCKER), None);
        let off = format!("{PAGE}\n{OFF}");
        assert_eq!(only("", OFF, PAGE), Some(off.clone()));
        assert_eq!(only("", PAGE, OFF), Some(off.clone()));
        // Turned on there, and here is what was before.
        assert_eq!(only(OFF, OFF, PAGE).as_deref(), Some(PAGE));
        // An empty file turns nothing on.
        assert_eq!(only(&off, "", &off), Some(off.clone()));
        assert_eq!(only(&off, &off, "# Mine\n"), Some(off.clone()));
        assert_eq!(only("", "[", OFF), None);
    }

    #[test]
    fn a_version_says_nothing_about_what_somebody_does() {
        let to = [PAGE, BLOCKER, &site(1, "allow"), OFF].concat();
        for one in differences(SETTINGS, "", &to) {
            assert_eq!(for_a_message(&one), Some("Firefox settings"));
        }
        let marks = "[folders]\ntoolbar = [{ url = \"https://a.example/\" }]\n";
        for one in differences(BOOKMARKS, "", marks) {
            assert_eq!(for_a_message(&one), Some("Bookmarks in Firefox"));
        }
        let other = difference("services.printing", "Printing on", false);
        assert_eq!(for_a_message(&other), None);
    }

    #[test]
    fn two_sides_agree_if_only_the_lines_are_different() {
        let page = "firefox-settings.\"browser.startup.page\"";
        let with = |number: &str| PAGE.replace('3', number);
        let agree = |here: &str, there: &str| Sides::of(here, there).agree(page);
        // 1 is as Firefox comes.
        assert!(agree(BLOCKER, &with("1")));
        assert!(!agree(BLOCKER, PAGE) && !agree(PAGE, &with("1")));
        // Nobody knows what this means.
        assert!(!agree(BLOCKER, &with("\"x\"")));
    }
}
