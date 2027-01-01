//! What a [`Key`] can be set to, and whole sets of them.

use crate::key::{DOMA_KEYS_BUTTON, Key, Part, Permission};
use crate::list;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What somebody has chosen. [`check`](crate::check()) knows which kind belongs to which key.
///
/// Only add kinds and fields, with a default: the memory of an older Doma has them, too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Value {
    /// A switch: a preference, and whether the menu bar shows.
    Flag(bool),
    /// A preference, the zoom in percent, and the version of the toolbar.
    Number(i64),
    /// A preference, the ID of the theme, and that of the engine that answers.
    Text(String),
    /// Buttons, and the order of the engines.
    List(Vec<String>),
    /// The order of the containers.
    Numbers(Vec<u32>),
    Engine(Engine),
    Extension(Extension),
    Container(Container),
    Site(Rule),
    Kind(Handler),
}

/// A search engine. One that Firefox brings is only there if somebody has changed something about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Engine {
    /// Of one that somebody has added. `None`: Firefox brings it.
    pub own: Option<OwnEngine>,
    pub keyword: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OwnEngine {
    pub name: String,
    /// With `{searchTerms}` in it.
    pub url: String,
    pub suggestions: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExtensionKind {
    #[default]
    Extension,
    Theme,
    Dictionary,
    /// A language pack.
    Language,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Extension {
    /// What it calls itself. For people, and no choice: see [`Value::is_like`].
    pub name: String,
    /// What it is, and no choice either. **Only Firefox knows it:** a file can call a blocker a theme.
    pub kind: ExtensionKind,
    /// Always `true` for a theme. Which one is on says [`Key::Theme`].
    pub enabled: bool,
    pub private_windows: bool,
    /// By the name of the command. An empty one means that somebody has taken it away.
    pub shortcuts: BTreeMap<String, String>,
}

impl Default for Extension {
    fn default() -> Extension {
        Extension {
            name: String::new(),
            kind: ExtensionKind::default(),
            enabled: true,
            private_windows: false,
            shortcuts: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Container {
    Here {
        name: String,
        color: String,
        icon: String,
    },
    /// Somebody has removed one of the four that Firefox comes with. No line about it means that it is there as it comes.
    Gone,
}

/// What a website may do. [`Permission::number`] says what Firefox calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    Allow,
    Block,
    /// Even if something else counts for all others.
    Ask,
    /// Only until Firefox ends.
    Session,
    /// Autoplay: neither sound nor pictures. [`Rule::Block`] is only the sound.
    BlockAll,
}

impl Rule {
    pub const ALL: [Rule; 5] = [
        Rule::Allow,
        Rule::Block,
        Rule::Ask,
        Rule::Session,
        Rule::BlockAll,
    ];

    /// Its name in `firefox.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Rule::Allow => "allow",
            Rule::Block => "block",
            Rule::Ask => "ask",
            Rule::Session => "session",
            Rule::BlockAll => "block-all",
        }
    }
}

impl Permission {
    /// The number in `permissions.sqlite`. `None`: Firefox has no such choice here.
    pub fn number(self, rule: Rule) -> Option<i64> {
        use Permission as P;
        let can_allow = !matches!(
            self,
            P::OpenLinks | P::SavePasswords | P::Vpn | P::Translate
        );
        let can_block = !matches!(
            self,
            P::PopUps | P::InstallExtensions | P::Http | P::KeepData | P::TrackingProtection
        );
        match (rule, self) {
            (Rule::Allow, _) if can_allow => Some(1),
            (Rule::Block, _) if can_block => Some(2),
            (Rule::Ask, P::Camera | P::Microphone) => Some(3),
            (Rule::BlockAll, P::Autoplay) => Some(5),
            (Rule::Session, P::Cookies) => Some(8),
            (Rule::Session, P::Http) => Some(9),
            _ => None,
        }
    }

    pub fn rule(self, number: i64) -> Option<Rule> {
        Rule::ALL
            .into_iter()
            .find(|rule| self.number(*rule) == Some(number))
    }
}

/// What Firefox does with a kind of file or link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Handler {
    pub does: Does,
    /// What such files end in, such as `csv`. Firefox needs them for a kind that it doesn't know, and nobody chooses them:
    /// see [`Value::is_like`].
    #[serde(default)]
    pub endings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Does {
    Save,
    Ask,
    /// Opens it itself.
    Firefox,
    /// Opens it with the app that the system has for it.
    System,
    /// Opens it with this app: the name of its `.desktop` file.
    App(String),
    /// Opens it on a website. The address has a `%s` in it.
    Website {
        name: String,
        url: String,
    },
}

/// Kinds that Firefox opens itself, and what they end in. So [`Does::Firefox`] is no choice there.
pub const OPENED_BY_FIREFOX: [(&str, &str); 4] = [
    ("application/pdf", "pdf"),
    ("image/webp", "webp"),
    ("image/avif", "avif"),
    ("image/jxl", "jxl"),
];

/// The four containers that Firefox comes with: number, color and icon. Their names are in the language of the window, so nobody writes them
/// down.
pub const USUAL_CONTAINERS: [(u32, &str, &str); 4] = [
    (1, "blue", "fingerprint"),
    (2, "orange", "briefcase"),
    (3, "green", "dollar"),
    (4, "pink", "cart"),
];

pub const DEFAULT_THEME: &str = "default-theme@mozilla.org";

/// All that somebody has chosen, or a part of it. A key that isn't there means: as Firefox comes with Doma.
pub type Settings = BTreeMap<Key, Value>;

/// What becomes of some keys. `None`: as Firefox comes with Doma.
pub type Changes = BTreeMap<Key, Option<Value>>;

impl Value {
    /// The same choice. The name and the kind of an extension and the endings of a kind of file aren't chosen, and Firefox changes them by
    /// itself.
    pub fn is_like(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Extension(one), Value::Extension(other)) => {
                let named = Extension {
                    name: one.name.clone(),
                    kind: one.kind,
                    ..other.clone()
                };
                *one == named
            }
            (Value::Kind(one), Value::Kind(other)) => one.does == other.does,
            _ => self == other,
        }
    }
}

