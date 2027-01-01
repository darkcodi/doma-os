//! Which wishes have to be asked about before they get into Firefox. It is decided for each kind of thing and for each direction: what allows
//! less is free, and what allows more isn't.

use crate::bookmarks::Tree;
use crate::key::{Key, Part, Permission};
use crate::list;
use crate::value::{Changes, Does, Engine, Extension, ExtensionKind, Rule, Settings, Value};
use crate::words::{self, Names};
use std::collections::{BTreeMap, BTreeSet};

/// Whether this step opens something. `None`: as Firefox comes with Doma.
pub fn opens(key: &Key, old: Option<&Value>, new: Option<&Value>) -> bool {
    match (key, old, new) {
        (Key::Preference(name), old, new) => {
            list::find(name).is_some_and(|one| one.opens(old, new))
        }
        (Key::DefaultEngine, old, Some(new)) => old != Some(new),
        (Key::Engine(_), old, Some(Value::Engine(new))) => !new_addresses(old, new).is_empty(),
        (Key::Extension(_), old, new) => {
            fn of(value: Option<&Value>) -> Option<&Extension> {
                match value {
                    Some(Value::Extension(one)) => Some(one),
                    _ => None,
                }
            }
            match (of(old), of(new)) {
                (None, Some(_)) => true,
                // What blocks something, such as an ad blocker, lets it in when it goes. A theme blocks nothing, but ask Firefox whether it is
                // one: see `Extension::kind`.
                (Some(old), None) => old.kind == ExtensionKind::Extension && old.enabled,
                (Some(old), Some(new)) => {
                    old.enabled != new.enabled || new.private_windows && !old.private_windows
                }
                (None, None) => false,
            }
        }
        (Key::Site(_, permission), old, new) => {
            let of = |value: Option<&Value>| match value {
                Some(Value::Site(rule)) => Some(*rule),
                _ => None,
            };
            let (old, new) = (of(old), of(new));
            // Something else can block it on all websites. So no line lets in as little as it can where something comes, and as much where it goes.
            let was = lets_in(old.unwrap_or(Rule::Ask));
            let is = lets_in(new.unwrap_or(match permission {
                Permission::Cookies => Rule::Allow,
                Permission::Autoplay => Rule::Block,
                _ => Rule::Ask,
            }));
            old != new && is > was
        }
        (Key::File(_) | Key::Link(_), old, Some(Value::Kind(new))) => {
            let was = match old {
                Some(Value::Kind(old)) => Some(&old.does),
                _ => None,
            };
            let is_outside = matches!(new.does, Does::App(_) | Does::Website { .. } | Does::System);
            is_outside && was != Some(&new.does)
        }
        _ => false,
    }
}

/// How much a website may do, from nothing to everything.
fn lets_in(rule: Rule) -> u8 {
    match rule {
        Rule::BlockAll => 0,
        Rule::Block => 1,
        Rule::Ask => 2,
        Rule::Session => 3,
        Rule::Allow => 4,
    }
}

/// The addresses of an engine that this step brings: where it searches, and where its suggestions come from.
pub(crate) fn new_addresses<'a>(old: Option<&Value>, new: &'a Engine) -> Vec<&'a str> {
    let Some(new) = &new.own else {
        return Vec::new();
    };
    let old = match old {
        Some(Value::Engine(Engine { own: Some(old), .. })) => Some(old),
        _ => None,
    };
    let mut found = Vec::new();
    if old.is_none_or(|old| old.url != new.url) {
        found.push(new.url.as_str());
    }
    if let Some(suggestions) = &new.suggestions
        && old.is_none_or(|old| old.suggestions.as_ref() != Some(suggestions))
    {
        found.push(suggestions);
    }
    found
}

/// Something that has to be asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// What waits for the answer.
    pub keys: BTreeSet<Key>,
    /// What stands in the question. One line for each thing, and never fewer.
    pub lines: Vec<String>,
}

/// Everything in these changes that opens something. `names` knows what addons.mozilla.org calls an extension, because the file can call it
/// anything.
pub fn openings(from: &Settings, changes: &Changes, names: Names<'_>) -> Vec<Opening> {
    let mut to = from.clone();
    crate::apply(&mut to, changes);
    let mut found = Vec::new();
    for part in Part::SETTINGS {
        let gone = Gone::of(from, changes, part);
        // Of a website that is gone, the number says all there is. Nobody would read a line for each of 300.
        let is_counted = |key: &Key| {
            let gone = gone.as_ref().filter(|_| part == Part::Sites);
            gone.is_some_and(|gone| gone.keys.contains(key))
        };
        let of_part = changes.iter().filter(|(key, _)| key.part() == part);
        let of_part = of_part.filter(|(key, _)| !is_counted(key));
        let alone = of_part.filter(|(key, _)| opens(key, in_force(from, key), in_force(&to, key)));
        let mut alone: Vec<Opening> = alone
            .map(|(key, _)| Opening {
                keys: BTreeSet::from([key.clone()]),
                lines: words::questions(key, from, &to, names),
            })
            .collect();
        if let Some(gone) = gone {
            let line = words::goes(part, gone.things, gone.of);
            // What protects somebody has a line of its own, also if it goes together with many others.
            let mut keys = gone.keys;
            for key in alone.iter().flat_map(|one| &one.keys) {
                keys.remove(key);
            }
            match alone.first_mut().filter(|_| keys.is_empty()) {
                Some(first) => first.lines.insert(0, line),
                None => found.push(Opening {
                    keys,
                    lines: vec![line],
                }),
            }
        }
        found.extend(alone);
    }
    found
}

