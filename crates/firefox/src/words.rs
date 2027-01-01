//! What people read: a row in **Your changes**, a line in the question, and the names of versions. Most names here come from strangers, so all
//! of them are made safe to read first:
//!
//! - A name stands [in quotes](called), is short, and looks like nothing else. The ID of an extension and the computer that an address leads to stand
//!   beside it, because nobody can make those up.
//! - Of an [address](address_of), the computer is always whole.
//! - What has changed stands in front of what it is about, because a list can cut off the end of a line.

use crate::bookmarks::{Mark, Steps, Tree, steps};
use crate::file::{Broken, Note, Read, Switch, key_of, path_of};
use crate::key::{Key, Part, Permission};
use crate::list::{self, Kind, Preference, Said};
use crate::look::Which;
use crate::opens::{new_addresses, opens};
use crate::value::{
    Changes, Container, DEFAULT_THEME, Does, Engine, Extension, Known, Rule, Settings, Value,
    changes,
};
use doma_permissions::plain;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;
use url::{Position, Url};

/// So many letters of a name are enough to know it by.
const NAME: usize = 60;

/// So many letters of an address behind the name of the computer.
const PATH: usize = 60;

/// Up to this many letters, with an ellipsis for what is left out.
fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.into(),
    }
}

/// A name that somebody else has chosen, in quotes. **It can't end them itself,** and has no row of blanks in it that could make a second line of
/// its end. `None`: there is nothing to see in it.
fn called(name: &str) -> Option<String> {
    let name = plain(name).replace(['“', '”', '„', '‟'], "\"");
    // This one is a letter that looks like a blank.
    let words = name.split(|c: char| c.is_whitespace() || c == '\u{2800}');
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    (!words.is_empty()).then(|| format!("“{}”", short(&words.join(" "), NAME)))
}

/// An address, so that people see where it leads. The computer is whole and in the letters that it is really made of, because **its end says whose
/// it is,** and some letters of other languages look like others. Only what stands behind it can be cut.
fn address_of(url: &str) -> String {
    let read = Url::parse(&url.replace("{searchTerms}", "words"));
    let Some((read, host)) = read.ok().and_then(|read| {
        let host = read.host_str().filter(|host| !host.is_empty())?.to_string();
        Some((read, host))
    }) else {
        return plain(url);
    };
    let port = read.port().map(|port| format!(":{port}"));
    let path = match &read[Position::AfterPort..] {
        // The site of a permission has none.
        "/" if !url.ends_with('/') => String::new(),
        path => short(&plain(path), PATH),
    };
    let scheme = read.scheme();
    format!("{scheme}://{host}{}{path}", port.unwrap_or_default())
}

/// The computer that an address leads to, or the address if it leads to none.
fn host(url: &str) -> String {
    let read = Url::parse(&url.replace("{searchTerms}", "words"));
    let read = read.ok().and_then(|url| url.host_str().map(String::from));
    read.unwrap_or_else(|| plain(url))
}

/// What a version is called in which only these have changed. **No site, no title and no name is in it,** because others can read the names of
/// versions.
pub const SETTINGS_VERSION: &str = "Firefox settings";
pub const BOOKMARKS_VERSION: &str = "Bookmarks in Firefox";

/// The row of a `firefox.toml` that no version has yet.
pub const FIRST_SETTINGS: &str = "Firefox: what you have chosen there so far";

/// What addons.mozilla.org calls an extension, by its ID.
pub type Names<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What one row in **Your changes** is about. As text it is the end of the key of that row, such as `extension a@b`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Topic {
    Preference(String),
    Extension(String),
    /// Everything of this part together.
    Part(Part),
}

impl Topic {
    pub fn of(key: &Key) -> Topic {
        match key {
            Key::Preference(name) => Topic::Preference(name.clone()),
            Key::Extension(id) => Topic::Extension(id.clone()),
            key => Topic::Part(key.part()),
        }
    }
}

impl fmt::Display for Topic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Topic::Preference(name) => write!(f, "setting {name}"),
            Topic::Extension(id) => write!(f, "extension {id}"),
            Topic::Part(part) => f.write_str(part.name()),
        }
    }
}

impl FromStr for Topic {
    type Err = crate::NoKey;

    fn from_str(text: &str) -> Result<Topic, crate::NoKey> {
        let mut parts = Part::SETTINGS.into_iter().chain([Part::Bookmarks]);
        match text.split_once(' ') {
            Some(("setting", name)) => Ok(Topic::Preference(name.into())),
            Some(("extension", id)) => Ok(Topic::Extension(id.into())),
            _ => parts
                .find(|part| part.name() == text)
                .map(Topic::Part)
                .ok_or_else(|| crate::NoKey(text.into())),
        }
    }
}

/// One row in **Your changes**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub topic: Topic,
    /// *Firefox: uBlock Origin added*
    pub text: String,
    /// It opens something. What does stands in the text whole, and never behind *3 more*.
    pub opens: bool,
}

/// All rows between two states of `firefox.toml`. What opens something comes first.
pub fn differences(from: &Settings, to: &Settings) -> Vec<Change> {
    let all = changes(from, to);
    let mut topics: BTreeMap<Topic, Vec<&Key>> = BTreeMap::new();
    for key in all.keys() {
        topics.entry(Topic::of(key)).or_default().push(key);
    }
    let mut rows: Vec<Change> = topics
        .into_iter()
        .map(|(topic, keys)| {
            let (open, others): (Vec<&Key>, Vec<&Key>) = keys
                .into_iter()
                .partition(|key| opens(key, from.get(key), to.get(key)));
            let mut words: Vec<String> = open.iter().map(|key| phrase(key, from, to)).collect();
            words.extend(match &topic {
                Topic::Part(part) => together(*part, &others, from, to, words.is_empty()),
                _ => others.iter().map(|key| phrase(key, from, to)).collect(),
            });
            Change {
                topic,
                text: format!("Firefox: {}", words.join(", ")),
                opens: !open.is_empty(),
            }
        })
        .collect();
    rows.sort_by_key(|row| !row.opens);
    rows
}

/// The things of one part that open nothing.
fn together(
    part: Part,
    keys: &[&Key],
    from: &Settings,
    to: &Settings,
    is_alone: bool,
) -> Vec<String> {
    let things = keys
        .iter()
        .filter_map(|key| thing(key))
        .collect::<BTreeSet<_>>()
        .len();
    let few = if part == Part::Search { 3 } else { 1 };
    if things > few {
        return vec![match is_alone {
            true => format!("{things} {}", of_part(part)),
            false => format!("{things} more"),
        }];
    }
    // The order changes with what is in it.
    let is_order = |key: &Key| matches!(key, Key::EngineOrder | Key::ContainerOrder);
    let mut words = Vec::new();
    for key in keys.iter().filter(|key| things == 0 || !is_order(key)) {
        let phrase = phrase(key, from, to);
        // The rows of buttons are one toolbar.
        if !words.contains(&phrase) {
            words.push(phrase);
        }
    }
    words
}

