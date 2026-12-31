//! Which wishes have to be asked about before they get into Firefox. It is decided for each kind of thing and for each direction: what allows
//! less is free, and what allows more isn't.

use crate::bookmarks::Tree;
use crate::key::{Key, Part};
use crate::list;
use crate::value::{Changes, Does, Engine, Extension, ExtensionKind, Rule, Settings, Value};
use crate::words::{self, Names};
use std::collections::BTreeSet;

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
                // What blocks something, such as an ad blocker, lets it in when it goes.
                (Some(old), None) => old.kind == ExtensionKind::Extension && old.enabled,
                (Some(old), Some(new)) => {
                    old.enabled != new.enabled || new.private_windows && !old.private_windows
                }
                (None, None) => false,
            }
        }
        (Key::Site(..), old, Some(Value::Site(new))) => {
            let allows = |rule: Rule| match rule {
                // It asks each time, whatever else counts.
                Rule::Block | Rule::BlockAll | Rule::Ask => 0,
                Rule::Session => 1,
                Rule::Allow => 2,
            };
            let old = match old {
                Some(Value::Site(old)) => allows(*old),
                _ => 0,
            };
            allows(*new) > old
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
        let gone = much_is_gone(from, changes, part);
        if let Some(keys) = &gone {
            let of = from.keys().filter(|key| key.part() == part).count();
            let line = words::goes(part, keys.len(), of);
            found.push(Opening {
                keys: keys.clone(),
                lines: vec![line],
            });
        }
        for (key, new) in changes.iter().filter(|(key, _)| key.part() == part) {
            let is_said = gone.as_ref().is_some_and(|keys| keys.contains(key));
            let old = from.get(key);
            if !is_said && opens(key, old, new.as_ref()) {
                found.push(Opening {
                    keys: BTreeSet::from([key.clone()]),
                    lines: words::questions(key, from, &to, names),
                });
            }
        }
    }
    found
}

/// More than half and more than five entries of one part go at once. Nobody does that by mistake with one click, and a program or a damaged
/// file does. The same number is the brake for clicks.
pub fn much_is_gone(from: &Settings, changes: &Changes, part: Part) -> Option<BTreeSet<Key>> {
    let before = from.keys().filter(|key| key.part() == part).count();
    let gone = changes
        .iter()
        .filter(|(key, new)| new.is_none() && key.part() == part && from.contains_key(key));
    let gone: BTreeSet<Key> = gone.map(|(key, _)| key.clone()).collect();
    (gone.len() > 5 && gone.len() * 2 > before).then_some(gone)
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
    use crate::key::Permission;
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
