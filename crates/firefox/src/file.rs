//! `firefox.toml`, in the folder of one computer. One table for each thing, by an ID that stays the same:
//!
//! ```toml
//! [firefox-settings]
//! "browser.startup.page" = 3  # Open previous windows and tabs
//!
//! [extension."uBlock0@raymondhill.net"]
//! name = "uBlock Origin"
//! enabled = false
//!
//! [site."https://meet.example"]
//! camera = "allow"
//! ```
//!
//! `[firefox]` in it has the two [switches](Switch), and nothing that somebody has chosen in Firefox. They are in here and not in `doma.toml`,
//! because an older Doma refuses a key there that it doesn't know, and takes this file along as it is.
//!
//! Whoever writes changes only the lines that have to change. Comments, the order and lines of a newer Doma stay.

use crate::check::{Why, check, is_uuid};
use crate::key::{Key, Part, Permission, Row};
use crate::limits;
use crate::list;
use crate::look::Switches;
use crate::value::{
    Changes, Container, Does, Engine, Extension, ExtensionKind, Handler, Known, OwnEngine, Rule,
    Settings, Value, apply, containers_in_order, sleeps_until, tidy,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike, Value as Toml};

/// Relative to the folder of the computer.
pub const SETTINGS: &str = "firefox.toml";

const ABOUT: &str = "# What you have chosen in Firefox. Doma writes it as you click there. Firefox takes a change of this file at its next start.\n";

const SWITCHES: &str = "firefox";
const PREFERENCES: &str = "firefox-settings";
const WINDOW: &str = "firefox-window";
const TOOLBAR: &str = "toolbar";
const SEARCH: &str = "firefox-search";
const ENGINE: &str = "search-engine";
const EXTENSION: &str = "extension";
const CONTAINER: &str = "container";
const SITE: &str = "site";
const FILE: &str = "open-file";
const LINK: &str = "open-link";

/// One of the two lines below `[firefox]`. Both are on, and only `false` is ever written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Switch {
    /// Whether what somebody chooses in Firefox gets into the profile, and what the profile says into Firefox.
    Settings,
    /// The same for the bookmarks. They have a file of their own, and their switch is in this one.
    Bookmarks,
}

impl Switch {
    pub const ALL: [Switch; 2] = [Switch::Settings, Switch::Bookmarks];

    pub fn name(self) -> &'static str {
        match self {
            Switch::Settings => "settings",
            Switch::Bookmarks => "bookmarks",
        }
    }

    pub fn is_on(self, switches: Switches) -> bool {
        match self {
            Switch::Settings => switches.settings,
            Switch::Bookmarks => switches.bookmarks,
        }
    }
}

/// What a file says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub switches: Switches,
    /// What counts. A key with something in it that is refused is unknown: it doesn't move, and that isn't the same as taken out.
    pub known: Known,
    /// What doesn't count, for **Your changes**.
    pub notes: Vec<Note>,
    /// Each line in it counts, and none is from a newer Doma. For [`FileNow`](crate::look::FileNow).
    pub is_whole: bool,
}

/// A line that doesn't count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Where it is: `extension."a@b".name`.
    pub entry: String,
    pub why: Why,
}

/// The whole file says nothing. It stays as it is, and nothing moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Broken {
    TooLong,
    /// It isn't TOML from this line on.
    NotToml {
        line: Option<usize>,
    },
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Broken::TooLong => f.write_str("it is too long"),
            Broken::NotToml { line: Some(line) } => write!(f, "there is a mistake in line {line}"),
            Broken::NotToml { line: None } => f.write_str("there is a mistake in it"),
        }
    }
}

impl std::error::Error for Broken {}

pub(crate) fn parsed(text: &str, longest: usize) -> Result<DocumentMut, Broken> {
    if text.len() > longest {
        return Err(Broken::TooLong);
    }
    text.parse().map_err(|why: toml_edit::TomlError| {
        let before = why.span().and_then(|span| text.get(..span.start));
        Broken::NotToml {
            line: before.map(|before| before.matches('\n').count() + 1),
        }
    })
}

/// Whether there is nothing in it. **Then it says nothing,** and doesn't take anything away.
pub fn is_blank(text: &str) -> bool {
    let is_nothing = |line: &str| line.trim().is_empty() || line.trim_start().starts_with('#');
    text.trim_start_matches('\u{feff}').lines().all(is_nothing)
}

/// Whether `firefox.toml` says nothing about what somebody has chosen in Firefox: it is [blank](is_blank), or it has only the
/// [switches](Switch). **Such a file takes nothing away either.**
pub fn is_silent(text: &str) -> bool {
    let is_switches = |(group, item): (&str, &Item)| group == SWITCHES && item.is_table_like();
    let has_only_switches = |file: DocumentMut| file.iter().all(is_switches);
    is_blank(text) || parsed(text, limits::SETTINGS_FILE).is_ok_and(has_only_switches)
}

fn name(text: &str) -> String {
    toml_edit::Key::new(text).display_repr().into_owned()
}

/// Goes through one table and remembers which of its lines nobody has asked for.
struct Fields<'a> {
    table: &'a dyn TableLike,
    seen: BTreeSet<&'static str>,
    wrong: Option<(&'static str, Why)>,
}

impl<'a> Fields<'a> {
    fn new(table: &'a dyn TableLike) -> Fields<'a> {
        Fields {
            table,
            seen: BTreeSet::new(),
            wrong: None,
        }
    }

    fn get<T>(&mut self, name: &'static str, read: impl Fn(&'a Item) -> Option<T>) -> Option<T> {
        self.seen.insert(name);
        let item = self.table.get(name).filter(|item| !item.is_none())?;
        let value = read(item);
        if value.is_none() && self.wrong.is_none() {
            self.wrong = Some((name, Why::NoChoice));
        }
        value
    }

    fn text(&mut self, name: &'static str) -> Option<String> {
        self.get(name, |item| item.as_str().map(String::from))
    }

    fn flag(&mut self, name: &'static str) -> Option<bool> {
        self.get(name, Item::as_bool)
    }

    fn list(&mut self, name: &'static str) -> Option<Vec<String>> {
        self.get(name, texts)
    }
}

fn texts(item: &Item) -> Option<Vec<String>> {
    let list = item.as_array()?;
    list.iter()
        .map(|one| one.as_str().map(String::from))
        .collect()
}

impl Read {
    fn note(&mut self, entry: String, why: Why) {
        self.notes.push(Note { entry, why });
    }

    /// Takes one entry in, and says what is odd in it.
    fn take(
        &mut self,
        key: Key,
        value: Option<Value>,
        entry: &str,
        fields: Fields<'_>,
        settings: &mut Settings,
    ) {
        for (other, _) in fields.table.iter() {
            if !fields.seen.contains(other) {
                self.note(format!("{entry}.{}", name(other)), Why::NoSuchLine);
            }
        }
        if let Some((field, why)) = fields.wrong {
            self.note(format!("{entry}.{field}"), why);
            self.known.unknown.keys.insert(key);
            return;
        }
        if let Some(value) = value {
            self.put(key, value, entry.into(), settings);
        }
    }

