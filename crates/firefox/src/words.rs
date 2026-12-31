//! What people read: a row in **Your changes**, a line in the question, and the names of versions. Most names here come from strangers, so all
//! of them are made safe to read first.

use crate::bookmarks::{Mark, Steps, Tree, steps};
use crate::file::{Broken, Note, key_of};
use crate::key::{Key, Part, Permission};
use crate::list::{self, Said};
use crate::look::Which;
use crate::opens::{new_addresses, opens};
use crate::value::{
    Changes, Container, DEFAULT_THEME, Does, Engine, Extension, Rule, Settings, Value, changes,
};
use doma_permissions::plain;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;
use url::Url;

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
    let things: BTreeSet<&str> = keys
        .iter()
        .filter_map(|key| match key {
            Key::Site(site, _) => Some(site.as_str()),
            _ => None,
        })
        .collect();
    let count = match part {
        Part::Sites => things.len(),
        // The rows of buttons are one toolbar.
        Part::Toolbar => usize::from(!keys.is_empty()),
        _ => keys.len(),
    };
    match (count, keys) {
        (0, _) => Vec::new(),
        (_, [only]) => vec![phrase(only, from, to)],
        (1, _) if part == Part::Toolbar => vec![about(keys[0])],
        (2..=3, keys) if part == Part::Search => {
            keys.iter().map(|key| phrase(key, from, to)).collect()
        }
        (count, _) if !is_alone => vec![format!("{count} more")],
        (1, keys) => keys.iter().map(|key| phrase(key, from, to)).collect(),
        (count, _) => vec![format!("{count} {}", of_part(part))],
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

/// What the question says about a switch in `doma.toml` that somebody has turned on.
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

/// What the question about a bookmark file says that Doma hasn't written: how many come, go and change, and where each changed address leads now.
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
    for (old, new) in steps.changed.iter().filter(|(old, new)| old.url != new.url) {
        if !is_script(&new) {
            let (old, title, new) = (host(&old.url), title(new), host(&new.url));
            lines.push(format!("Bookmark {title}: {new} instead of {old}"));
        }
    }
    lines
}

fn title(mark: &Mark) -> String {
    match plain(&mark.title) {
        title if title.trim().is_empty() => host(&mark.url),
        title => title,
    }
}