pub(crate) fn is_like(one: Option<&Value>, other: Option<&Value>) -> bool {
    match (one, other) {
        (None, None) => true,
        (Some(one), Some(other)) => one.is_like(other),
        _ => false,
    }
}

/// What gets from one set to the other. **This is the only right way to compare two of them:** it leaves out what [is no
/// choice](Value::is_like), and [what stands aside](Key::is_aside) unless a row of buttons changes, too.
pub fn changes(from: &Settings, to: &Settings) -> Changes {
    let keys: BTreeSet<&Key> = from.keys().chain(to.keys()).collect();
    let mut changes: Changes = keys
        .into_iter()
        .filter(|key| !is_like(from.get(key), to.get(key)))
        .map(|key| (key.clone(), to.get(key).cloned()))
        .collect();
    if !changes.keys().any(|key| matches!(key, Key::Toolbar(_))) {
        changes.retain(|key, _| !key.is_aside());
    }
    changes
}

/// Puts changes into a set.
pub fn apply(settings: &mut Settings, changes: &Changes) {
    for (key, value) in changes {
        match value {
            Some(value) => _ = settings.insert(key.clone(), value.clone()),
            None => _ = settings.remove(key),
        }
    }
}

/// What one side has, and what nobody can say about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Known {
    pub settings: Settings,
    pub unknown: Unknown,
}

/// What can't be read, or isn't for the profile. **That isn't the same as "nothing":** these keys don't move in any direction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Unknown {
    pub parts: BTreeSet<Part>,
    pub keys: BTreeSet<Key>,
}

impl Unknown {
    pub fn has(&self, key: &Key) -> bool {
        self.parts.contains(&key.part()) || self.keys.contains(key)
    }

    pub fn add(&mut self, other: Unknown) {
        self.parts.extend(other.parts);
        self.keys.extend(other.keys);
    }
}

impl Known {
    /// From what somebody has read: puts it into its [one form](tidy), and makes unknown what [isn't for the profile](crate::check()).
    /// Every reader of a file of Firefox ends with this, so that nothing else has to know these rules.
    pub fn of(found: Settings) -> Known {
        let mut known = Known::default();
        for (key, value) in found {
            match crate::check(&key, &value) {
                Ok(()) => _ = known.settings.insert(key, value),
                Err(_) => _ = known.unknown.keys.insert(key),
            }
        }
        for part in Part::SETTINGS {
            let count = known.settings.keys().filter(|key| key.part() == part);
            if count.count() > crate::limits::ENTRIES {
                known.unknown.parts.insert(part);
            }
        }
        let Known { settings, unknown } = &mut known;
        settings.retain(|key, _| !unknown.has(key));
        tidy(settings);
        known
    }

    pub fn unknown(part: Part) -> Known {
        let unknown = Unknown {
            parts: BTreeSet::from([part]),
            keys: BTreeSet::new(),
        };
        Known {
            settings: Settings::new(),
            unknown,
        }
    }