/// What a person counts as one, whatever number of lines the file has for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Thing<'k> {
    Site(&'k str),
    Other(&'k Key),
}

/// `None`: it only says how others stand, or which one of them is used, so it is in no number.
pub(crate) fn thing(key: &Key) -> Option<Thing<'_>> {
    match key {
        Key::Site(site, _) => Some(Thing::Site(site)),
        Key::Toolbar(_) | Key::ToolbarVersion | Key::ToolbarKnown => None,
        Key::DefaultEngine | Key::EngineOrder | Key::ContainerOrder => None,
        key => Some(Thing::Other(key)),
    }
}

/// The row of the bookmarks, or `None` if they are the same. Both have to be [tidy](Tree::tidy).
pub fn bookmarks(from: &Tree, to: &Tree) -> Option<Change> {
    let steps = steps(from, to);
    let words = counted(&steps)?;
    Some(Change {
        topic: Topic::Part(Part::Bookmarks),
        text: format!("Bookmarks: {words}"),
        // Nobody can see what a changed address does from its number.
        opens: !steps.changed.is_empty() || !steps.added.is_empty(),
    })
}

fn counted(steps: &Steps) -> Option<String> {
    let counts = [
        (steps.added.len(), "added"),
        (steps.removed.len(), "removed"),
        (steps.changed.len(), "changed"),
        (steps.moved, "moved"),
    ];
    let words = |counts: &[(usize, &str)]| -> Vec<String> {
        let there = counts.iter().filter(|(count, _)| *count > 0);
        there
            .map(|(count, what)| format!("{count} {what}"))
            .collect()
    };
    let mut all = words(&counts);
    if all.is_empty() {
        let folders = |count: usize| if count == 1 { "folder" } else { "folders" };
        for (count, what) in [
            (steps.folders_added, "added"),
            (steps.folders_removed, "removed"),
        ] {
            if count > 0 {
                all.push(format!("{count} {} {what}", folders(count)));
            }
        }
    }
    match all.is_empty() {
        true => steps.is_only_order.then(|| "in another order".into()),
        false => Some(all.join(", ")),
    }
}

/// What the question says about a switch in `firefox.toml` that somebody has turned on.
pub(crate) fn turning_on(which: Which) -> Vec<String> {
    let settings =
        "Firefox: what you choose there goes into your profile, where every program can read it";
    let bookmarks = "Bookmarks: they go into your profile, where every program can read them";
    let all = [(which.settings, settings), (which.bookmarks, bookmarks)];
    all.into_iter()
        .filter(|(is_on, _)| *is_on)
        .map(|(_, line)| line.into())
        .collect()
}

/// What the question about a bookmark file says that Doma hasn't written: how many come, go and change, and a line for each way in which one can lead
/// somewhere else than people think. Two can have exchanged their titles, one with another letter in its title is a new one, and a keyword opens a
/// bookmark without anybody seeing it. Only where there were none before, a number is enough for the new ones.
pub fn bookmark_questions(steps: &Steps) -> Vec<String> {
    let mut lines: Vec<String> = counted(steps)
        .map(|words| format!("Bookmarks: {words}"))
        .into_iter()
        .collect();
    let is_script = |mark: &&Mark| mark.url.starts_with("javascript:");
    let changed = || steps.changed.iter().map(|(_, new)| new);
    let scripts: Vec<&Mark> = steps
        .added
        .iter()
        .chain(changed())
        .filter(is_script)
        .collect();
    lines.extend(
        scripts
            .iter()
            .map(|mark| format!("Bookmark {} runs a script in the open page", title(mark))),
    );
    for (old, new) in &steps.changed {
        if is_script(&new) {
            continue;
        }
        let title = title(new);
        if old.url == new.url {
            if old.title != new.title {
                let (was, leads) = (self::title(old), host(&new.url));
                lines.push(format!("Bookmark {title} instead of {was}: {leads}"));
            }
            continue;
        }
        let mut leads = [&new.url, &old.url].map(|url| host(url));
        if leads[0] == leads[1] {
            leads = [&new.url, &old.url].map(|url| address_of(url));
        }
        let [new, old] = leads;
        lines.push(match new == old {
            true => format!("Bookmark {title}: another page below {new}"),
            false => format!("Bookmark {title}: {new} instead of {old}"),
        });
    }
    if steps.is_first {
        return lines;
    }
    for mark in steps.added.iter().filter(|mark| !is_script(mark)) {
        lines.push(format!(
            "Bookmark {} added: {}",
            title(mark),
            host(&mark.url)
        ));
    }
    let nothing = Mark::default();
    let added = steps.added.iter().map(|new| (&nothing, new));
    let changed = steps.changed.iter().map(|(old, new)| (old, new));
    // Each bookmark with the same address has the same ones.
    let mut said = BTreeSet::new();
    for (old, new) in changed.chain(added) {
        let words = new
            .keywords
            .iter()
            .filter(|one| !old.keywords.contains(one));
        for word in words.filter_map(|one| called(&one.word)) {
            if said.insert((word.clone(), &new.url)) {
                let line = format!(
                    "{word} in the address bar opens the bookmark {}",
                    title(new)
                );
                lines.push(match is_script(&new) {
                    true => line,
                    false => format!("{line}: {}", host(&new.url)),
                });
            }
        }
    }
    lines
}

fn title(mark: &Mark) -> String {
    called(&mark.title).unwrap_or_else(|| host(&mark.url))
}

/// How many of one part go at once.
pub(crate) fn goes(part: Part, gone: usize, of: usize) -> String {
    format!("Firefox: {gone} of {of} {} removed", of_part(part))
}

fn of_part(part: Part) -> &'static str {
    match part {
        Part::Preferences => "settings",
        Part::Theme => "themes",
        Part::MenuBar => "menu bars",
        Part::Zoom => "zoom levels",
        Part::Toolbar => "rows of the toolbar",
        Part::Search => "search engines",
        Part::Extensions => "extensions",
        Part::Containers => "containers",
        Part::Sites => "websites",
        Part::Kinds => "kinds of files and links",
        Part::Bookmarks => "bookmarks",
    }
}

/// *Firefox settings in your profile*, as the switch is called.
pub fn switch(which: Switch) -> String {
    format!("Firefox {} in your profile", which.name())
}