    fn put(&mut self, key: Key, value: Value, entry: String, settings: &mut Settings) {
        match check(&key, &value) {
            Ok(()) => _ = settings.insert(key, value),
            // As if it weren't there. Half an entry is what is left when one side of a merge has removed it.
            Err(why @ Why::Lacks(_)) => self.note(entry, why),
            Err(why) => {
                self.note(entry, why);
                self.known.unknown.keys.insert(key);
            }
        }
    }
}

/// Reads the whole file. `Err`: it says nothing at all.
pub fn read(text: &str) -> Result<Read, Broken> {
    read_lines(text).map(|(read, _)| read)
}

/// The same with all lines as they stand there, also those that say nothing. So two texts tell which lines somebody has changed.
pub(crate) fn read_lines(text: &str) -> Result<(Read, Settings), Broken> {
    let file = parsed(text, limits::SETTINGS_FILE)?;
    let mut read = Read::default();
    let mut settings = Settings::new();
    let mut places: BTreeMap<u32, usize> = BTreeMap::new();
    let mut is_newer = false;
    for (group, item) in file.iter() {
        // A table of a newer Doma stays, and nobody needs to hear of it.
        let is_known = [
            SWITCHES,
            PREFERENCES,
            WINDOW,
            SEARCH,
            ENGINE,
            EXTENSION,
            CONTAINER,
            SITE,
            FILE,
            LINK,
        ];
        if !is_known.contains(&group) {
            is_newer = true;
            continue;
        }
        let Some(table) = item.as_table_like() else {
            read.note(group.into(), Why::NoSuchLine);
            continue;
        };
        match group {
            SWITCHES => {
                let mut fields = Fields::new(table);
                // Whoever has written something else there didn't want it on.
                let mut is_on = |one: Switch| {
                    let flag = fields.flag(one.name());
                    flag.unwrap_or(!table.contains_key(one.name()))
                };
                read.switches = Switches {
                    settings: is_on(Switch::Settings),
                    bookmarks: is_on(Switch::Bookmarks),
                };
                read.rest(group, fields);
            }
            PREFERENCES => {
                for (preference, item) in table.iter() {
                    let entry = format!("{group}.{}", name(preference));
                    let value = match item.as_value() {
                        Some(Toml::Boolean(flag)) => Some(Value::Flag(*flag.value())),
                        Some(Toml::Integer(number)) => Some(Value::Number(*number.value())),
                        Some(Toml::String(text)) => Some(Value::Text(text.value().clone())),
                        _ => None,
                    };
                    let key = Key::preference(preference);
                    match value {
                        // It isn't for Doma, whatever it says.
                        _ if list::find(preference).is_none() => read.note(entry, Why::NotTaken),
                        Some(value) => read.put(key, value, entry, &mut settings),
                        None => {
                            read.note(entry, Why::NoChoice);
                            read.known.unknown.keys.insert(key);
                        }
                    }
                }
            }
            WINDOW => window(table, &mut read, &mut settings),
            SEARCH => {
                let mut fields = Fields::new(table);
                let default = fields.text("default").map(Value::Text);
                let order = fields.list("order").map(Value::List);
                let all = [
                    ("default", Key::DefaultEngine, default),
                    ("order", Key::EngineOrder, order),
                ];
                for (field, key, value) in all {
                    match value {
                        Some(value) => {
                            read.put(key, value, format!("{SEARCH}.{field}"), &mut settings);
                        }
                        None if table.contains_key(field) => {
                            read.known.unknown.keys.insert(key);
                        }
                        None => {}
                    }
                }
                read.rest(group, fields);
            }
            _ => {
                for (id, item) in table.iter() {
                    let entry = format!("{group}.{}", name(id));
                    let Some(table) = item.as_table_like() else {
                        read.note(entry, Why::NoSuchLine);
                        continue;
                    };
                    let mut fields = Fields::new(table);
                    match group {
                        ENGINE => {
                            let value = engine(id, &mut fields);
                            let key = Key::Engine(id.into());
                            read.take(key, Some(value), &entry, fields, &mut settings);
                        }
                        EXTENSION => {
                            let value = extension(&mut fields);
                            let key = Key::Extension(id.into());
                            read.take(key, Some(value), &entry, fields, &mut settings);
                        }
                        CONTAINER => {
                            let Ok(number) = id.parse() else {
                                read.note(entry, Why::NoSuchLine);
                                continue;
                            };
                            let place = fields.get("place", |item| {
                                usize::try_from(item.as_integer()?)
                                    .ok()
                                    .filter(|at| *at > 0)
                            });
                            let value = container(&mut fields);
                            if let Some(place) = place {
                                places.insert(number, place);
                            }
                            // One of the usual four that is only in another place says nothing else.
                            let is_nothing = value.is_none() && (1..=4).contains(&number);
                            let value = match is_nothing {
                                true => None,
                                false => Some(value.unwrap_or(Container::Here {
                                    name: String::new(),
                                    color: String::new(),
                                    icon: String::new(),
                                })),
                            };
                            let key = Key::Container(number);
                            let value = value.map(Value::Container);
                            read.take(key, value, &entry, fields, &mut settings);
                        }
                        SITE => {
                            for one in Permission::ALL {
                                let rule = fields.get(one.name(), |item| {
                                    let name = item.as_str()?;
                                    Rule::ALL.into_iter().find(|rule| rule.name() == name)
                                });
                                let key = Key::Site(id.into(), one);
                                if let Some((field, why)) = fields.wrong.take() {
                                    read.note(format!("{entry}.{field}"), why);
                                    read.known.unknown.keys.insert(key);
                                } else if let Some(rule) = rule {
                                    let entry = format!("{entry}.{}", one.name());
                                    read.put(key, Value::Site(rule), entry, &mut settings);
                                }
                            }
                            read.rest(&entry, fields);
                        }
                        _ => {
                            let key = match group {
                                FILE => Key::File(id.into()),
                                _ => Key::Link(id.into()),
                            };
                            let value = handler(&mut fields);
                            match value {
                                // `take` says what is wrong.
                                _ if fields.wrong.is_some() => {
                                    read.take(key, None, &entry, fields, &mut settings);
                                }
                                Ok(value) => {
                                    let value = Some(Value::Kind(value));
                                    read.take(key, value, &entry, fields, &mut settings);
                                }
                                Err(why) => {
                                    read.note(entry, why);
                                    if !matches!(why, Why::Lacks(_)) {
                                        read.known.unknown.keys.insert(key);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !places.is_empty() {
        let order = Value::Numbers(placed(&settings, &places));
        settings.insert(Key::ContainerOrder, order);
    }
    for (key, value) in &settings {
        if let Some(what) = sleeps_until(&settings, key, value)
            && let Key::Preference(preference) = key
        {
            let entry = format!("{PREFERENCES}.{}", name(preference));
            read.note(entry, Why::Until(what));
        }
    }
    let lines = settings.clone();
    tidy(&mut settings);
    for part in Part::SETTINGS {
        if settings.keys().filter(|key| key.part() == part).count() > limits::ENTRIES {
            read.note(part.name().into(), Why::TooMany);
            read.known.unknown.parts.insert(part);
        }
    }
    let unknown = &read.known.unknown;
    settings.retain(|key, _| !unknown.has(key));
    read.known.settings = settings;
    read.is_whole = !is_newer && read.notes.is_empty();
    Ok((read, lines))
}

impl Read {
    /// For tables whose lines are keys of their own.
    fn rest(&mut self, entry: &str, fields: Fields<'_>) {
        if let Some((field, why)) = fields.wrong {
            self.note(format!("{entry}.{field}"), why);
        }
        for (other, _) in fields.table.iter() {
            if !fields.seen.contains(other) {
                self.note(format!("{entry}.{}", name(other)), Why::NoSuchLine);
            }
        }
    }
}

fn window(table: &dyn TableLike, read: &mut Read, settings: &mut Settings) {
    let mut fields = Fields::new(table);
    fields.seen.insert(TOOLBAR);
    let theme = fields.text("theme").map(Value::Text);
    let menu_bar = fields.flag("menu-bar").map(Value::Flag);
    let zoom = fields.get("zoom", Item::as_integer).map(Value::Number);
    let all = [
        ("theme", Key::Theme, theme),
        ("menu-bar", Key::MenuBar, menu_bar),
        ("zoom", Key::Zoom, zoom),
    ];
    for (field, key, value) in all {
        match value {
            Some(value) => read.put(key, value, format!("{WINDOW}.{field}"), settings),
            None if table.contains_key(field) => _ = read.known.unknown.keys.insert(key),
            None => {}
        }
    }
    read.rest(WINDOW, fields);
    let Some(toolbar) = table.get(TOOLBAR) else {
        return;
    };
    let entry = format!("{WINDOW}.{TOOLBAR}");
    let Some(toolbar) = toolbar.as_table_like() else {
        read.note(entry, Why::NoSuchLine);
        read.known.unknown.parts.insert(Part::Toolbar);
        return;
    };
    let mut fields = Fields::new(toolbar);
    let version = fields.get("version", Item::as_integer).map(Value::Number);
    let known = fields.list("known").map(Value::List);
    let mut all = vec![
        ("version", Key::ToolbarVersion, version),
        ("known", Key::ToolbarKnown, known),
    ];
    for row in Row::ALL {
        let buttons = fields.list(row.name()).map(Value::List);
        all.push((row.name(), Key::Toolbar(row), buttons));
    }
    for (field, key, value) in all {
        match value {
            Some(value) => read.put(key, value, format!("{entry}.{field}"), settings),
            None if toolbar.contains_key(field) => _ = read.known.unknown.keys.insert(key),
            None => {}
        }
    }
    read.rest(&entry, fields);
}

fn engine(id: &str, fields: &mut Fields<'_>) -> Value {
    let name = fields.text("name");
    let url = fields.text("url");
    let suggestions = fields.text("suggestions");
    // Firefox's own ones have a word for an ID, and nobody can give them another address.
    let is_own = name.is_some() || url.is_some() || suggestions.is_some() || is_uuid(id);
    Value::Engine(Engine {
        own: is_own.then(|| OwnEngine {
            name: name.unwrap_or_default(),
            url: url.unwrap_or_default(),
            suggestions,
        }),
        keyword: fields.text("keyword").filter(|word| !word.is_empty()),
        hidden: fields.flag("hidden").unwrap_or_default(),
    })
}

fn extension(fields: &mut Fields<'_>) -> Value {
    let kind = fields.get("kind", |item| match item.as_str()? {
        "extension" => Some(ExtensionKind::Extension),
        "theme" => Some(ExtensionKind::Theme),
        "dictionary" => Some(ExtensionKind::Dictionary),
        "language" => Some(ExtensionKind::Language),
        _ => None,
    });
    let shortcuts = fields.get("shortcuts", |item| {
        let table = item.as_table_like()?;
        let all = table.iter();
        all.map(|(command, keys)| Some((command.to_string(), keys.as_str()?.to_string())))
            .collect()
    });
    Value::Extension(Extension {
        name: fields.text("name").unwrap_or_default(),
        kind: kind.unwrap_or_default(),
        enabled: fields.flag("enabled").unwrap_or(true),
        private_windows: fields.flag("private-windows").unwrap_or_default(),
        shortcuts: shortcuts.unwrap_or_default(),
    })
}

/// `None`: it says nothing but its place.
fn container(fields: &mut Fields<'_>) -> Option<Container> {
    let name = fields.text("name");
    let color = fields.text("color");
    let icon = fields.text("icon");
    if fields.flag("gone") == Some(true) {
        return Some(Container::Gone);
    }
    if name.is_none() && color.is_none() && icon.is_none() {
        return None;
    }
    // One without all three lacks its name, whatever else it has.
    let is_whole = color.is_some() && icon.is_some();
    Some(Container::Here {
        name: name.filter(|_| is_whole).unwrap_or_default(),
        color: color.unwrap_or_default(),
        icon: icon.unwrap_or_default(),
    })
}

fn handler(fields: &mut Fields<'_>) -> Result<Handler, Why> {
    let endings = fields.list("endings").unwrap_or_default();
    let app = fields.text("app");
    let name = fields.text("name");
    let url = fields.text("url");
    let does = match fields.text("do").as_deref() {
        Some("save") => Does::Save,
        Some("ask") => Does::Ask,
        Some("firefox") => Does::Firefox,
        Some("system") => Does::System,
        Some("app") => Does::App(app.ok_or(Why::Lacks("app"))?),
        Some("website") => Does::Website {
            name: name.ok_or(Why::Lacks("name"))?,
            url: url.ok_or(Why::Lacks("url"))?,
        },
        Some(_) => return Err(Why::NoChoice),
        None => return Err(Why::Lacks("do")),
    };
    Ok(Handler { does, endings })
}

/// The order that these places give: each of them has its place, and the others fill the rest by their numbers.
fn placed(settings: &Settings, places: &BTreeMap<u32, usize>) -> Vec<u32> {
    let mut plain = settings.clone();
    plain.remove(&Key::ContainerOrder);
    let all = containers_in_order(&plain);
    let mut slots: Vec<Option<u32>> = vec![None; all.len()];
    let mut late = Vec::new();
    let (with, without): (Vec<u32>, Vec<u32>) =
        all.iter().partition(|number| places.contains_key(number));
    for number in with {
        match slots.get_mut(places[&number] - 1) {
            Some(slot @ None) => *slot = Some(number),
            _ => late.push(number),
        }
    }
    let mut rest = without.into_iter().chain(late);
    let filled = slots.into_iter().map(|slot| slot.or_else(|| rest.next()));
    filled.flatten().collect()
}

/// As few places as give this order: those that are already sorted by their numbers need none.
fn places(order: &[u32]) -> BTreeMap<u32, usize> {
    // The longest row of growing numbers in it, looked for from the end.
    let mut longest = vec![1; order.len()];
    for at in (0..order.len()).rev() {
        let behind = (at + 1..order.len()).filter(|other| order[*other] > order[at]);
        longest[at] = 1 + behind.map(|other| longest[other]).max().unwrap_or(0);
    }
    let mut wanted = longest.iter().copied().max().unwrap_or(0);
    let mut last = 0;
    let mut places = BTreeMap::new();
    for (at, number) in order.iter().enumerate() {
        if wanted > 0 && longest[at] == wanted && *number > last {
            wanted -= 1;
            last = *number;
        } else {
            places.insert(*number, at + 1);
        }
    }
    places
}

/// The text with these changes and no others. An empty text begins a file, and stays empty if nothing comes.
///
/// **A line that said nothing until now goes if it would say something afterwards.** Nobody has asked for it: whoever chooses Custom in Firefox would
/// get what a program has written there weeks ago.
///
/// **Once somebody has chosen something, it never says nothing again.** If the last choice goes, a table without a line stays. Otherwise the other
/// computers would take that for a [silent](is_silent) file, and bring back what somebody has just taken back.
pub fn write(text: &str, changes: &Changes) -> Result<String, Broken> {
    let mut file = parsed(without_comments(text), limits::SETTINGS_FILE)?;
    let mut later = read(text)?.known.settings;
    apply(&mut later, changes);
    tidy(&mut later);
    put_all(&mut file, changes);
    // Each line that goes can wake up another one, and there are only a few kinds of them.
    for _ in 0..3 {
        let now = read(&file.to_string())?.known;
        let mut woken = crate::changes(&now.settings, &later);
        woken.retain(|key, _| !now.unknown.has(key) && *key != Key::ContainerOrder);
        if woken.is_empty() {
            break;
        }
        put_all(&mut file, &woken);
    }
    if changes.keys().any(|key| key.part() == Part::Containers) {
        let order = containers_in_order(&later);
        let places = match order.is_sorted() {
            true => BTreeMap::new(),
            false => places(&order),
        };
        let written = file.get(CONTAINER).and_then(Item::as_table_like);
        let written = written.into_iter().flat_map(|table| table.iter());
        let written: Vec<u32> = written.filter_map(|(id, _)| id.parse().ok()).collect();
        for number in order.iter().chain(&written).collect::<BTreeSet<_>>() {
            let place = places.get(number).map(|at| Toml::from(*at as i64));
            set_in(&mut file, &[CONTAINER, &number.to_string()], "place", place);
        }
    }
    let new = finished(text, &file)?;
    if is_silent(text) || !is_silent(&new) {
        return Ok(new);
    }
    let table = format!("[{PREFERENCES}]\n");
    Ok(match new.trim_end() {
        "" => begun("", &table, ABOUT),
        above => format!("{above}\n\n{table}"),
    })
}

/// The text with this switch on or off. If nothing is left, it is empty.
pub fn turn(text: &str, which: Switch, is_on: bool) -> Result<String, Broken> {
    let mut file = parsed(without_comments(text), limits::SETTINGS_FILE)?;
    let line = (!is_on).then(|| false.into());
    set_in(&mut file, &[SWITCHES], which.name(), line);
    finished(text, &file)
}

fn finished(text: &str, file: &DocumentMut) -> Result<String, Broken> {
    let mut new = file.to_string();
    if is_blank(text) {
        new = begun(text, &new, ABOUT);
    }
    if is_blank(&new) && new.trim() == ABOUT.trim() {
        return Ok(String::new());
    }
    // Somebody else may have to read it, too.
    parsed(&new, limits::SETTINGS_FILE).map(|_| new)
}

/// A text with nothing but comments in it as an empty one. Otherwise, `toml_edit` puts the first table in front of them.
pub(crate) fn without_comments(text: &str) -> &str {
    if is_blank(text) { "" } else { text }
}

/// The first tables of a file, behind what it is about and behind the comments that were there.
pub(crate) fn begun(comments: &str, tables: &str, about: &str) -> String {
    if is_blank(tables) {
        return comments.into();
    }
    let mut new = String::new();
    if !comments.trim().is_empty() {
        new = format!("{}\n", comments.trim_end());
    }
    if !comments.contains(about.trim()) {
        new.push_str(about);
    }
    format!("{new}\n{}", tables.trim_start())
}

/// The old text with what the new one says about some keys. For committing a part of the changes.
pub fn take(old: &str, new: &str, is_taken: impl Fn(&Key) -> bool) -> Result<String, Broken> {
    let from = read(old)?.known.settings;
    let to = read(new)?.known.settings;
    let mut changes = crate::changes(&from, &to);
    changes.retain(|key, _| is_taken(key));
    write(old, &changes)
}

fn text(text: &str) -> Option<Toml> {
    Some(text.into())
}

fn row(list: &[String]) -> Option<Toml> {
    Some(Toml::Array(list.iter().map(String::as_str).collect()))
}

fn put_all(file: &mut DocumentMut, changes: &Changes) {
    // What goes comes last. Otherwise a table that is empty in between would go, too, and the comment above it.
    let (new, gone): (Vec<_>, Vec<_>) = changes.iter().partition(|(_, value)| value.is_some());
    for (key, value) in new.into_iter().chain(gone) {
        put(file, key, value.as_ref());
    }
}

/// Writes one key, field by field, so that whatever else is there stays.
fn put(file: &mut DocumentMut, key: &Key, value: Option<&Value>) {
    match (key, value) {
        (Key::Preference(preference), value) => {
            let value = value.map(|value| match value {
                Value::Flag(flag) => Toml::from(*flag),
                Value::Number(number) => Toml::from(*number),
                Value::Text(text) => Toml::from(text.as_str()),
                _ => Toml::from(""),
            });
            let label = list::find(preference).map(|one| one.label.as_str());
            let is_new = file
                .get(PREFERENCES)
                .and_then(|table| table.get(preference.as_str()))
                .is_none();
            let value = value.map(|value| match label {
                Some(label) if is_new => value.decorated(" ", format!("  # {label}")),
                _ => value,
            });
            set_in(file, &[PREFERENCES], preference, value);
        }
        (Key::Theme | Key::MenuBar | Key::Zoom, value) => {
            let (field, value) = match (key, value) {
                (Key::Theme, Some(Value::Text(id))) => ("theme", text(id)),
                (Key::Theme, _) => ("theme", None),
                (Key::MenuBar, Some(Value::Flag(flag))) => ("menu-bar", Some((*flag).into())),
                (Key::MenuBar, _) => ("menu-bar", None),
                (_, Some(Value::Number(zoom))) => ("zoom", Some((*zoom).into())),
                (_, _) => ("zoom", None),
            };
            set_in(file, &[WINDOW], field, value);
        }
        (Key::Toolbar(_) | Key::ToolbarVersion | Key::ToolbarKnown, value) => {
            let field = match key {
                Key::Toolbar(row) => row.name(),
                Key::ToolbarVersion => "version",
                _ => "known",
            };
            let value = match value {
                Some(Value::Number(number)) => Some((*number).into()),
                Some(Value::List(buttons)) => row(buttons),
                _ => None,
            };
            set_in(file, &[WINDOW, TOOLBAR], field, value);
        }
        (Key::DefaultEngine, value) => {
            let value = match value {
                Some(Value::Text(id)) => text(id),
                _ => None,
            };
            set_in(file, &[SEARCH], "default", value);
        }
        (Key::EngineOrder, value) => {
            let value = match value {
                Some(Value::List(order)) => row(order),
                _ => None,
            };
            set_in(file, &[SEARCH], "order", value);
        }
        // Below, together with everything else about their order.
        (Key::ContainerOrder, _) => {}
        (Key::Engine(id), Some(Value::Engine(engine))) => {
            let own = engine.own.as_ref();
            let fields = [
                ("name", own.and_then(|own| text(&own.name))),
                ("url", own.and_then(|own| text(&own.url))),
                (
                    "suggestions",
                    own.and_then(|own| text(own.suggestions.as_ref()?)),
                ),
                (
                    "keyword",
                    engine.keyword.as_ref().and_then(|word| text(word)),
                ),
                ("hidden", engine.hidden.then(|| true.into())),
            ];
            set_all(file, &[ENGINE, id], fields);
        }
        (Key::Extension(id), Some(Value::Extension(one))) => {
            let shortcuts = (!one.shortcuts.is_empty()).then(|| {
                let all = one.shortcuts.iter();
                let table: InlineTable = all
                    .map(|(command, keys)| (command, keys.as_str()))
                    .collect();
                Toml::InlineTable(table)
            });
            let kind = match one.kind {
                ExtensionKind::Extension => None,
                ExtensionKind::Theme => text("theme"),
                ExtensionKind::Dictionary => text("dictionary"),
                ExtensionKind::Language => text("language"),
            };
            let fields = [
                ("name", text(&one.name)),
                ("kind", kind),
                ("enabled", (!one.enabled).then(|| false.into())),
                ("private-windows", one.private_windows.then(|| true.into())),
                ("shortcuts", shortcuts),
            ];
            set_all(file, &[EXTENSION, id], fields);
        }
        (Key::Container(number), Some(Value::Container(one))) => {
            let fields = match one {
                Container::Here { name, color, icon } => [
                    ("name", text(name)),
                    ("color", text(color)),
                    ("icon", text(icon)),
                    ("gone", None),
                ],
                Container::Gone => [
                    ("name", None),
                    ("color", None),
                    ("icon", None),
                    ("gone", Some(true.into())),
                ],
            };
            set_all(file, &[CONTAINER, &number.to_string()], fields);
        }
        (Key::Site(site, permission), value) => {
            let value = match value {
                Some(Value::Site(rule)) => text(rule.name()),
                _ => None,
            };
            set_in(file, &[SITE, site], permission.name(), value);
        }
        (Key::File(kind) | Key::Link(kind), Some(Value::Kind(handler))) => {
            let group = match key {
                Key::File(_) => FILE,
                _ => LINK,
            };
            let (does, app, website) = match &handler.does {
                Does::Save => ("save", None, None),
                Does::Ask => ("ask", None, None),
                Does::Firefox => ("firefox", None, None),
                Does::System => ("system", None, None),
                Does::App(app) => ("app", text(app), None),
                Does::Website { name, url } => ("website", None, Some((name, url))),
            };
            let endings = match handler.endings.is_empty() {
                true => None,
                false => row(&handler.endings),
            };
            let fields = [
                ("do", text(does)),
                ("app", app),
                ("name", website.and_then(|(name, _)| text(name))),
                ("url", website.and_then(|(_, url)| text(url))),
                ("endings", endings),
            ];
            set_all(file, &[group, kind], fields);
        }
        (Key::Engine(id), _) => remove(file, &[ENGINE, id]),
        (Key::Extension(id), _) => remove(file, &[EXTENSION, id]),
        (Key::Container(number), _) => remove(file, &[CONTAINER, &number.to_string()]),
        (Key::File(kind), _) => remove(file, &[FILE, kind]),
        (Key::Link(kind), _) => remove(file, &[LINK, kind]),
    }
}

fn set_all<const N: usize>(
    file: &mut DocumentMut,
    path: &[&str],
    fields: [(&str, Option<Toml>); N],
) {
    for (field, value) in fields {
        set_in(file, path, field, value);
    }
}

/// Whether two values say the same, whatever stands around them.
fn is_same(one: &Toml, other: &Toml) -> bool {
    match (one, other) {
        (Toml::Array(one), Toml::Array(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(one, other)| is_same(one, other))
        }
        (Toml::InlineTable(one), Toml::InlineTable(other)) => {
            let has = |(key, value): (&str, &Toml)| {
                other.get(key).is_some_and(|other| is_same(value, other))
            };
            one.len() == other.len() && one.iter().all(has)
        }
        (Toml::String(one), Toml::String(other)) => one.value() == other.value(),
        (Toml::Integer(one), Toml::Integer(other)) => one.value() == other.value(),
        (Toml::Boolean(one), Toml::Boolean(other)) => one.value() == other.value(),
        _ => false,
    }
}

/// Sets one line in the table at `path`, or takes it out. The table comes and goes with its lines.
fn set_in(file: &mut DocumentMut, path: &[&str], field: &str, value: Option<Toml>) {
    let Some(value) = value else {
        let Some(table) = find(file.as_table_mut(), path) else {
            return;
        };
        let above = table.key(field).and_then(|key| key.leaf_decor().prefix());
        let above = above.and_then(|above| above.as_str()).map(String::from);
        if table.remove(field).is_none() {
            return;
        }
        let position = position(file, path);
        keep_above(file, above.as_deref().unwrap_or_default(), position);
        if find(file.as_table_mut(), path).is_some_and(|table| table.is_empty()) {
            remove(file, path);
        }
        return;
    };
    let mut table: &mut dyn TableLike = file.as_table_mut();
    for (at, step) in path.iter().enumerate() {
        let is_there = table.get(step).is_some_and(|item| item.is_table_like());
        if !is_there {
            let mut new = Table::new();
            // `[extension]` alone would be a line that says nothing.
            new.set_implicit(at + 1 < path.len());
            table.insert(step, Item::Table(new));
        }
        let Some(next) = table.get_mut(step).and_then(Item::as_table_like_mut) else {
            return;
        };
        table = next;
    }
    match table.get_mut(field) {
        Some(Item::Value(old)) if is_same(old, &value) => {}
        // What stands behind it stays.
        Some(Item::Value(old)) => {
            let around = old.decor().clone();
            *old = value;
            *old.decor_mut() = around;
        }
        Some(old) => *old = Item::Value(value),
        None => _ = table.insert(field, Item::Value(value)),
    }
}

fn find<'a>(table: &'a mut Table, path: &[&str]) -> Option<&'a mut dyn TableLike> {
    let mut table: &mut dyn TableLike = table;
    for step in path {
        table = table.get_mut(step)?.as_table_like_mut()?;
    }
    Some(table)
}

fn position(file: &DocumentMut, path: &[&str]) -> Option<isize> {
    let mut item = file.as_item();
    for step in path {
        item = item.get(step)?;
    }
    item.as_table()?.position()
}

/// Takes a whole table out, and those around it that are empty then.
fn remove(file: &mut DocumentMut, path: &[&str]) {
    let Some((last, around)) = path.split_last() else {
        return;
    };
    let position = position(file, path);
    let Some(table) = find(file.as_table_mut(), around) else {
        return;
    };
    let removed = table.remove(last);
    let is_empty = table.is_empty();
    let above = match &removed {
        Some(Item::Table(table)) => table.decor().prefix().and_then(|above| above.as_str()),
        _ => None,
    };
    keep_above(file, above.unwrap_or_default(), position);
    if is_empty && !around.is_empty() {
        remove(file, around);
    }
}

/// A comment right above a line belongs to it and goes with it. One with an empty line below it belongs to nobody, such as the first line of
/// the file, so it moves to whatever comes next.
fn keep_above(file: &mut DocumentMut, above: &str, position: Option<isize>) {
    let Some(end) = above.trim_end_matches([' ', '\t']).rfind("\n\n") else {
        return;
    };
    let kept = &above[..end + 2];
    if !kept.contains('#') {
        return;
    }
    fn next(table: &mut Table, after: isize, best: &mut Option<isize>, set: Option<&str>) {
        for (_, item) in table.iter_mut() {
            let Some(table) = item.as_table_mut() else {
                continue;
            };
            if let Some(at) = table.position().filter(|_| !table.is_implicit()) {
                match set {
                    Some(kept) if Some(at) == *best => {
                        let own = table.decor().prefix().and_then(|own| own.as_str());
                        let own = own.unwrap_or_default().trim_start_matches('\n').to_string();
                        table.decor_mut().set_prefix(format!("{kept}{own}"));
                    }
                    None if at > after && best.is_none_or(|best| at < best) => *best = Some(at),
                    _ => {}
                }
            }
            next(table, after, best, set);
        }
    }
    let mut best = None;
    next(file.as_table_mut(), position.unwrap_or(-1), &mut best, None);
    match best {
        Some(_) => next(file.as_table_mut(), 0, &mut best, Some(kept)),
        None => {
            let trailing = file.trailing().as_str().unwrap_or_default().to_string();
            file.set_trailing(format!("{kept}{}", trailing.trim_start_matches('\n')));
        }
    }
}

/// The parts of a key in this file: `extension`, `a@b` and `enabled` for `extension."a@b".enabled`.
pub(crate) fn path_of(line: &str) -> Vec<String> {
    let path = toml_edit::Key::parse(line).unwrap_or_default();
    path.iter().map(|key| key.get().into()).collect()
}

/// What a key in this file is about, such as `extension."a@b".enabled`. For the question about a line that two computers have changed.
pub fn key_of(line: &str) -> Option<Key> {
    let path = path_of(line);
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let row = |name: &str| Row::ALL.into_iter().find(|row| row.name() == name);
    Some(match path[..] {
        [PREFERENCES, preference] => Key::preference(preference),
        [WINDOW, "theme"] => Key::Theme,
        [WINDOW, "menu-bar"] => Key::MenuBar,
        [WINDOW, "zoom"] => Key::Zoom,
        [WINDOW, TOOLBAR, "version"] => Key::ToolbarVersion,
        [WINDOW, TOOLBAR, name] => row(name).map_or(Key::ToolbarKnown, Key::Toolbar),
        [WINDOW, TOOLBAR] => Key::Toolbar(Row::NavBar),
        [SEARCH, "default"] => Key::DefaultEngine,
        [SEARCH, ..] => Key::EngineOrder,
        [ENGINE, id, ..] => Key::Engine(id.into()),
        [EXTENSION, id, ..] => Key::Extension(id.into()),
        [CONTAINER, _, "place"] => Key::ContainerOrder,
        [CONTAINER, number, ..] => Key::Container(number.parse().ok()?),
        [SITE, site, name] => {
            let one = Permission::ALL.into_iter().find(|one| one.name() == name)?;
            Key::Site(site.into(), one)
        }
        [FILE, kind, ..] => Key::File(kind.into()),
        [LINK, kind, ..] => Key::Link(kind.into()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes;

    /// The one of the design.
    const TEXT: &str = r##"# What you have chosen in Firefox. Doma writes it as you click there. Firefox takes a change of this file at its next start.

[firefox-settings]
"browser.startup.page" = 3  # Open previous windows and tabs
"browser.contentblocking.category" = "strict"  # Enhanced Tracking Protection

[firefox-window]
theme = "firefox-compact-dark@mozilla.org"
menu-bar = false
zoom = 125

[firefox-window.toolbar]
version = 28
nav-bar = ["back-button", "forward-button", "urlbar-container", "unified-extensions-button"]
tabs = ["tabbrowser-tabs", "new-tab-button"]
known = ["developer-button"]

[firefox-search]
default = "ddg"
order = ["ddg", "google"]

[search-engine.bing]
hidden = true

[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]
name = "Doma docs"
url = "https://docs.example/find?q={searchTerms}"
suggestions = "https://docs.example/s?q={searchTerms}"
keyword = "dd"

[extension."uBlock0@raymondhill.net"]
name = "uBlock Origin"
enabled = false
private-windows = true
shortcuts = { _execute_browser_action = "Ctrl+Alt+U" }

[container.6]
name = "Work"
color = "purple"
icon = "briefcase"
place = 2

[container.4]
gone = true

[site."https://meet.example"]
camera = "allow"
notifications = "block"

[open-file."application/pdf"]
do = "ask"

[open-link.mailto]
do = "website"
name = "Gmail"
url = "https://mail.google.com/mail/?extsrc=mailto&url=%s"
"##;

    fn settings(text: &str) -> Settings {
        let read = read(text).unwrap();
        assert_eq!(read.notes, [], "{text}");
        read.known.settings
    }

    #[test]
    fn everything_in_it_counts() {
        let settings = settings(TEXT);
        assert_eq!(settings.len(), 21);
        let page = Key::preference("browser.startup.page");
        assert_eq!(settings[&page], Value::Number(3));
        assert_eq!(settings[&Key::MenuBar], Value::Flag(false));
        assert_eq!(
            settings[&Key::Container(4)],
            Value::Container(Container::Gone)
        );
        assert_eq!(
            settings[&Key::ContainerOrder],
            Value::Numbers(vec![1, 6, 2, 3])
        );
        let camera = Key::Site("https://meet.example".into(), Permission::Camera);
        assert_eq!(settings[&camera], Value::Site(Rule::Allow));
    }

    #[test]
    fn a_new_file_says_the_same_again() {
        let settings = settings(TEXT);
        let new = write("", &changes(&Settings::new(), &settings)).unwrap();
        assert_eq!(self::settings(&new), settings);
        assert!(new.starts_with(ABOUT));
        // The order of the keys is the order of the file, but for tables that belong together.
        let tables = |text: &str| -> Vec<String> {
            let lines = text.lines().filter(|line| line.starts_with('['));
            let mut lines: Vec<String> = lines.map(String::from).collect();
            lines.sort();
            lines
        };
        assert_eq!(tables(&new), tables(TEXT));
        // And all gone again.
        let none = write(&new, &changes(&settings, &Settings::new())).unwrap();
        assert_eq!(none, format!("{ABOUT}\n[firefox-settings]\n"));
    }

    #[test]
    fn whatever_isnt_changed_stays_as_it_is() {
        let text = r#"# Mine

# About the page.
[firefox-settings]
"browser.startup.page" = 3  # I like that
# Not this one.
"general.autoScroll" = true
"later.thing" = [1,   2]

[later]
x = 1

# My blocker.
[extension."a@b"]
name = 'Blocker'   # by hand
later = { y = 1 }
# The end.
"#;
        assert_eq!(write(text, &Changes::new()).unwrap(), text);
        let page = Key::preference("browser.startup.page");
        let new = write(text, &Changes::from([(page, Some(Value::Number(1)))])).unwrap();
        assert_eq!(new, text.replace("= 3  # I", "= 1  # I"));
        let mut one = Extension {
            name: "Blocker".into(),
            ..Extension::default()
        };
        one.private_windows = true;
        let key = Key::Extension("a@b".into());
        let new = write(
            text,
            &Changes::from([(key.clone(), Some(Value::Extension(one)))]),
        )
        .unwrap();
        let with = text.replace(
            "later = { y = 1 }\n",
            "later = { y = 1 }\nprivate-windows = true\n",
        );
        assert_eq!(new, with);
        // A comment that belongs to nobody stays, and the one of what goes, goes.
        let new = write(
            text,
            &Changes::from([
                (Key::preference("browser.startup.page"), None),
                (Key::preference("general.autoScroll"), None),
                (key, None),
            ]),
        )
        .unwrap();
        assert_eq!(
            new,
            "# Mine\n\n# About the page.\n[firefox-settings]\n\"later.thing\" = [1,   2]\n\n[later]\nx = 1\n# The end.\n"
        );
    }

    #[test]
    fn the_first_line_stays_when_the_first_table_goes() {
        let page = Key::preference("browser.startup.page");
        let text = format!(
            "{ABOUT}\n[firefox-settings]\n\"browser.startup.page\" = 3\n\n[firefox-window]\nzoom = 125\n"
        );
        let new = write(&text, &Changes::from([(page, None)])).unwrap();
        assert_eq!(new, format!("{ABOUT}\n[firefox-window]\nzoom = 125\n"));
        // The only line goes, and another one comes in the same step.
        let text = "# Mine.\n[firefox-settings]\n\"browser.startup.page\" = 3\n\n[firefox-window]\nzoom = 125\n";
        let other = Key::preference("general.autoScroll");
        let page = Key::preference("browser.startup.page");
        let both = Changes::from([(page, None), (other, Some(Value::Flag(true)))]);
        let line = "\"general.autoScroll\" = true  # Use autoscrolling";
        assert_eq!(
            write(text, &both).unwrap(),
            text.replace("\"browser.startup.page\" = 3", line)
        );
    }

    #[test]
    fn a_file_with_nothing_but_comments_gets_its_first_table_behind_them() {
        let zoom = Changes::from([(Key::Zoom, Some(Value::Number(125)))]);
        let table = "[firefox-window]\nzoom = 125\n";
        for text in ["# Mine\n", "\n\n# Mine", "# Mine\n\n\n"] {
            let new = write(text, &zoom).unwrap();
            let mine = text.trim_end();
            assert_eq!(new, format!("{mine}\n{ABOUT}\n{table}"));
            let nothing = Changes::from([(Key::Zoom, None)]);
            assert_eq!(write(text, &nothing).unwrap(), text);
        }
        assert_eq!(write(ABOUT, &zoom), write("", &zoom));
    }

    #[test]
    fn half_an_entry_is_none_and_a_wrong_one_moves_nothing() {
        let text = r#"
[firefox-settings]
"browser.startup.page" = "3"
"browser.startup.homepage" = "javascript:alert(1)"
"browser.backup.location" = "/x"
"general.autoScroll" = true

[firefox-window]
zoom = 9999
width = 3

[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]
keyword = "dd"

[extension."a@b"]
enabled = false

[extension."keys@doma.os"]
name = "Doma Keys"

[extension."c@d"]
name = "C"
enabled = "no"

[container.6]
place = 1

[container.7]
color = "red"

[site."https://meet.example/room"]
camera = "allow"

[site."https://meet.example"]
camera = "always"
microphone = "ask"

[open-link.mailto]
do = "app"

[open-file."text/csv"]
do = "app"
app = "/bin/sh"
"#;
        let read = read(text).unwrap();
        let kept: Vec<String> = read.known.settings.keys().map(Key::to_string).collect();
        assert_eq!(
            kept,
            [
                "setting general.autoScroll",
                "site microphone https://meet.example"
            ]
        );
        let unknown: Vec<String> = read.known.unknown.keys.iter().map(Key::to_string).collect();
        assert_eq!(
            unknown,
            [
                "setting browser.startup.homepage",
                "setting browser.startup.page",
                "zoom",
                "extension c@d",
                "extension keys@doma.os",
                "site camera https://meet.example",
                "site camera https://meet.example/room",
                "file text/csv",
            ]
        );
        let why = |entry: &str| {
            read.notes
                .iter()
                .find(|note| note.entry == entry)
                .map(|note| note.why)
        };
        assert_eq!(
            why("firefox-settings.\"browser.backup.location\""),
            Some(Why::NotTaken)
        );
        assert_eq!(why("firefox-window.width"), Some(Why::NoSuchLine));
        assert_eq!(why("extension.\"a@b\""), Some(Why::Lacks("name")));
        assert_eq!(why("container.6"), Some(Why::Lacks("name")));
        assert_eq!(why("container.7"), Some(Why::Lacks("name")));
        assert_eq!(why("open-link.mailto"), Some(Why::Lacks("app")));
        assert_eq!(why("open-file.\"text/csv\""), Some(Why::NoApp));
        assert_eq!(why("extension.\"keys@doma.os\""), Some(Why::DomasOwn));
    }

    #[test]
    fn a_broken_file_says_nothing() {
        assert_eq!(read("a = 1\n["), Err(Broken::NotToml { line: Some(2) }));
        assert_eq!(
            read(&"#".repeat(limits::SETTINGS_FILE + 1)),
            Err(Broken::TooLong)
        );
        assert!(write("[", &Changes::new()).is_err());
        assert!(is_blank("\n  # only this\n") && !is_blank("a = 1"));
    }

    #[test]
    fn a_part_with_too_much_in_it_is_unknown() {
        let mut text = String::from("[firefox-window]\nzoom = 125\n");
        for at in 0..=limits::ENTRIES {
            text += &format!("[site.\"https://a{at}.example\"]\ncamera = \"block\"\n");
        }
        let read = read(&text).unwrap();
        assert_eq!(read.known.unknown.parts, BTreeSet::from([Part::Sites]));
        assert_eq!(read.known.settings.len(), 1);
    }

    #[test]
    fn an_order_needs_few_places_and_comes_back() {
        assert_eq!(places(&[6, 1, 2, 3, 4]), BTreeMap::from([(6, 1)]));
        assert_eq!(places(&[1, 6, 2, 3]), BTreeMap::from([(6, 2)]));
        assert_eq!(places(&[2, 3, 4, 1]), BTreeMap::from([(1, 4)]));
        // Every order of five, with one that isn't usual.
        let mut orders = vec![vec![]];
        for number in [1u32, 2, 3, 4, 7] {
            let longer = orders.iter().flat_map(|order: &Vec<u32>| {
                (0..=order.len()).map(move |at| {
                    let mut order = order.clone();
                    order.insert(at, number);
                    order
                })
            });
            orders = longer.collect();
        }
        assert_eq!(orders.len(), 120);
        let seven = Value::Container(Container::Here {
            name: "Seven".into(),
            color: "red".into(),
            icon: "tree".into(),
        });
        for order in orders {
            let mut wanted = Settings::from([(Key::Container(7), seven.clone())]);
            wanted.insert(Key::ContainerOrder, Value::Numbers(order.clone()));
            tidy(&mut wanted);
            let text = write("", &changes(&Settings::new(), &wanted)).unwrap();
            assert_eq!(settings(&text), wanted, "{order:?}\n{text}");
            // Back to the usual one, and no place is left.
            let mut usual = wanted.clone();
            usual.remove(&Key::ContainerOrder);
            let text = write(&text, &changes(&wanted, &usual)).unwrap();
            assert!(!text.contains("place"), "{text}");
        }
    }

    #[test]
    fn a_part_of_the_changes_can_go_alone() {
        let old = "# Mine\n[firefox-settings]\n\"browser.startup.page\" = 3\n";
        let new = "[firefox-settings]\n\"browser.startup.page\" = 1\n\"general.autoScroll\" = true\n[firefox-window]\nzoom = 90\n";
        let taken = take(old, new, |key| *key == Key::Zoom).unwrap();
        assert_eq!(taken, format!("{old}\n[firefox-window]\nzoom = 90\n"));
    }

    #[test]
    fn a_switch_is_a_line_of_its_own_and_only_off_is_written() {
        let off = |text: &str| {
            let is_on = read(text).unwrap().switches;
            Switch::ALL.map(|one| !one.is_on(is_on))
        };
        assert_eq!(off(TEXT), [false; 2]);
        let one = turn("", Switch::Settings, false).unwrap();
        assert_eq!(one, format!("{ABOUT}\n[firefox]\nsettings = false\n"));
        assert_eq!(off(&one), [true, false]);
        let both = turn(&one, Switch::Bookmarks, false).unwrap();
        assert_eq!(both, format!("{one}bookmarks = false\n"));
        let again = turn(&both, Switch::Settings, true).unwrap();
        assert_eq!(off(&again), [false, true]);
        assert_eq!(turn(&one, Switch::Settings, true).unwrap(), "");
        // Whatever else is there stays, and so does a switch when something else changes.
        let with = turn(TEXT, Switch::Bookmarks, false).unwrap();
        assert_eq!(settings(&with), settings(TEXT));
        assert_eq!(turn(&with, Switch::Bookmarks, true).unwrap(), TEXT);
        let zoom = Changes::from([(Key::Zoom, None)]);
        assert_eq!(off(&write(&with, &zoom).unwrap()), [false, true]);
        assert_eq!(turn(TEXT, Switch::Settings, true).unwrap(), TEXT);
        assert!(turn("[", Switch::Settings, false).is_err());
        // A word that is no switch turns nothing on.
        let odd = read("[firefox]\nsettings = \"no\"\nlater = 1\n").unwrap();
        assert!(!odd.switches.settings && odd.switches.bookmarks && !odd.is_whole);
        let odd: Vec<&str> = odd.notes.iter().map(|note| note.entry.as_str()).collect();
        assert_eq!(odd, ["firefox.settings", "firefox.later"]);
    }

    #[test]
    fn a_file_with_only_switches_says_nothing_about_firefox() {
        for silent in [
            "",
            "# Mine\n",
            "[firefox]\nsettings = false\n",
            "[firefox]\n",
        ] {
            assert!(is_silent(silent), "{silent}");
        }
        for says in [TEXT, "[", "[later]\nx = 1\n", "firefox = 1\n"] {
            assert!(!is_silent(says), "{says}");
        }
        assert!(!is_blank("[firefox]\nsettings = false\n"));
    }

    #[test]
    fn a_file_without_its_last_choice_still_takes_it_away() {
        let page = Key::preference("browser.startup.page");
        let comes = Changes::from([(page.clone(), Some(Value::Number(3)))]);
        let goes = Changes::from([(page, None)]);
        let one = write("", &comes).unwrap();
        let none = write(&one, &goes).unwrap();
        assert_eq!(none, format!("{ABOUT}\n[firefox-settings]\n"));
        assert!(!is_silent(&none) && settings(&none) == Settings::new());
        assert_eq!(write(&none, &goes).unwrap(), none);
        assert_eq!(write(&none, &comes).unwrap(), one);
        // Beside a switch and with somebody's own comment, too.
        let zoom = Changes::from([(Key::Zoom, None)]);
        let text = "# Mine\n\n[firefox]\nbookmarks = false\n";
        let with = format!("{text}\n[firefox-window]\nzoom = 90\n");
        let none = write(&with, &zoom).unwrap();
        assert_eq!(none, format!("{text}\n[firefox-settings]\n"));
        // Where nobody has chosen anything, nothing comes.
        assert_eq!(write(text, &zoom).unwrap(), text);
        assert_eq!(write("", &zoom).unwrap(), "");
    }

    /// Somebody else has written it, and the click that wakes it up comes weeks later.
    #[test]
    fn a_line_that_sleeps_is_said_and_never_wakes_up() {
        let cookies = "\"network.cookie.cookieBehavior\" = 0\n";
        let translations = "\"browser.ai.control.translations\" = \"available\"\n";
        let previews = "\"browser.ml.linkPreview.enabled\" = false\n";
        let points = "\"browser.ai.control.linkPreviewKeyPoints\" = \"blocked\"\n";
        let of = |name: &str, word: &str| {
            let value = (!word.is_empty()).then(|| Value::Text(word.into()));
            Changes::from([(Key::preference(name), value)])
        };
        for (lines, line, click, is_said) in [
            (cookies, cookies, of(list::CATEGORY, "custom"), true),
            (
                translations,
                translations,
                of(list::AI_SWITCH, "blocked"),
                true,
            ),
            // Firefox writes this one with the other, so it says nothing of its own.
            (
                &[points, previews].concat(),
                previews,
                of("browser.ai.control.linkPreviewKeyPoints", ""),
                false,
            ),
        ] {
            let text = format!("[firefox-settings]\n{lines}");
            let now = read(&text).unwrap();
            assert_eq!(
                (now.is_whole, now.notes.len()),
                (!is_said, usize::from(is_said))
            );
            let mut wanted = now.known.settings;
            apply(&mut wanted, &click);
            let new = write(&text, &click).unwrap();
            assert!(!new.contains(line), "{new}");
            let new = read(&new).unwrap();
            assert_eq!((new.known.settings, new.is_whole), (wanted, true));
        }
        let why = read(&format!("[firefox-settings]\n{cookies}"))
            .unwrap()
            .notes[0]
            .why;
        assert_eq!(
            why.to_string(),
            "It only counts while Enhanced Tracking Protection is Custom."
        );
        // Beside what it needs, each of them counts.
        let both = format!(
            "[firefox-settings]\n\"browser.contentblocking.category\" = \"custom\"\n{cookies}\"browser.ai.control.default\" = \"blocked\"\n{translations}"
        );
        assert_eq!(settings(&both).len(), 4);
    }

    #[test]
    fn a_line_says_what_it_is_about() {
        let is = |line: &str| key_of(line).map(|key| key.to_string());
        let page = "firefox-settings.\"browser.startup.page\"";
        assert_eq!(is(page).as_deref(), Some("setting browser.startup.page"));
        assert_eq!(
            is("extension.\"a@b\".enabled").as_deref(),
            Some("extension a@b")
        );
        assert_eq!(is("container.6.place").as_deref(), Some("container-order"));
        assert_eq!(
            is("site.\"https://a.example\".camera").as_deref(),
            Some("site camera https://a.example")
        );
        assert_eq!(
            is("firefox-window.toolbar.tabs").as_deref(),
            Some("toolbar tabs")
        );
        assert_eq!(is("later.x"), None);
    }
}