    /// Puts another part beside this one.
    pub fn add(&mut self, other: Known) {
        self.settings.extend(other.settings);
        self.unknown.add(other.unknown);
        let Known { settings, unknown } = self;
        settings.retain(|key, _| !unknown.has(key));
    }
}

/// What has to be so before this line says anything, if it isn't. **Such a line sleeps, and somebody's click on something else wakes it up.**
/// `settings` are all lines beside it, before they are [tidy](tidy()).
pub(crate) fn sleeps_until(
    settings: &Settings,
    key: &Key,
    value: &Value,
) -> Option<&'static str> {
    let Key::Preference(name) = key else {
        return None;
    };
    let one = list::find(name)?;
    let is = |name: &str, word: &str| {
        settings.get(&Key::preference(name)) == Some(&Value::Text(word.into()))
    };
    if one.is_part() && !one.is_usual(value) && !is(list::CATEGORY, "custom") {
        return Some("Enhanced Tracking Protection is Custom");
    }
    let is_exception = one.is_let_through(value) && !is(list::AI_SWITCH, "blocked");
    is_exception.then_some("AI enhancements are blocked")
}

/// The one form that each set has, so that comparing is enough: what is as Firefox comes with Doma goes away, and so does what counts for
/// nothing.
pub fn tidy(settings: &mut Settings) {
    let is = |name: &str, word: &str| {
        settings.get(&Key::preference(name)) == Some(&Value::Text(word.into()))
    };
    let is_custom = is(list::CATEGORY, "custom");
    let blocks_ai = is(list::AI_SWITCH, "blocked");
    settings.retain(|key, value| match (key, &mut *value) {
        (Key::Preference(name), value) => match list::find(name) {
            Some(one) if one.is_part() && !is_custom => false,
            // Then no line means that it is blocked, too.
            Some(one) if blocks_ai && one.is_let_through(value) => true,
            Some(one) => !one.is_usual(value),
            None => true,
        },
        (Key::Theme, Value::Text(id)) => id != DEFAULT_THEME,
        // Doma shows it from the start.
        (Key::MenuBar, value) => *value != Value::Flag(true),
        (Key::Zoom, value) => *value != Value::Number(100),
        (Key::Toolbar(row), Value::List(buttons)) => {
            buttons.retain(|one| one != DOMA_KEYS_BUTTON);
            buttons != row.usual()
        }
        (Key::ToolbarKnown, Value::List(buttons)) => {
            buttons.retain(|one| one != DOMA_KEYS_BUTTON);
            buttons.sort();
            buttons.dedup();
            !buttons.is_empty()
        }
        (Key::EngineOrder, Value::List(engines)) => !engines.is_empty(),
        (Key::Engine(_), Value::Engine(engine)) => *engine != Engine::default(),
        (Key::Container(number), Value::Container(container)) => {
            if let Container::Here { color, .. } = container {
                // Old names, which Firefox takes and then shows no color.
                match color.as_str() {
                    "turquoise" => *color = "cyan".into(),
                    "toolbar" => *color = "gray".into(),
                    _ => {}
                }
            }
            // Nobody needs to know that one is gone that never was there.
            *container != Container::Gone || is_usual_container(*number)
        }
        (Key::File(kind), Value::Kind(handler)) => {
            let is_its_own = OPENED_BY_FIREFOX.iter().any(|(own, _)| own == kind);
            !(is_its_own && handler.does == Does::Firefox)
        }
        _ => true,
    });
    // What a click on another one writes, too, says nothing beside it.
    let along = settings.iter().filter_map(|(key, value)| match key {
        Key::Preference(name) => Some(list::find(name)?.along(Some(value))),
        _ => None,
    });
    let follows: Vec<Key> = along
        .flatten()
        .filter_map(|(name, line)| Some((Key::preference(name), line?)))
        .filter(|(key, line)| settings.get(key) == Some(line))
        .map(|(key, _)| key)
        .collect();
    for key in follows {
        settings.remove(&key);
    }
    // Without a row, they say nothing.
    if !settings.keys().any(|key| matches!(key, Key::Toolbar(_))) {
        settings.retain(|key, _| !key.is_aside());
    }
    if settings.contains_key(&Key::ContainerOrder) {
        let order = containers_in_order(settings);
        match order.is_sorted() {
            true => _ = settings.remove(&Key::ContainerOrder),
            false => _ = settings.insert(Key::ContainerOrder, Value::Numbers(order)),
        }
    }
}