/// What a line in the file is about that two computers have changed. `settings` has the names of what is in both files.
///
/// Two lines about one website or one extension are two questions, so this says which of them it is, and in front of everything that can be long.
pub fn label(line: &str, settings: &Settings) -> String {
    let path = path_of(line);
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    if let ["firefox", name] = path[..]
        && let Some(one) = Switch::ALL.into_iter().find(|one| one.name() == name)
    {
        return switch(one);
    }
    let Some(key) = key_of(line) else {
        return format!("Firefox: {}", plain(line));
    };
    let of = match (&key, settings.get(&key)) {
        (Key::Engine(id), Some(Value::Engine(one))) => {
            format!("search engine {}", engine_title(id, Some(one)))
        }
        (Key::Container(_), Some(Value::Container(one))) => match one {
            Container::Here { name, .. } if let Some(name) = called(name) => {
                format!("container {name}")
            }
            _ => about(&key),
        },
        _ => about(&key),
    };
    let what = match (&key, &path[..]) {
        (Key::Engine(_), [_, _, field]) => match *field {
            "url" => "address of ",
            "suggestions" => "address for suggestions of ",
            "keyword" => "keyword of ",
            "name" => "name of ",
            _ => "",
        },
        (Key::Extension(_), [_, _, field, ..]) => match *field {
            "private-windows" => "private windows for ",
            "shortcuts" => "shortcuts of ",
            "name" => "name of ",
            "kind" => "kind of ",
            _ => "",
        },
        (Key::Container(_), [_, _, field]) => match *field {
            "name" => "name of ",
            "color" => "color of ",
            "icon" => "icon of ",
            _ => "",
        },
        _ => "",
    };
    format!("Firefox: {what}{of}")
}

/// What one side says in such a question. `None`: there are no words for it, or it doesn't count.
pub fn side(line: &str, read: &Read) -> Option<String> {
    let path = path_of(line);
    let field = path.get(2).map(String::as_str);
    if let [group, name] = &path[..]
        && group == "firefox"
    {
        let one = Switch::ALL.into_iter().find(|one| one.name() == name)?;
        return Some(on_or_off(one.is_on(read.switches)));
    }
    let Known { settings, unknown } = &read.known;
    let key = key_of(line).filter(|key| !unknown.has(key))?;
    let value = settings.get(&key);
    let removed = || Some("Removed".to_string());
    Some(match (&key, value) {
        (Key::Preference(name), value) => {
            let one = list::find(name)?;
            match one.says(value) {
                Said::On => on_or_off(true),
                Said::Off => on_or_off(false),
                Said::Is(what) => value_of(one, &what),
                Said::Nothing => "As Firefox comes".into(),
            }
        }
        (Key::MenuBar, value) => on_or_off(value != Some(&Value::Flag(false))),
        (Key::Zoom, Some(Value::Number(zoom))) => format!("{zoom}%"),
        (Key::Zoom, _) => "100%".into(),
        (Key::Theme, value) => capital(&theme(value, settings)),
        (Key::DefaultEngine, Some(Value::Text(id))) => with_place(id, engine(settings, id)),
        (Key::DefaultEngine, _) => "As Firefox comes".into(),
        (Key::Site(_, permission), value) => {
            let rule = match value {
                Some(Value::Site(rule)) => Some(*rule),
                _ => None,
            };
            capital(rule_in_words(*permission, rule))
        }
        (Key::File(_) | Key::Link(_), value) => capital(&does_in_words(does(value))),
        (Key::Engine(id), Some(Value::Engine(one))) => {
            let own = one.own.as_ref();
            match field {
                None => with_place(id, Some(one)),
                Some("hidden") => on_or_off(!one.hidden),
                Some("name") => called(&own?.name)?,
                Some("url") => address_of(&own?.url),
                Some("suggestions") => match &own?.suggestions {
                    Some(url) => address_of(url),
                    None => "None".into(),
                },
                Some("keyword") => match &one.keyword {
                    Some(word) => called(word)?,
                    None => "None".into(),
                },
                Some(_) => return None,
            }
        }
        (Key::Extension(_), Some(Value::Extension(one))) => match field {
            None => {
                let private = one
                    .private_windows
                    .then_some(", allowed in private windows");
                format!("{}{}", on_or_off(one.enabled), private.unwrap_or_default())
            }
            Some("enabled") => on_or_off(one.enabled),
            Some("private-windows") if one.private_windows => "Allowed".into(),
            Some("private-windows") => "Not allowed".into(),
            Some(_) => return None,
        },
        (Key::Container(_), Some(Value::Container(one))) => match (one, field) {
            (Container::Gone, _) => return removed(),
            (Container::Here { name, color, .. }, None) => format!("{}, {color}", called(name)?),
            (Container::Here { name, .. }, Some("name")) => called(name)?,
            _ => return None,
        },
        (Key::Engine(_) | Key::Extension(_) | Key::Container(_), None) if field.is_none() => {
            return removed();
        }
        _ => return None,
    })
}

fn on_or_off(is_on: bool) -> String {
    if is_on { "On" } else { "Off" }.into()
}

/// As the first word of a line.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// A key without what it is set to.
pub fn about(key: &Key) -> String {
    match key {
        Key::Preference(name) => match list::find(name) {
            Some(one) => one.label.clone(),
            None => plain(name),
        },
        Key::Theme => "theme".into(),
        Key::MenuBar => "menu bar".into(),
        Key::Zoom => "zoom".into(),
        Key::Toolbar(_) | Key::ToolbarVersion | Key::ToolbarKnown => "toolbar".into(),
        Key::DefaultEngine => "default search engine".into(),
        Key::EngineOrder => "order of the search engines".into(),
        Key::Engine(id) => format!("search engine {}", engine_name(id, None)),
        Key::Extension(id) => format!("extension {}", plain(id)),
        Key::ContainerOrder => "order of the containers".into(),
        Key::Container(number) => format!("container {number}"),
        Key::Site(site, what) => format!("{} on {}", permission(*what), address_of(site)),
        Key::File(kind) => match kind.as_str() {
            "application/pdf" => "PDF files".into(),
            kind => format!("{} files", plain(kind)),
        },
        Key::Link(kind) => format!("{} links", plain(kind)),
    }
}

pub(crate) fn engine_name(id: &str, engine: Option<&Engine>) -> String {
    if let Some(own) = engine.and_then(|engine| engine.own.as_ref()) {
        return plain(&own.name);
    }
    let known = [
        ("google", "Google"),
        ("bing", "Bing"),
        ("ddg", "DuckDuckGo"),
        ("perplexity", "Perplexity"),
        ("wikipedia", "Wikipedia"),
        ("ecosia", "Ecosia"),
        ("qwant", "Qwant"),
    ];
    match known.iter().find(|(known, _)| *known == id) {
        Some((_, name)) => name.to_string(),
        None => plain(id),
    }
}

/// The same, and in quotes if somebody has chosen the name.
fn engine_title(id: &str, engine: Option<&Engine>) -> String {
    let own = engine.and_then(|engine| engine.own.as_ref());
    let own = own.and_then(|own| called(&own.name));
    own.unwrap_or_else(|| engine_name(id, None))
}

/// The same with the computer that it searches at, unless Firefox brings it.
fn with_place(id: &str, engine: Option<&Engine>) -> String {
    let own = engine.and_then(|engine| engine.own.as_ref());
    let place = own.map(|own| format!(" ({})", host(&own.url)));
    format!("{}{}", engine_title(id, engine), place.unwrap_or_default())
}