/// What counts for a key, also if the file says it only once for all of them: [every AI feature is blocked](list::AI_SWITCH).
fn in_force<'a>(settings: &'a Settings, key: &Key) -> Option<&'a Value> {
    let is_feature = matches!(key, Key::Preference(name) if list::is_ai_feature(name));
    let for_all = || settings.get(&Key::preference(list::AI_SWITCH));
    let own = settings.get(key);
    own.or_else(|| is_feature.then(for_all).flatten())
}

/// More than half and more than five entries of one part go at once. Nobody does that by mistake with one click, and a program or a damaged
/// file does. The same number is the brake for clicks.
pub fn much_is_gone(from: &Settings, changes: &Changes, part: Part) -> Option<BTreeSet<Key>> {
    Gone::of(from, changes, part).map(|gone| gone.keys)
}

struct Gone {
    keys: BTreeSet<Key>,
    /// As [a person counts](words::thing) them.
    things: usize,
    of: usize,
}

impl Gone {
    fn of(from: &Settings, changes: &Changes, part: Part) -> Option<Gone> {
        let mut things: BTreeMap<words::Thing<'_>, Vec<&Key>> = BTreeMap::new();
        for key in from.keys().filter(|key| key.part() == part) {
            if let Some(thing) = words::thing(key) {
                things.entry(thing).or_default().push(key);
            }
        }
        let of = things.len();
        // A website is only gone if nothing is left that it may or may not do.
        things.retain(|_, keys| keys.iter().all(|key| changes.get(key) == Some(&None)));
        for (key, _) in changes.iter().filter(|(_, new)| new.is_some()) {
            if let Some(thing) = words::thing(key) {
                things.remove(&thing);
            }
        }
        (things.len() > 5 && things.len() * 2 > of).then(|| Gone {
            things: things.len(),
            of,
            keys: things.into_values().flatten().cloned().collect(),
        })
    }
}