fn is_usual_container(number: u32) -> bool {
    USUAL_CONTAINERS.iter().any(|(usual, ..)| *usual == number)
}

/// The numbers of all containers that these settings know, in their order. The usual four are there unless they are gone.
pub fn containers_in_order(settings: &Settings) -> Vec<u32> {
    let mut there: BTreeSet<u32> = USUAL_CONTAINERS.iter().map(|(usual, ..)| *usual).collect();
    for (key, value) in settings {
        match (key, value) {
            (Key::Container(number), Value::Container(Container::Gone)) => {
                there.remove(number);
            }
            (Key::Container(number), _) => _ = there.insert(*number),
            _ => {}
        }
    }
    let mut order = Vec::new();
    if let Some(Value::Numbers(wanted)) = settings.get(&Key::ContainerOrder) {
        order.extend(wanted.iter().filter(|number| there.remove(number)));
    }
    order.extend(there);
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Row;

    fn work(color: &str) -> Value {
        Value::Container(Container::Here {
            name: "Work".into(),
            color: color.into(),
            icon: "briefcase".into(),
        })
    }

    #[test]
    fn what_is_as_firefox_comes_says_nothing() {
        let text = |text: &str| Value::Text(text.into());
        let kind = |does| {
            Value::Kind(Handler {
                does,
                endings: vec![],
            })
        };
        let row = Row::NavBar.usual().iter().map(|one| one.to_string());
        let mut row: Vec<String> = row.collect();
        row.insert(3, DOMA_KEYS_BUTTON.into());
        let mut settings = Settings::from([
            (Key::preference("browser.startup.page"), Value::Number(1)),
            (Key::preference("browser.uidensity"), Value::Number(1)),
            (Key::preference(list::CATEGORY), text("standard")),
            (
                Key::preference("network.cookie.cookieBehavior"),
                Value::Number(1),
            ),
            (
                Key::preference("browser.ai.control.translations"),
                text("available"),
            ),
            (Key::preference("network.trr.custom_uri"), text(" ")),
            (Key::Theme, text(DEFAULT_THEME)),
            (Key::MenuBar, Value::Flag(true)),
            (Key::Zoom, Value::Number(100)),
            (Key::Toolbar(Row::NavBar), Value::List(row)),
            (Key::ToolbarVersion, Value::Number(28)),
            (
                Key::ToolbarKnown,
                Value::List(vec!["developer-button".into()]),
            ),
            (Key::Engine("bing".into()), Value::Engine(Engine::default())),
            (Key::Container(9), Value::Container(Container::Gone)),
            (Key::ContainerOrder, Value::Numbers(vec![1, 2, 7])),
            (Key::File("application/pdf".into()), kind(Does::Firefox)),
        ]);
        tidy(&mut settings);
        assert_eq!(settings, Settings::new());
    }

    #[test]
    fn a_choice_stays() {
        let kept = Settings::from([
            (Key::preference("browser.uidensity"), Value::Number(0)),
            (
                Key::preference(list::CATEGORY),
                Value::Text("custom".into()),
            ),
            (
                Key::preference("network.cookie.cookieBehavior"),
                Value::Number(1),
            ),
            (Key::MenuBar, Value::Flag(false)),
            (Key::Container(3), Value::Container(Container::Gone)),
            (Key::Container(6), work("cyan")),
            (Key::ContainerOrder, Value::Numbers(vec![6, 1, 2, 4])),
        ]);
        let mut settings = kept.clone();
        settings.insert(Key::Container(6), work("turquoise"));
        // One that isn't there any more, and one that isn't named.
        settings.insert(Key::ContainerOrder, Value::Numbers(vec![6, 9, 3, 1]));
        tidy(&mut settings);
        assert_eq!(settings, kept);
        let once = settings.clone();
        tidy(&mut settings);
        assert_eq!(settings, once, "it changes for ever");
    }

    /// Firefox can't tell them apart either, so two sets with and without it have to be the same.
    #[test]
    fn what_follows_from_another_one_says_nothing() {
        let points = Key::preference("browser.ai.control.linkPreviewKeyPoints");
        let previews = Key::preference("browser.ml.linkPreview.enabled");
        let mut settings = Settings::from([
            (points.clone(), Value::Text("blocked".into())),
            (previews.clone(), Value::Flag(false)),
        ]);
        tidy(&mut settings);
        assert_eq!(settings.keys().collect::<Vec<_>>(), [&points]);
        settings.insert(points, Value::Text("enabled".into()));
        settings.insert(previews, Value::Flag(false));
        tidy(&mut settings);
        assert_eq!(settings.len(), 2, "somebody has turned the previews off");
    }

    /// Somebody has blocked all of it and then let one feature through again. Without a line for that, it is blocked on the next computer.
    #[test]
    fn what_is_let_through_counts_only_beside_the_block() {
        let word = |word: &str| Value::Text(word.into());
        let points = Key::preference("browser.ai.control.linkPreviewKeyPoints");
        let mut settings = Settings::from([
            (Key::preference(list::AI_SWITCH), word("blocked")),
            (points.clone(), word("available")),
            (
                Key::preference("browser.ai.control.translations"),
                word("default"),
            ),
        ]);
        tidy(&mut settings);
        assert_eq!(settings.len(), 2);
        assert_eq!(settings[&points], word("available"));
        // Nothing is blocked any more. Firefox writes `available` for that as well.
        settings.insert(Key::preference(list::AI_SWITCH), word("available"));
        tidy(&mut settings);
        assert_eq!(settings, Settings::new());
    }

    /// `tidy` takes a menu bar that shows for "as Firefox comes".
    #[test]
    fn the_menu_bar_shows_because_doma_says_so() {
        let nix = include_str!("../../../nix/modules/firefox.nix");
        assert!(nix.contains("DisplayMenuBar = \"default-on\";"));
    }

    #[test]
    fn what_nobody_chooses_is_no_change() {
        let mut from = Settings::from([(
            Key::Extension("a@b".into()),
            Value::Extension(Extension {
                name: "Old name".into(),
                ..Extension::default()
            }),
        )]);
        from.insert(Key::ToolbarVersion, Value::Number(28));
        let mut to = from.clone();
        to.insert(Key::ToolbarVersion, Value::Number(29));
        let Some(Value::Extension(extension)) = to.get_mut(&Key::Extension("a@b".into())) else {
            unreachable!()
        };
        extension.name = "New name".into();
        assert_eq!(changes(&from, &to), Changes::new());
        // With a row, its version goes along.
        let row = Value::List(vec!["tabbrowser-tabs".into()]);
        to.insert(Key::Toolbar(Row::Tabs), row);
        let changed = changes(&from, &to);
        assert_eq!(changed.len(), 2);
        apply(&mut from, &changed);
        assert_eq!(changes(&from, &to), Changes::new());
    }

    #[test]
    fn what_is_not_for_the_profile_is_unknown() {
        let home = Key::preference("browser.startup.homepage");
        let page = Key::preference("browser.startup.page");
        let found = Settings::from([
            (
                home.clone(),
                Value::Text("https://me:secret@example.org/".into()),
            ),
            (page.clone(), Value::Number(3)),
        ]);
        let mut known = Known::of(found);
        assert!(known.unknown.has(&home) && !known.unknown.has(&page));
        assert_eq!(known.settings.len(), 1);
        known.add(Known::unknown(Part::Preferences));
        assert!(known.unknown.has(&page) && known.settings.is_empty());
    }

    #[test]
    fn each_permission_has_its_own_numbers() {
        assert_eq!(Permission::Cookies.rule(8), Some(Rule::Session));
        assert_eq!(Permission::Http.rule(9), Some(Rule::Session));
        assert_eq!(Permission::Autoplay.rule(5), Some(Rule::BlockAll));
        assert_eq!(Permission::PopUps.rule(2), None);
        assert_eq!(Permission::Camera.rule(99), None);
        for one in Permission::ALL {
            let can = Rule::ALL
                .into_iter()
                .filter(|rule| one.number(*rule).is_some());
            for rule in can {
                assert_eq!(one.rule(one.number(rule).unwrap()), Some(rule), "{one:?}");
            }
        }
    }

    #[test]
    fn the_memory_reads_what_it_has_written() {
        let settings = Settings::from([
            (Key::Container(6), work("cyan")),
            (
                Key::Site("https://a.example".into(), Permission::Camera),
                Value::Site(Rule::Allow),
            ),
            (
                Key::Link("mailto".into()),
                Value::Kind(Handler {
                    does: Does::App("doma-mail.desktop".into()),
                    endings: vec![],
                }),
            ),
            (
                Key::Extension("a@b".into()),
                Value::Extension(Extension::default()),
            ),
        ]);
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        // From a Doma that knew less about them.
        let older: Value = serde_json::from_str(r#"{"extension":{"name":"x"}}"#).unwrap();
        assert!(older.is_like(&Value::Extension(Extension::default())));
    }
}