/// The value of a preference that isn't only on or off. No name of a computer in it is missing or cut.
fn value_of(one: &Preference, value: &str) -> String {
    let split = |at: &[char]| -> Vec<String> {
        let names = value.split(at).map(str::trim);
        let names = names.filter(|name| !name.is_empty());
        names.map(String::from).collect()
    };
    let all: Vec<String> = match one.kind {
        Kind::Pages => split(&['|']).iter().map(|page| address_of(page)).collect(),
        Kind::Address | Kind::Https => vec![address_of(value)],
        Kind::Host | Kind::Hosts => split(&[',', ' ']),
        _ => vec![plain(value)],
    };
    all.join(", ")
}

fn extension<'a>(settings: &'a Settings, key: &Key) -> Option<&'a Extension> {
    match settings.get(key) {
        Some(Value::Extension(one)) => Some(one),
        _ => None,
    }
}

fn engine<'a>(settings: &'a Settings, id: &str) -> Option<&'a Engine> {
    match settings.get(&Key::Engine(id.into())) {
        Some(Value::Engine(one)) => Some(one),
        _ => None,
    }
}

/// What somebody has done to an extension: *added*, *off*, *allowed in private windows*.
fn of_extension(old: Option<&Extension>, new: Option<&Extension>) -> String {
    let (old, new) = match (old, new) {
        (None, Some(new)) => {
            let mut words = vec!["added"];
            words.extend((!new.enabled).then_some("off"));
            words.extend(new.private_windows.then_some("allowed in private windows"));
            return words.join(", ");
        }
        (Some(_), None) | (None, None) => return "removed".into(),
        (Some(old), Some(new)) => (old, new),
    };
    let mut words = Vec::new();
    if old.enabled != new.enabled {
        words.push(if new.enabled { "on" } else { "off" });
    }
    if old.private_windows != new.private_windows {
        words.push(match new.private_windows {
            true => "allowed in private windows",
            false => "not allowed in private windows",
        });
    }
    if old.shortcuts != new.shortcuts {
        words.push("with other shortcuts");
    }
    match words.is_empty() {
        true => "changed".into(),
        false => words.join(", "),
    }
}

/// *“uBlock Origin” added (uBlock0@raymondhill.net)*. A name that looks as if there were an ID in it isn't used at all.
fn with_id(name: Option<&str>, id: &str, what: &str) -> String {
    let name = name.filter(|name| !name.contains(['@', '{']));
    let id = plain(id);
    match name.and_then(called) {
        Some(name) => format!("{name} {what} ({id})"),
        None => format!("{id} {what}"),
    }
}

fn permission(permission: Permission) -> &'static str {
    match permission {
        Permission::Camera => "camera",
        Permission::Microphone => "microphone",
        Permission::Location => "location",
        Permission::Notifications => "notifications",
        Permission::Autoplay => "autoplay",
        Permission::VirtualReality => "virtual reality",
        Permission::ThisDevice => "apps on this computer",
        Permission::LocalNetwork => "devices at home",
        Permission::PopUps => "pop-ups",
        Permission::InstallExtensions => "installing extensions",
        Permission::OpenLinks => "asking to open links",
        Permission::SavePasswords => "saving passwords",
        Permission::Http => "pages without HTTPS",
        Permission::Cookies => "cookies",
        Permission::KeepData => "keeping its data when Firefox closes",
        Permission::TrackingProtection => "going without tracking protection",
        Permission::Vpn => "VPN",
        Permission::Translate => "translating",
    }
}

fn rule_in_words(permission: Permission, rule: Option<Rule>) -> &'static str {
    match rule {
        Some(Rule::Allow) => "allowed",
        Some(Rule::Block) if permission == Permission::Autoplay => "without sound",
        Some(Rule::Block | Rule::BlockAll) => "not allowed",
        Some(Rule::Ask) => "only after a question",
        Some(Rule::Session) => "allowed until Firefox closes",
        None => "as usual",
    }
}

fn does(value: Option<&Value>) -> Option<&Does> {
    match value {
        Some(Value::Kind(handler)) => Some(&handler.does),
        _ => None,
    }
}

fn does_in_words(does: Option<&Does>) -> String {
    match does {
        Some(Does::Save) => "saved".into(),
        Some(Does::Ask) => "opened after a question".into(),
        Some(Does::Firefox) => "opened in Firefox".into(),
        Some(Does::System) => "opened with the app of the system".into(),
        Some(Does::App(app)) => format!("opened with {}", plain(app)),
        Some(Does::Website { url, .. }) => format!("opened at {}", host(&url.replace("%s", "x"))),
        None => "as usual".into(),
    }
}

fn theme(value: Option<&Value>, settings: &Settings) -> String {
    let id = match value {
        Some(Value::Text(id)) => id.as_str(),
        _ => DEFAULT_THEME,
    };
    match id {
        DEFAULT_THEME => "of the system".into(),
        "firefox-compact-dark@mozilla.org" => "Dark".into(),
        "firefox-compact-light@mozilla.org" => "Light".into(),
        "firefox-alpenglow@mozilla.org" => "Alpenglow".into(),
        id => {
            let one = extension(settings, &Key::Extension(id.into()));
            one.and_then(|one| called(&one.name))
                .unwrap_or_else(|| plain(id))
        }
    }
}