/// The same for bookmarks: more than half and more than twenty.
pub fn many_bookmarks_are_gone(from: &Tree, to: &Tree) -> bool {
    let before = from.marks().len();
    let gone = crate::steps(from, to).removed.len();
    gone > 20 && gone * 2 > before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::tests::mark;
    use crate::value::{Handler, OwnEngine};

    fn extension(change: impl FnOnce(&mut Extension)) -> Value {
        let mut one = Extension {
            name: "Blocker".into(),
            ..Extension::default()
        };
        change(&mut one);
        Value::Extension(one)
    }

    #[test]
    fn an_extension_is_asked_about_when_it_comes_goes_or_sees_more() {
        let key = Key::Extension("a@b".into());
        let on = extension(|_| {});
        let off = extension(|one| one.enabled = false);
        let private = extension(|one| one.private_windows = true);
        let other_name = extension(|one| one.name = "Bank".into());
        let is = |old: Option<&Value>, new: Option<&Value>| opens(&key, old, new);
        assert!(is(None, Some(&on)) && is(None, Some(&off)));
        assert!(is(Some(&on), None) && is(Some(&on), Some(&off)) && is(Some(&off), Some(&on)));
        assert!(is(Some(&on), Some(&private)) && !is(Some(&private), Some(&on)));
        assert!(!is(Some(&off), None) && !is(Some(&on), Some(&other_name)));
        let theme = extension(|one| one.kind = ExtensionKind::Theme);
        assert!(is(None, Some(&theme)) && !is(Some(&theme), None));
    }

    #[test]
    fn each_address_of_an_engine_is_asked_about() {
        let engine = |url: &str, suggestions: Option<&str>| {
            Value::Engine(Engine {
                own: Some(OwnEngine {
                    name: "Docs".into(),
                    url: url.into(),
                    suggestions: suggestions.map(String::from),
                }),
                ..Engine::default()
            })
        };
        let key = Key::Engine("x".into());
        let old = engine("https://a.example/{searchTerms}", None);
        let both = engine(
            "https://a.example/{searchTerms}",
            Some("https://b.example/{searchTerms}"),
        );
        assert!(opens(&key, None, Some(&old)));
        assert!(opens(&key, Some(&old), Some(&both)));
        assert!(!opens(&key, Some(&both), Some(&old)));
        assert!(!opens(&key, Some(&old), None));
        let hidden = Value::Engine(Engine {
            hidden: true,
            ..Engine::default()
        });
        assert!(!opens(&Key::Engine("bing".into()), None, Some(&hidden)));
        let ddg = Value::Text("ddg".into());
        assert!(opens(&Key::DefaultEngine, None, Some(&ddg)));
        assert!(!opens(&Key::DefaultEngine, Some(&ddg), None));
    }

    #[test]
    fn a_website_is_asked_about_when_it_may_do_more() {
        let key = |permission| Key::Site("https://a.example".into(), permission);
        let is = |permission, old: Option<Rule>, new: Option<Rule>| {
            let (old, new) = (old.map(Value::Site), new.map(Value::Site));
            opens(&key(permission), old.as_ref(), new.as_ref())
        };
        let camera = Permission::Camera;
        assert!(
            is(camera, None, Some(Rule::Allow)) && is(camera, Some(Rule::Block), Some(Rule::Allow))
        );
        assert!(!is(camera, None, Some(Rule::Block)) && !is(camera, Some(Rule::Allow), None));
        assert!(is(
            Permission::Cookies,
            Some(Rule::Block),
            Some(Rule::Session)
        ));
        assert!(!is(
            Permission::Cookies,
            Some(Rule::Allow),
            Some(Rule::Session)
        ));
        assert!(is(Permission::TrackingProtection, None, Some(Rule::Allow)));
    }

    #[test]
    fn a_website_is_asked_about_when_it_is_not_blocked_any_more() {
        let is = |permission, old: Option<Rule>, new: Option<Rule>| {
            let key = Key::Site("https://a.example".into(), permission);
            let (old, new) = (old.map(Value::Site), new.map(Value::Site));
            opens(&key, old.as_ref(), new.as_ref())
        };
        let can_be = |one: &Permission, rule| one.number(rule).is_some();
        for one in Permission::ALL {
            if can_be(&one, Rule::Block) && one != Permission::Autoplay {
                assert!(is(one, Some(Rule::Block), None), "{one:?}");
            }
            if one != Permission::Cookies {
                assert!(!is(one, Some(Rule::Allow), None), "{one:?}");
            }
        }
        // Without a line, cookies are allowed and stay, and a video plays without its sound.
        let (cookies, videos) = (Permission::Cookies, Permission::Autoplay);
        assert!(is(cookies, Some(Rule::Session), None) && !is(cookies, Some(Rule::Allow), None));
        assert!(is(videos, Some(Rule::BlockAll), None) && !is(videos, Some(Rule::Block), None));
        // What has never asked asks again.
        let camera = Permission::Camera;
        assert!(is(camera, Some(Rule::Block), Some(Rule::Ask)));
        assert!(!is(camera, Some(Rule::Ask), None) && !is(camera, None, Some(Rule::Ask)));
    }

    #[test]
    fn a_kind_of_file_is_asked_about_when_it_leaves_firefox() {
        let key = Key::File("application/pdf".into());
        let does = |does| {
            Value::Kind(Handler {
                does,
                endings: vec![],
            })
        };
        let app = does(Does::App("a.desktop".into()));
        assert!(opens(&key, None, Some(&app)));
        assert!(!opens(&key, Some(&app), Some(&app)));
        assert!(!opens(&key, Some(&app), Some(&does(Does::Firefox))));
        assert!(!opens(&key, None, Some(&does(Does::Save))));
        assert!(opens(&key, None, Some(&does(Does::System))));
    }

    /// A program could let one of them through with a line that says no more than `available`.
    #[test]
    fn an_exception_from_the_block_for_ai_is_asked_about() {
        let known = |lines: &str| {
            let text = format!("[firefox-settings]\n{lines}");
            crate::read(&text).unwrap().known.settings
        };
        let asked = |from: &Settings, to: &Settings| {
            let found = openings(from, &crate::changes(from, to), &|_| None);
            found.len()
        };
        let block = "\"browser.ai.control.default\" = \"blocked\"\n";
        let through = "\"browser.ai.control.translations\" = \"available\"\n";
        let [nothing, all, one] = ["", block, &[block, through].concat()].map(known);
        assert_eq!(one.len(), 2);
        assert_eq!(asked(&all, &one), 1);
        // Back again is less. On a computer where nothing is blocked, both together are less, too.
        assert_eq!((asked(&one, &all), asked(&nothing, &one)), (0, 0));
        assert_eq!(asked(&all, &nothing), 1);
    }

    #[test]
    fn many_at_once_are_one_question() {
        let site = |at: usize| Key::Site(format!("https://a{at}.example"), Permission::PopUps);
        let from: Settings = (0..10)
            .map(|at| (site(at), Value::Site(Rule::Allow)))
            .collect();
        let gone = |many: usize| -> Changes { (0..many).map(|at| (site(at), None)).collect() };
        assert_eq!(much_is_gone(&from, &gone(5), Part::Sites), None);
        assert_eq!(openings(&from, &gone(5), &|_| None), []);
        let found = openings(&from, &gone(6), &|_| None);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].keys.len(), found[0].lines.len()), (6, 1));
    }

    #[test]
    fn a_website_counts_once_and_an_order_never() {
        let site = |at: usize, what| Key::Site(format!("https://a{at}.example"), what);
        let both = [Permission::Camera, Permission::Microphone];
        let from = |many: usize| -> Settings {
            let all = (0..many).flat_map(|at| both.map(|what| site(at, what)));
            all.map(|key| (key, Value::Site(Rule::Block))).collect()
        };
        let all = |from: &Settings| -> Changes {
            let keys = from.keys().cloned();
            keys.map(|key| (key, None)).collect()
        };
        assert_eq!(much_is_gone(&from(5), &all(&from(5)), Part::Sites), None);
        let six = from(6);
        assert_eq!(
            much_is_gone(&six, &all(&six), Part::Sites).map(|keys| keys.len()),
            Some(12)
        );
        let lines = |changes: &Changes| -> Vec<String> {
            let all = openings(&six, changes, &|_| None);
            all.into_iter().flat_map(|one| one.lines).collect()
        };
        assert_eq!(lines(&all(&six)), ["Firefox: 6 of 6 websites removed"]);
        // The camera of each goes, and the microphone stays.
        let mut half = all(&six);
        half.retain(|key, _| matches!(key, Key::Site(_, Permission::Camera)));
        assert_eq!(much_is_gone(&six, &half, Part::Sites), None);
        let toolbar = "[firefox-window.toolbar]\nversion = 28\ntabs = [\"tabbrowser-tabs\"]\nbookmarks = []\nmenu-bar = [\"menubar-items\", \"a\"]\noverflow = [\"b\"]\nextensions = [\"c\"]\nknown = [\"d\"]\n";
        let toolbar = crate::read(toolbar).unwrap().known.settings;
        assert_eq!(toolbar.len(), 7);
        assert_eq!(openings(&toolbar, &all(&toolbar), &|_| None), []);
    }

    #[test]
    fn what_protects_somebody_has_a_line_also_among_many() {
        let known = |text: &str| crate::read(text).unwrap().known.settings;
        let strict = "[firefox-settings]\n\"browser.contentblocking.category\" = \"strict\"\n";
        let page = "\"browser.startup.page\" = 3\n";
        let harmless = "\"browser.uidensity\" = 2\n\"general.autoScroll\" = true\n\"browser.tabs.warnOnClose\" = true\n\"sidebar.verticalTabs\" = true\n\"accessibility.typeaheadfind\" = true\n";
        let from = known(&[strict, page, harmless].concat());
        let to = known(&format!("[firefox-settings]\n{page}"));
        let found = openings(&from, &crate::changes(&from, &to), &|_| None);
        let lines: Vec<&str> = found
            .iter()
            .flat_map(|one| one.lines.iter().map(String::as_str))
            .collect();
        assert_eq!(
            lines,
            [
                "Firefox: 6 of 7 settings removed",
                "Firefox: Enhanced Tracking Protection: Standard",
            ]
        );
        let sizes: Vec<usize> = found.iter().map(|one| one.keys.len()).collect();
        assert_eq!(sizes, [5, 1]);
        // All of them protect somebody, so nothing is left for the number.
        let blockers: String = (0..7)
            .map(|at| format!("[extension.\"a{at}@b\"]\nname = \"A\"\n"))
            .collect();
        let from = known(&blockers);
        let all = crate::changes(&from, &Settings::new());
        let found = openings(&from, &all, &|_| None);
        assert_eq!(found.len(), 7);
        assert_eq!(found[0].lines[0], "Firefox: 7 of 7 extensions removed");
        assert!(found.iter().all(|one| one.keys.len() == 1));
    }

    #[test]
    fn many_bookmarks_are_more_than_half() {
        let of = |many: usize| Tree {
            menu: (0..many)
                .map(|at| mark("x", &format!("https://a{at}.example/")))
                .collect(),
            ..Tree::default()
        };
        assert!(!many_bookmarks_are_gone(&of(20), &of(0)));
        assert!(many_bookmarks_are_gone(&of(21), &of(0)));
        assert!(!many_bookmarks_are_gone(&of(100), &of(60)));
    }
}