/// The computer that an address leads to, or the address if it leads to none.
fn host(url: &str) -> String {
    let read = Url::parse(&url.replace("{searchTerms}", "words"));
    let read = read.ok().and_then(|url| url.host_str().map(String::from));
    plain(&read.unwrap_or_else(|| url.into()))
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

/// What a line in the file is about that two computers have changed.
pub fn label(line: &str) -> String {
    match key_of(line) {
        Some(key) => format!("Firefox: {}", about(&key)),
        None => format!("Firefox: {}", plain(line)),
    }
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
        Key::Extension(id) => plain(id),
        Key::ContainerOrder => "order of the containers".into(),
        Key::Container(number) => format!("container {number}"),
        Key::Site(site, _) => plain(site),
        Key::File(kind) => plain(kind),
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

/// What a website may do now: *camera allowed*.
fn of_site(permission: Permission, rule: Option<Rule>) -> String {
    let what = match permission {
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
    };
    match rule {
        Some(Rule::Allow) => format!("{what} allowed"),
        Some(Rule::Block) if permission == Permission::Autoplay => "autoplay without sound".into(),
        Some(Rule::Block | Rule::BlockAll) => format!("{what} not allowed"),
        Some(Rule::Ask) => format!("{what} only after a question"),
        Some(Rule::Session) => format!("{what} allowed until Firefox closes"),
        None => format!("{what} as on other websites"),
    }
}

fn of_kind(key: &Key, does: Option<&Does>) -> String {
    let does = match does {
        Some(Does::Save) => "saved".into(),
        Some(Does::Ask) => "opened after a question".into(),
        Some(Does::Firefox) => "opened in Firefox".into(),
        Some(Does::System) => "opened with the app of the system".into(),
        Some(Does::App(app)) => format!("opened with {}", plain(app)),
        Some(Does::Website { url, .. }) => format!("opened at {}", host(&url.replace("%s", "x"))),
        None => "as usual".into(),
    };
    format!("{} {does}", about(key))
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
                Said::Off => format!("{} off", one.label),
                Said::Is(value) => format!("{}: {}", one.label, plain(&value)),
                Said::Nothing => format!("{}: nothing", one.label),
            }
        }
        Key::Theme => {
            let id = match new {
                Some(Value::Text(id)) => id.as_str(),
                _ => DEFAULT_THEME,
            };
            let name = match id {
                DEFAULT_THEME => "of the system".into(),
                "firefox-compact-dark@mozilla.org" => "Dark".into(),
                "firefox-compact-light@mozilla.org" => "Light".into(),
                "firefox-alpenglow@mozilla.org" => "Alpenglow".into(),
                id => match extension(to, &Key::Extension(id.into())) {
                    Some(one) => plain(&one.name),
                    None => plain(id),
                },
            };
            format!("theme {name}")
        }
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
            Some(Value::Text(id)) => {
                let one = engine(to, id);
                let own = one.and_then(|one| one.own.as_ref());
                let place = own.map(|own| format!(" ({})", host(&own.url)));
                let name = engine_name(id, one);
                format!("searches with {name}{}", place.unwrap_or_default())
            }
            _ => "searches as Firefox comes".into(),
        },
        Key::Engine(id) => {
            let (was, is) = (engine(from, id), engine(to, id));
            let name = engine_name(id, is.or(was));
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
            let name = is.or(was).map(|one| plain(&one.name));
            let name = name.filter(|name| !name.trim().is_empty());
            format!(
                "{} {}",
                name.unwrap_or_else(|| plain(id)),
                of_extension(was, is)
            )
        }
        Key::Container(number) => {
            let name = |value: Option<&Value>| match value {
                Some(Value::Container(Container::Here { name, .. })) => Some(plain(name)),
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
        Key::Site(site, permission) => {
            let rule = match new {
                Some(Value::Site(rule)) => Some(*rule),
                _ => None,
            };
            format!("{}: {}", plain(site), of_site(*permission, rule))
        }
        Key::File(_) | Key::Link(_) => {
            let does = match new {
                Some(Value::Kind(handler)) => Some(&handler.does),
                _ => None,
            };
            of_kind(key, does)
        }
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
            let id = plain(id);
            vec![match names(&id) {
                Some(name) => format!("Firefox: {} {what} ({id})", plain(&name)),
                None => format!("Firefox: {id} {what}. Mozilla has no name for it"),
            }]
        }
        Key::Preference(name) if name == list::HOME_PAGE => {
            let home = list::find(name).map(|one| one.new_pages(from.get(key), to.get(key)));
            let home = home.unwrap_or_default();
            let line = |page: &String| format!("Firefox: {}: {}", about(key), plain(page));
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
            ["Firefox: Open previous windows and tabs off"]
        );
        let both = format!("{page}\"browser.uidensity\" = 2\n{BLOCKER}");
        assert_eq!(
            rows("", &both),
            [
                "Firefox: uBlock Origin added",
                "Firefox: Open previous windows and tabs",
                "Firefox: Window density: Touch",
            ],
            "what opens something comes first"
        );
        let off = format!("{BLOCKER}enabled = false\nprivate-windows = true\n");
        let row = "Firefox: uBlock Origin off, allowed in private windows";
        assert_eq!(rows(BLOCKER, &off), [row]);
        assert_eq!(rows(BLOCKER, ""), ["Firefox: uBlock Origin removed"]);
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
                "Firefox: https://a3.example: camera allowed, https://a4.example: camera allowed, 5 more"
            ]
        );
    }

    #[test]
    fn everything_else_has_words() {
        let page = "[container.6]\nname = \"Work\"\ncolor = \"red\"\nicon = \"tree\"\n";
        assert_eq!(rows("", page), ["Firefox: container Work added"]);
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
            ["Firefox: search engine Doma docs added (docs.example)"]
        );
        let other = DOCS.replace("docs.example", "evil.example");
        assert_eq!(
            rows(DOCS, &other),
            ["Firefox: search engine Doma docs searches at evil.example"]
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
                "Firefox: uBlock Origin added (uBlock0@raymondhill.net)",
            ]
        );
        let unknown = &lines(&|_| None)[2];
        assert!(!unknown.contains("Doma Update"), "{unknown}");
    }

    #[test]
    fn a_name_cannot_pretend_to_be_another_line() {
        let name = "[container.6]\nname = \"A\\u200bB\"\ncolor = \"red\"\nicon = \"tree\"\n";
        assert_eq!(rows("", name), ["Firefox: container AB added"]);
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
                "Bookmark Trick runs a script in the open page",
                "Bookmark Bank: bonk.example instead of bank.example",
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
        assert_eq!(
            label("firefox-settings.\"browser.uidensity\""),
            "Firefox: Window density"
        );
        assert_eq!(label("extension.\"a@b\".enabled"), "Firefox: a@b");
        assert_eq!(label("container.6.name"), "Firefox: container 6");
        assert_eq!(label("later.x"), "Firefox: later.x");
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