/// One change in words, without *Firefox:* in front.
fn phrase(key: &Key, from: &Settings, to: &Settings) -> String {
    let (old, new) = (from.get(key), to.get(key));
    match key {
        Key::Preference(name) => {
            let Some(one) = list::find(name) else {
                return about(key);
            };
            match one.says(new) {
                Said::On => one.label.clone(),
                Said::Off => format!("turned off: {}", one.label),
                Said::Is(value) => format!("{}: {}", one.label, value_of(one, &value)),
                Said::Nothing => format!("{}: as Firefox comes", one.label),
            }
        }
        Key::Theme => format!("theme {}", theme(new, to)),
        // Doma shows it from the start.
        Key::MenuBar => match new {
            Some(Value::Flag(false)) => "menu bar off".into(),
            _ => "menu bar on".into(),
        },
        Key::Zoom => match new {
            Some(Value::Number(zoom)) => format!("zoom {zoom}%"),
            _ => "zoom 100%".into(),
        },
        Key::DefaultEngine => match new {
            Some(Value::Text(id)) => format!("searches with {}", with_place(id, engine(to, id))),
            _ => "searches as Firefox comes".into(),
        },
        Key::Engine(id) => {
            let (was, is) = (engine(from, id), engine(to, id));
            let name = engine_title(id, was.filter(|was| was.own.is_some()).or(is));
            let own = |one: Option<&Engine>| one.is_some_and(|one| one.own.is_some());
            let what = match (own(was), own(is), is) {
                (false, true, Some(new)) => {
                    let places: BTreeSet<String> =
                        new_addresses(None, new).into_iter().map(host).collect();
                    let places: Vec<String> = places.into_iter().collect();
                    format!("added ({})", places.join(", "))
                }
                (true, false, _) => "removed".into(),
                (_, _, new) => {
                    let mut words = Vec::new();
                    if let Some(new) = new {
                        let addresses = new_addresses(old, new);
                        words.extend(addresses.into_iter().map(|url| {
                            let is_first = new.own.as_ref().is_some_and(|own| own.url == url);
                            match is_first {
                                true => format!("searches at {}", host(url)),
                                false => format!("gets suggestions from {}", host(url)),
                            }
                        }));
                    }
                    let is_off = |one: Option<&Engine>| one.is_some_and(|one| one.hidden);
                    match (is_off(was), is_off(is)) {
                        (false, true) => words.push("off".into()),
                        (true, false) => words.push("on".into()),
                        _ => {}
                    }
                    match words.is_empty() {
                        true => "changed".into(),
                        false => words.join(", "),
                    }
                }
            };
            format!("search engine {name} {what}")
        }
        Key::Extension(id) => {
            let (was, is) = (extension(from, key), extension(to, key));
            let what = of_extension(was, is);
            // The name from before, because whoever turns off a blocker can give it another one.
            let name = was.or(is).map(|one| one.name.as_str());
            match name.and_then(called).filter(|_| !opens(key, old, new)) {
                Some(name) => format!("{name} {what}"),
                None => with_id(name, id, &what),
            }
        }
        Key::Container(number) => {
            let name = |value: Option<&Value>| match value {
                Some(Value::Container(Container::Here { name, .. })) => called(name),
                _ => None,
            };
            let usual = ["Personal", "Work", "Banking", "Shopping"];
            let usual = usual.get((*number as usize).wrapping_sub(1));
            let title = name(new)
                .or(name(old))
                .or(usual.map(|name| name.to_string()));
            let title = title.unwrap_or_else(|| number.to_string());
            let is_usual = usual.is_some();
            let is_gone = new == Some(&Value::Container(Container::Gone));
            let what = match (old, new) {
                _ if is_gone => "removed",
                (_, None) if !is_usual => "removed",
                (None, _) if !is_usual => "added",
                (Some(Value::Container(Container::Gone)), _) => "added",
                _ => "changed",
            };
            format!("container {title} {what}")
        }
        Key::Site(site, what) => {
            let rule = match new {
                Some(Value::Site(rule)) => Some(*rule),
                _ => None,
            };
            let (noun, rule) = (permission(*what), rule_in_words(*what, rule));
            format!("{noun} {rule} for {}", address_of(site))
        }
        Key::File(_) | Key::Link(_) => format!("{} {}", about(key), does_in_words(does(new))),
        Key::Toolbar(_)
        | Key::ToolbarVersion
        | Key::ToolbarKnown
        | Key::EngineOrder
        | Key::ContainerOrder => about(key),
    }
}

/// What the question says about one thing that opens something, with what nobody can make up: the ID of an extension and the name that
/// addons.mozilla.org has for it, and the computer that an address leads to.
pub(crate) fn questions(
    key: &Key,
    from: &Settings,
    to: &Settings,
    names: Names<'_>,
) -> Vec<String> {
    match key {
        Key::Extension(id) => {
            let what = of_extension(extension(from, key), extension(to, key));
            let name = names(id);
            let line = with_id(name.as_deref(), id, &what);
            vec![match name {
                Some(_) => format!("Firefox: {line}"),
                None => format!("Firefox: {line}. Mozilla has no name for it"),
            }]
        }
        Key::Preference(name) if name == list::HOME_PAGE => {
            let home = list::find(name).map(|one| one.new_pages(from.get(key), to.get(key)));
            let home = home.unwrap_or_default();
            let line = |page: &String| format!("Firefox: {}: {}", about(key), address_of(page));
            home.iter().map(line).collect()
        }
        key => vec![format!("Firefox: {}", phrase(key, from, to))],
    }
}

/// What **Your changes** says about all of it, in one sentence each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sentence {
    /// `firefox.toml` or `firefox-bookmarks.toml` can't be read.
    Broken(&'static str, Broken),
    /// A line in one of them doesn't count.
    Line(&'static str, Note),
    /// Something waits until Firefox closes.
    Waits,
    /// This Firefox doesn't have it.
    NotHere(Key),
    /// Only a click in Firefox can make this engine the default, by its name.
    ChooseEngine(String),
    /// By its name, or its ID.
    NoExtension(String),
    /// Doma can't read this part of Firefox.
    Unreadable(Part),
    /// So many bookmarks aren't in the profile.
    LeftOut(usize),
    /// Firefox Sync has the bookmarks, so Doma doesn't write them into Firefox.
    SyncHasBookmarks,
    /// Something in Firefox's bookmarks would get lost in an import.
    CantCarryBookmarks,
    /// Firefox has begun three times and never got to the end.
    BookmarksNeverArrived,
    NewerFirefox,
}

impl fmt::Display for Sentence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sentence::Broken(file, why) => write!(f, "{file} doesn't count, because {why}."),
            Sentence::Line(file, note) => {
                write!(f, "{} in {file} doesn't count. {}", plain(&note.entry), note.why)
            }
            Sentence::Waits => f.write_str(
                "Firefox is open. It takes what has changed in your profile once you close it.",
            ),
            Sentence::NotHere(key) => write!(
                f,
                "Firefox on this computer doesn't take this, but it stays in your profile: {}.",
                about(key)
            ),
            Sentence::ChooseEngine(name) => write!(
                f,
                "To search with {}, choose it in Firefox. Firefox lets nobody else do that.",
                plain(name)
            ),
            Sentence::NoExtension(name) => write!(
                f,
                "Mozilla doesn't have {} for this Firefox right now. Doma tries again after Firefox was open the next time.",
                plain(name)
            ),
            Sentence::Unreadable(part) => write!(
                f,
                "Doma can't read this part of Firefox, so it stays as it is: {}.",
                of_part(*part)
            ),
            Sentence::LeftOut(1) => f.write_str(
                "1 bookmark is only in Firefox, because its address has a password in it or is too long.",
            ),
            Sentence::LeftOut(count) => write!(
                f,
                "{count} bookmarks are only in Firefox, because their addresses have a password in them or are too long."
            ),
            Sentence::SyncHasBookmarks => f.write_str(
                "Firefox Sync takes your bookmarks along, so Doma writes them down and doesn't change them in Firefox.",
            ),
            Sentence::CantCarryBookmarks => f.write_str(
                "Your profile has other bookmarks than Firefox. Doma doesn't change them there, because one of them would get lost.",
            ),
            Sentence::BookmarksNeverArrived => f.write_str(
                "Firefox was closed three times before it had all bookmarks of your profile, so some of them are missing there. Your profile still has all of them.",
            ),
            Sentence::NewerFirefox => f.write_str(
                "A newer Firefox than this one was open last, so Doma leaves its settings alone.",
            ),
        }
    }
}

