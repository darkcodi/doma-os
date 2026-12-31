//! A Firefox profile for a computer on which Firefox was never open, so that everything is there in its first window.
//!
//! It is written as any other: each writer makes a new file if there is none. Only [the list of profiles](crate::profiles_ini::write) isn't in here,
//! because it goes to another folder and comes last. Extensions need a download first, so they follow at the next end of Firefox.

use crate::{Contents, File, Lines, Prepared, Trouble, Wish, prefs, whole};
use doma_firefox::{Key, Value};
use std::collections::BTreeSet;

/// All files for a [`Wish`] whose [`whole`](doma_firefox::look::Plan::whole) is everything that somebody has chosen.
pub fn make(wish: &Wish) -> Result<Prepared, Trouble> {
    // Without it, Firefox puts a button for importing bookmarks onto their toolbar, which would look like somebody's choice.
    let lines = Lines::from([(
        "browser.bookmarks.addedImportButton".into(),
        Some(Value::Flag(true)),
    )]);
    let mut contents = Contents::from([(File::Prefs, prefs::write(None, &lines)?)]);
    let is_extension = |key: &Key| matches!(key, Key::Extension(_));
    let mut wish = wish.clone();
    let plan = &mut wish.plan;
    let later = plan.whole.keys().filter(|key| is_extension(key));
    let later: BTreeSet<Key> = later.cloned().collect();
    plan.whole.retain(|key, _| !is_extension(key));
    let all = plan.whole.iter();
    plan.changes = all
        .map(|(key, value)| (key.clone(), Some(value.clone())))
        .collect();
    plan.park.clear();
    let mut new = whole::prepare(&contents, &wish)?;
    contents.append(&mut new.contents);
    new.contents = contents;
    new.left.extend(later);
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Place;
    use doma_firefox::look::Plan;
    use doma_firefox::{
        Container, Extension, Item, Mark, Permission, Rule, Settings, Tree, Unknown, list,
    };

    /// Firefox says it with the first line that it writes.
    fn not_said_yet() -> Unknown {
        Unknown {
            keys: [Key::preference(list::CLEAR_FORMS)].into(),
            ..Unknown::default()
        }
    }

    #[test]
    fn everything_is_there_before_the_first_start() {
        let camera = Key::Site("https://meet.example".into(), Permission::Camera);
        let work = Container::Here {
            name: "Work".into(),
            color: "purple".into(),
            icon: "briefcase".into(),
        };
        let whole = Settings::from([
            (Key::preference("browser.startup.page"), Value::Number(3)),
            (Key::MenuBar, Value::Flag(false)),
            (Key::Zoom, Value::Number(125)),
            (Key::Container(6), Value::Container(work)),
            (camera, Value::Site(Rule::Allow)),
        ]);
        let extension = Key::Extension("uBlock0@raymondhill.net".into());
        let mark = Mark {
            title: "Doma".into(),
            url: "https://doma.example/".into(),
            ..Mark::default()
        };
        let mut wish = Wish {
            plan: Plan {
                whole: whole.clone(),
                bookmarks: Some(Tree {
                    toolbar: vec![Item::Mark(mark)],
                    ..Tree::default()
                }),
                ..Plan::default()
            },
            place: Place {
                home: "/home/t".into(),
                folder: "/home/t/.config/mozilla/firefox/d0ma5ett.default".into(),
            },
            now: 1_798_745_434_972,
            ..Wish::default()
        };
        let one = Value::Extension(Extension {
            name: "uBlock Origin".into(),
            ..Extension::default()
        });
        wish.plan.whole.insert(extension.clone(), one);
        let new = make(&wish).unwrap();
        assert_eq!(new.left, [extension].into(), "it needs a download first");
        let found = whole::read(&new.contents, &wish.place);
        assert_eq!(found.known.settings, whole);
        assert_eq!(found.known.unknown, not_said_yet());
        let lines = prefs::parse(Some(&new.contents[&File::Prefs])).unwrap();
        let is_on = |name| lines.get(name) == Some(&Value::Flag(true));
        assert!(is_on("browser.bookmarks.addedImportButton"));
        assert!(is_on("browser.places.importBookmarksHTML"));
        assert!(new.contents.contains_key(&File::Import));
        assert!(
            !new.contents.contains_key(&File::Profiles),
            "that comes last"
        );
    }

    #[test]
    fn nothing_chosen_is_nearly_nothing_written() {
        let new = make(&Wish::default()).unwrap();
        assert_eq!(new.contents.keys().collect::<Vec<_>>(), [&File::Prefs]);
        let found = whole::read(&new.contents, &Place::default());
        assert_eq!(found.known.settings, Settings::new());
        assert_eq!(found.known.unknown, not_said_yet());
    }
}