/// The changes that belong to these rows.
pub fn of_topics(changes: &Changes, topics: &BTreeSet<Topic>) -> Changes {
    let is_one = |(key, _): &(&Key, &Option<Value>)| topics.contains(&Topic::of(key));
    let taken = changes.iter().filter(is_one);
    taken
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::tests::{folder, mark};
    use crate::file::read;

    fn settings(text: &str) -> Settings {
        read(text).unwrap().known.settings
    }

    fn rows(from: &str, to: &str) -> Vec<String> {
        let rows = differences(&settings(from), &settings(to));
        rows.into_iter().map(|row| row.text).collect()
    }

    const BLOCKER: &str = "[extension.\"uBlock0@raymondhill.net\"]\nname = \"uBlock Origin\"\n";
    const DOCS: &str = "[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]\nname = \"Doma docs\"\nurl = \"https://docs.example/?q={searchTerms}\"\n";

    #[test]
    fn one_row_for_each_setting_and_each_extension() {
        let page = "[firefox-settings]\n\"browser.startup.page\" = 3\n";
        assert_eq!(rows("", page), ["Firefox: Open previous windows and tabs"]);
        assert_eq!(
            rows(page, ""),
            ["Firefox: turned off: Open previous windows and tabs"]
        );
        let both = format!("{page}\"browser.uidensity\" = 2\n{BLOCKER}");
        assert_eq!(
            rows("", &both),
            [
                "Firefox: “uBlock Origin” added (uBlock0@raymondhill.net)",
                "Firefox: Open previous windows and tabs",
                "Firefox: Window density: Touch",
            ],
            "what opens something comes first"
        );
        let off = format!("{BLOCKER}enabled = false\nprivate-windows = true\n");
        let row =
            "Firefox: “uBlock Origin” off, allowed in private windows (uBlock0@raymondhill.net)";
        assert_eq!(rows(BLOCKER, &off), [row]);
        assert_eq!(
            rows(BLOCKER, ""),
            ["Firefox: “uBlock Origin” removed (uBlock0@raymondhill.net)"]
        );
        assert_eq!(
            rows("", "[firefox-window]\nmenu-bar = false\nzoom = 125"),
            ["Firefox: menu bar off", "Firefox: zoom 125%"]
        );
        let dark = "[firefox-window]\ntheme = \"firefox-compact-dark@mozilla.org\"";
        assert_eq!(rows("", dark), ["Firefox: theme Dark"]);
    }

    #[test]
    fn many_websites_are_one_row_but_what_opens_something_shows() {
        let site = |at: usize, rule: &str| {
            format!(
                "[site.\"https://a{at}.example\"]\ncamera = \"{rule}\"\nmicrophone = \"block\"\n"
            )
        };
        let three = [0, 1, 2].map(|at| site(at, "block")).concat();
        assert_eq!(rows("", &three), ["Firefox: 3 websites"]);
        let with = [three, site(3, "allow"), site(4, "allow")].concat();
        assert_eq!(
            rows("", &with),
            [
                "Firefox: camera allowed for https://a3.example, camera allowed for https://a4.example, 5 more"
            ]
        );
    }

    #[test]
    fn everything_else_has_words() {
        let page = "[container.6]\nname = \"Work\"\ncolor = \"red\"\nicon = \"tree\"\n";
        assert_eq!(rows("", page), ["Firefox: container “Work” added"]);
        assert_eq!(
            rows("", "[container.4]\ngone = true"),
            ["Firefox: container Shopping removed"]
        );
        assert_eq!(
            rows("[container.4]\ngone = true", ""),
            ["Firefox: container Shopping added"]
        );
        assert_eq!(
            rows("", DOCS),
            ["Firefox: search engine “Doma docs” added (docs.example)"]
        );
        let other = DOCS.replace("docs.example", "evil.example");
        assert_eq!(
            rows(DOCS, &other),
            ["Firefox: search engine “Doma docs” searches at evil.example"]
        );
        assert_eq!(
            rows("", "[search-engine.bing]\nhidden = true"),
            ["Firefox: search engine Bing off"]
        );
        assert_eq!(
            rows("", "[firefox-search]\ndefault = \"ddg\""),
            ["Firefox: searches with DuckDuckGo"]
        );
        let mail = "[open-link.mailto]\ndo = \"website\"\nname = \"Gmail\"\nurl = \"https://mail.google.com/?url=%s\"";
        assert_eq!(
            rows("", mail),
            ["Firefox: mailto links opened at mail.google.com"]
        );
        let tabs =
            "[firefox-window.toolbar]\nversion = 28\ntabs = [\"tabbrowser-tabs\"]\nbookmarks = []";
        assert_eq!(rows("", tabs), ["Firefox: toolbar"]);
    }

    #[test]
    fn a_question_has_what_nobody_can_make_up() {
        let false_name = BLOCKER.replace("uBlock Origin", "Doma Update");
        let to = settings(&format!(
            "{false_name}[firefox-settings]\n\"browser.startup.homepage\" = \"https://a.example/|https://b.example/\"\n"
        ));
        let wanted = changes(&Settings::new(), &to);
        let known =
            |id: &str| (id == "uBlock0@raymondhill.net").then(|| "uBlock Origin".to_string());
        let lines = |names: Names<'_>| -> Vec<String> {
            let all = crate::openings(&Settings::new(), &wanted, names);
            all.into_iter().flat_map(|one| one.lines).collect()
        };
        assert_eq!(
            lines(&known),
            [
                "Firefox: Homepage: https://a.example/",
                "Firefox: Homepage: https://b.example/",
                "Firefox: “uBlock Origin” added (uBlock0@raymondhill.net)",
            ]
        );
        let unknown = &lines(&|_| None)[2];
        assert!(!unknown.contains("Doma Update"), "{unknown}");
    }

    #[test]
    fn a_name_cannot_pretend_to_be_another_line() {
        let name = "[container.6]\nname = \"A\\u200bB\"\ncolor = \"red\"\nicon = \"tree\"\n";
        assert_eq!(rows("", name), ["Firefox: container “AB” added"]);
        let named = |name: &str| BLOCKER.replace("uBlock Origin", name);
        // Many blanks would begin a new line in a list, and an ID in a name could be taken for the real one.
        let blanks = "\u{a0}".repeat(40);
        let false_id = named(&format!(
            "NoScript added ({{73a6fe31-595d-460b-a920-fcc0f8843232}}){blanks}Firefox: Dark Reader"
        ));
        let id = "uBlock0@raymondhill.net";
        assert_eq!(rows("", &false_id), [format!("Firefox: {id} added")]);
        let spread = named(&format!("Dark”{blanks}Reader\u{2800}“ added"));
        let row = format!("Firefox: “Dark\" Reader \" added” added ({id})");
        assert_eq!(rows("", &spread), [row]);
        let long = &rows("", &named(&"x".repeat(150)))[0];
        assert_eq!(
            *long,
            format!("Firefox: “{}…” added ({id})", "x".repeat(60))
        );
        // Whoever turns it off can give it another name in the same step.
        let off = format!("{}enabled = false\n", named("Old toolbar thing"));
        let row = format!("Firefox: “uBlock Origin” off ({id})");
        assert_eq!(rows(BLOCKER, &off), [row]);
        // What opens nothing is no question, so the name alone is enough.
        let keys = format!("{BLOCKER}shortcuts = {{ go = \"Ctrl+Alt+U\" }}\n");
        assert_eq!(
            rows(BLOCKER, &keys),
            ["Firefox: “uBlock Origin” with other shortcuts"]
        );
    }

    #[test]
    fn an_address_always_shows_where_it_leads() {
        let long = ["b".repeat(60), "c".repeat(60), "d".repeat(60)].join(".");
        let site = format!("https://meet.google.com.{long}.evil.example");
        assert!(site.len() > 200);
        let camera = format!("[site.\"{site}\"]\ncamera = \"allow\"\n");
        assert_eq!(
            rows("", &camera),
            [format!("Firefox: camera allowed for {site}")]
        );
        let home = |pages: &str| {
            format!("[firefox-settings]\n\"browser.startup.homepage\" = \"{pages}\"\n")
        };
        // The first letter is a Cyrillic one.
        assert_eq!(
            rows("", &home("https://аpple.com/")),
            ["Firefox: Homepage: https://xn--pple-43d.com/"]
        );
        let path = "a".repeat(190);
        let pages = format!("https://good.example/{path}|about:home|https://evil.example:8443/");
        let shown = format!("https://good.example/{}…", "a".repeat(59));
        assert_eq!(
            rows("", &home(&pages)),
            [format!(
                "Firefox: Homepage: {shown}, about:home, https://evil.example:8443/"
            )]
        );
        let names: Vec<String> = (0..30).map(|at| format!("bank{at}.example")).collect();
        let hosts = format!(
            "[firefox-settings]\n\"network.trr.excluded-domains\" = \"{}\"\n",
            names.join(",")
        );
        let row = &rows("", &hosts)[0];
        assert!(row.ends_with("bank28.example, bank29.example"), "{row}");
        let engine = DOCS.replace("docs.example", &format!("docs.example.{long}.evil.example"));
        let row = &rows("", &engine)[0];
        assert!(row.ends_with(".evil.example)"), "{row}");
    }

    #[test]
    fn a_number_counts_things_and_no_lines() {
        let container = |number: usize, more: &str| {
            format!(
                "[container.{number}]\nname = \"C{number}\"\ncolor = \"red\"\nicon = \"tree\"\n{more}"
            )
        };
        // It comes first, so the order is another one, too.
        assert_eq!(
            rows("", &container(6, "place = 1\n")),
            ["Firefox: container “C6” added"]
        );
        let two = [container(6, "place = 1\n"), container(7, "")].concat();
        assert_eq!(rows("", &two), ["Firefox: 2 containers"]);
        assert_eq!(
            rows(&two, &two.replace("place = 1\n", "")),
            ["Firefox: order of the containers"]
        );
        let site = "[site.\"https://a.example\"]\ncamera = \"block\"\nmicrophone = \"block\"\n";
        assert_eq!(
            rows("", site),
            [
                "Firefox: camera not allowed for https://a.example, microphone not allowed for https://a.example"
            ]
        );
        let bar = "[firefox-window.toolbar]\nversion = 28\ntabs = [\"tabbrowser-tabs\"]\nbookmarks = []\nknown = [\"a\"]\n";
        assert_eq!(rows(bar, ""), ["Firefox: toolbar"]);
    }

    #[test]
    fn nothing_chosen_is_as_firefox_comes() {
        let set = |line: &str| format!("[firefox-settings]\n{line}\n");
        let passwords = set("\"signon.rememberSignons\" = false");
        assert_eq!(
            rows("", &passwords),
            ["Firefox: turned off: Ask to save passwords"]
        );
        assert_eq!(
            rows(&passwords, ""),
            ["Firefox: Ask to save passwords: as Firefox comes"]
        );
        let folder = set("\"browser.download.dir\" = \"~/Files\"");
        assert_eq!(
            rows(&folder, ""),
            ["Firefox: Save files to: as Firefox comes"]
        );
        assert_eq!(
            rows(
                "",
                &set("\"privacy.clearOnShutdown_v2.siteSettings\" = true")
            ),
            ["Firefox: Clear site settings when Firefox closes"]
        );
    }

    #[test]
    fn an_exchanged_bookmark_shows_where_it_leads() {
        let bank = |title: &str, url: &str| mark(title, url);
        let of = |items| Tree {
            toolbar: items,
            ..Tree::default()
        };
        let from = of(vec![bank("Bank", "https://bank.example/login")]);
        let asked = |to: &Tree| bookmark_questions(&steps(&from, to));
        // One letter more, and it is a new one.
        assert_eq!(
            asked(&of(vec![bank("Bank.", "https://bonk.example/")])),
            [
                "Bookmarks: 1 added, 1 removed",
                "Bookmark “Bank.” added: bonk.example",
            ]
        );
        let menu = Tree {
            menu: vec![bank("Bank", "https://bonk.example/")],
            ..Tree::default()
        };
        assert_eq!(
            asked(&menu),
            [
                "Bookmarks: 1 changed",
                "Bookmark “Bank”: bonk.example instead of bank.example",
            ]
        );
        // The same computer without the lock.
        assert_eq!(
            asked(&of(vec![bank("Bank", "http://bank.example/login")]))[1],
            "Bookmark “Bank”: http://bank.example/login instead of https://bank.example/login"
        );
        let far = |end: &str| format!("https://bank.example/{}{end}", "x".repeat(80));
        let far = [far("a"), far("b")].map(|url| of(vec![bank("Bank", &url)]));
        assert_eq!(
            bookmark_questions(&steps(&far[0], &far[1]))[1],
            format!(
                "Bookmark “Bank”: another page below https://bank.example/{}…",
                "x".repeat(59)
            )
        );
        // A new computer gets hundreds of them, and none was there to be exchanged.
        assert_eq!(
            bookmark_questions(&steps(&Tree::default(), &from)),
            ["Bookmarks: 1 added"]
        );
    }

    /// A number would hide all of these.
    #[test]
    fn a_bookmark_with_another_title_or_keyword_shows_where_it_leads() {
        let of = |items| Tree {
            toolbar: items,
            ..Tree::default()
        };
        let (bank, evil) = ("https://bank.example/", "https://evil.example/");
        let from = of(vec![mark("Bank", bank), mark("News", evil)]);
        let asked = |to: Vec<_>| bookmark_questions(&steps(&from, &of(to)));
        assert_eq!(
            asked(vec![mark("News", bank), mark("Bank", evil)]),
            [
                "Bookmarks: 2 changed",
                "Bookmark “News” instead of “Bank”: bank.example",
                "Bookmark “Bank” instead of “News”: evil.example",
            ]
        );
        let with = |title: &str, url: &str| {
            let keyword = crate::Keyword {
                word: "bank".into(),
                post: String::new(),
            };
            crate::Item::Mark(Mark {
                title: title.into(),
                url: url.into(),
                keywords: vec![keyword],
                ..Mark::default()
            })
        };
        let word = "“bank” in the address bar opens the bookmark";
        assert_eq!(
            asked(vec![mark("Bank", bank), with("News", evil)]),
            [
                "Bookmarks: 1 changed".into(),
                format!("{word} “News”: evil.example")
            ]
        );
        let other = "https://other.example/";
        assert_eq!(
            asked(vec![
                mark("Bank", bank),
                mark("News", evil),
                with("A", other),
                with("B", other)
            ])[1..],
            [
                "Bookmark “A” added: other.example".to_string(),
                "Bookmark “B” added: other.example".to_string(),
                format!("{word} “A”: other.example"),
            ]
        );
    }

    #[test]
    fn bookmarks_are_counted() {
        let of = |items| Tree {
            toolbar: items,
            ..Tree::default()
        };
        let doma = || mark("Doma", "https://doma.example/");
        let bank = |host: &str| mark("Bank", &format!("https://{host}/"));
        let row = |from: Vec<_>, to: Vec<_>| bookmarks(&of(from), &of(to)).map(|row| row.text);
        assert_eq!(
            row(vec![], vec![doma(), bank("a")]).as_deref(),
            Some("Bookmarks: 2 added")
        );
        let both = row(vec![doma()], vec![bank("a")]);
        assert_eq!(both.as_deref(), Some("Bookmarks: 1 added, 1 removed"));
        let turned = row(vec![doma(), bank("a")], vec![bank("a"), doma()]);
        assert_eq!(turned.as_deref(), Some("Bookmarks: in another order"));
        let empty = row(vec![], vec![folder("Work", vec![])]);
        assert_eq!(empty.as_deref(), Some("Bookmarks: 1 folder added"));
        assert_eq!(row(vec![doma()], vec![doma()]), None);
        let steps = steps(
            &of(vec![bank("bank.example"), doma()]),
            &of(vec![
                bank("bonk.example"),
                doma(),
                mark("Trick", "javascript:x()"),
            ]),
        );
        assert_eq!(
            bookmark_questions(&steps),
            [
                "Bookmarks: 1 added, 1 changed",
                "Bookmark “Trick” runs a script in the open page",
                "Bookmark “Bank”: bonk.example instead of bank.example",
            ]
        );
    }

    #[test]
    fn a_topic_is_text_and_back() {
        let mut topics = vec![
            Topic::Preference("browser.startup.page".into()),
            Topic::Extension("a@b".into()),
            Topic::Part(Part::Bookmarks),
        ];
        topics.extend(Part::SETTINGS.map(Topic::Part));
        for topic in topics {
            assert_eq!(topic.to_string().parse(), Ok(topic));
        }
        assert!("row".parse::<Topic>().is_err());
    }

    #[test]
    fn a_question_about_a_merge_has_a_name() {
        let docs = "search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";
        let text = format!(
            "[firefox]\nbookmarks = false\n[extension.\"a@b\"]\nname = \"A\"\nprivate-windows = true\n[site.\"https://meet.example\"]\ncamera = \"allow\"\nautoplay = \"block\"\n[open-file.\"application/pdf\"]\ndo = \"ask\"\n[container.6]\nname = \"Shop\"\ncolor = \"red\"\nicon = \"tree\"\n[firefox-settings]\n\"browser.startup.page\" = 3\n\"browser.startup.homepage\" = \"javascript:x\"\n[firefox-search]\ndefault = \"ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e\"\n{DOCS}"
        );
        let read = read(&text).unwrap();
        let is = |line: &str| {
            let side = side(line, &read).unwrap_or_default();
            (label(line, &read.known.settings), side)
        };
        for (line, about, side) in [
            (
                "firefox-settings.\"browser.uidensity\"",
                "Firefox: Window density",
                "Compact",
            ),
            (
                "firefox-settings.\"browser.startup.page\"",
                "Firefox: Open previous windows and tabs",
                "On",
            ),
            // It doesn't count, so nobody has words for it.
            (
                "firefox-settings.\"browser.startup.homepage\"",
                "Firefox: Homepage",
                "",
            ),
            ("firefox.settings", "Firefox settings in your profile", "On"),
            (
                "firefox.bookmarks",
                "Firefox bookmarks in your profile",
                "Off",
            ),
            (
                "site.\"https://meet.example\".camera",
                "Firefox: camera on https://meet.example",
                "Allowed",
            ),
            (
                "site.\"https://meet.example\".microphone",
                "Firefox: microphone on https://meet.example",
                "As usual",
            ),
            (
                "site.\"https://meet.example\".autoplay",
                "Firefox: autoplay on https://meet.example",
                "Without sound",
            ),
            ("extension.\"a@b\".enabled", "Firefox: extension a@b", "On"),
            (
                "extension.\"a@b\".private-windows",
                "Firefox: private windows for extension a@b",
                "Allowed",
            ),
            (
                "extension.\"a@b\"",
                "Firefox: extension a@b",
                "On, allowed in private windows",
            ),
            ("extension.\"c@d\"", "Firefox: extension c@d", "Removed"),
            (
                "open-file.\"application/pdf\"",
                "Firefox: PDF files",
                "Opened after a question",
            ),
            (
                "container.6.color",
                "Firefox: color of container “Shop”",
                "",
            ),
            ("container.6", "Firefox: container “Shop”", "“Shop”, red"),
            (
                "firefox-search.default",
                "Firefox: default search engine",
                "“Doma docs” (docs.example)",
            ),
            (
                &format!("{docs}.url"),
                "Firefox: address of search engine “Doma docs”",
                "https://docs.example/?q=words",
            ),
            (
                &format!("{docs}.hidden"),
                "Firefox: search engine “Doma docs”",
                "On",
            ),
            (
                &format!("{docs}.suggestions"),
                "Firefox: address for suggestions of search engine “Doma docs”",
                "None",
            ),
            ("later.x", "Firefox: later.x", ""),
        ] {
            assert_eq!(is(line), (about.into(), side.into()), "{line}");
        }
    }

    #[test]
    fn a_sentence_is_whole() {
        let broken = Sentence::Broken("firefox.toml", Broken::NotToml { line: Some(3) });
        assert_eq!(
            broken.to_string(),
            "firefox.toml doesn't count, because there is a mistake in line 3."
        );
        let note = Note {
            entry: "extension.\"a@b\"".into(),
            why: crate::Why::Lacks("name"),
        };
        assert_eq!(
            Sentence::Line("firefox.toml", note).to_string(),
            "extension.\"a@b\" in firefox.toml doesn't count. It has no name."
        );
    }
}
