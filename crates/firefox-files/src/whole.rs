//! All parts together: from the files of a profile to what somebody has chosen, and back. Whatever is written is read again, and has to say what
//! was wanted, before anybody puts it into Firefox.

use crate::extensions::Stored;
use crate::prefs::Prefs;
use crate::search::Away;
use crate::{
    Contents, File, Found, Lines, Place, Prepared, Trouble, Wish, Written, bookmarks_html,
    containers, extensions, handlers, menu_bar, prefs, search, sites, toolbar, zoom,
};
use doma_firefox::look::{Facts, Plan};
use doma_firefox::{ExtensionKind, Key, Known, Part, Row, Settings, Value, changes, list, tidy};
use std::collections::BTreeSet;

fn bytes(contents: &Contents, file: File) -> Option<&[u8]> {
    contents.get(&file).map(Vec::as_slice)
}

fn stored(contents: &Contents) -> Stored<'_> {
    Stored {
        list: bytes(contents, File::Extensions),
        preferences: bytes(contents, File::ExtensionPreferences),
        settings: bytes(contents, File::ExtensionSettings),
    }
}

/// `F`: everything but the bookmarks. `contents` are the [files that are there](File::SETTINGS).
pub fn read(contents: &Contents, place: &Place) -> Found {
    let of = |file| bytes(contents, file);
    let mut found = Found {
        last_version: of(File::Compatibility).and_then(last_version),
        ..Found::default()
    };
    let known = &mut found.known;
    let lines = prefs::parse(of(File::Prefs));
    // A person writes this one, and can leave it empty.
    let user = match of(File::User) {
        None | Some(b"") => Ok(Prefs::new()),
        user => prefs::parse(user),
    };
    let lines = match (lines, user) {
        (Ok(lines), Ok(user)) => {
            known.add(prefs::read(&lines, &user, place));
            known.add(toolbar::read(&lines));
            lines
        }
        // Without its lines, nobody knows what an extension controls and whether websites are cleared.
        _ => {
            for part in Part::SETTINGS {
                known.add(Known::unknown(part));
            }
            return found;
        }
    };
    let mut own = extensions::read(stored(contents), &lines);
    let engines = search::read(of(File::Search));
    if let Some(id) = engines.extension {
        own.controlled.entry(Key::DefaultEngine).or_insert(id);
    }
    let containers = containers::read(of(File::Containers));
    known.add(own.known);
    known.add(engines.known);
    known.add(containers.known);
    known.add(handlers::read(of(File::Handlers)));
    known.add(menu_bar::read(of(File::MenuBar)));
    known.add(sites::read(of(File::Sites), of(File::SitesJournal), &lines));
    known.add(zoom::read(of(File::Zoom), of(File::ZoomLog)));
    known.unknown.keys.extend(own.controlled.keys().cloned());
    known
        .settings
        .retain(|key, _| !own.controlled.contains_key(key));
    tidy(&mut known.settings);
    let migration = match lines.get("browser.migration.version") {
        Some(Value::Number(version)) => Some(*version),
        _ => None,
    };
    found.import_waits =
        lines.get("browser.places.importBookmarksHTML") == Some(&Value::Flag(true));
    found.facts = Facts {
        migration,
        last_container: containers.last,
        arriving: own.arriving,
        engines: engines.engines,
        controlled: own.controlled,
        sync: prefs::sync(&lines),
    };
    found
}

/// New files for the wishes, and everything that can't be done here. Only what is different comes back. The caller holds Firefox's lock before it
/// puts them there, and looks once more whether the old ones are still the same.
pub fn prepare(contents: &Contents, wish: &Wish) -> Result<Prepared, Trouble> {
    let before = read(contents, &wish.place);
    let mut wish = wish.clone();
    let mut left = BTreeSet::new();
    // A wish that didn't work goes, and all others get a second chance.
    for _ in 0..2 {
        let mut new = write(contents, &wish)?;
        left.append(&mut new.left);
        let mut later = contents.clone();
        later.extend(new.contents.clone());
        let after = read(&later, &wish.place);
        let plan = &mut wish.plan;
        let wrong: Vec<Key> = plan
            .changes
            .iter()
            .filter(|(key, _)| !left.contains(key))
            .filter(|(key, value)| !is_there(&after, key, value.as_ref(), &plan.park))
            .map(|(key, _)| key.clone())
            .collect();
        if wrong.is_empty() {
            if touches_others(&before, &after, plan) {
                return Err(Trouble::NotTheSame);
            }
            new.left = left;
            return Ok(new);
        }
        for key in wrong {
            plan.changes.remove(&key);
            if let Key::Extension(id) = &key {
                plan.park.remove(id);
            }
            // What it has now is what it keeps.
            match before.known.settings.get(&key) {
                Some(value) => _ = plan.whole.insert(key.clone(), value.clone()),
                None => _ = plan.whole.remove(&key),
            }
            left.insert(key);
        }
    }
    Err(Trouble::NotTheSame)
}

/// Whether Firefox would have what was wanted.
fn is_there(after: &Found, key: &Key, wanted: Option<&Value>, park: &BTreeSet<String>) -> bool {
    let has = after.known.settings.get(key);
    match (key, wanted) {
        // Firefox takes it in at its next start.
        (Key::Extension(id), Some(_)) if after.facts.arriving.contains(id) => return true,
        (Key::Theme, Some(Value::Text(id))) if after.facts.arriving.contains(id) => return true,
        (Key::Extension(id), None) if park.contains(id) => {
            return matches!(has, Some(Value::Extension(one)) if is_off(one));
        }
        // Firefox would still install it.
        (Key::Extension(id), None) if after.facts.arriving.contains(id) => return false,
        // Firefox has no place for it while the tabs are at the side. It comes with the switch.
        (Key::Toolbar(Row::NavBar), _) => {
            let side = Key::preference(list::VERTICAL_TABS);
            if after.known.settings.get(&side) == Some(&Value::Flag(true)) {
                return true;
            }
        }
        _ => {}
    }
    // It says something about a row that isn't in these settings.
    if key.is_aside() {
        return true;
    }
    if after.known.unknown.has(key) {
        return false;
    }
    match (has, wanted) {
        // Each Firefox has engines and containers of its own, and lacks some of the others. What both have is in this order.
        (has, Some(Value::List(order))) if *key == Key::EngineOrder => {
            let is_here = |id: &&String| {
                let own = Key::Engine(id.to_string());
                after.facts.engines.contains(*id) || after.known.settings.contains_key(&own)
            };
            let order = order.iter().filter(is_here).cloned().collect();
            has == Some(&Value::List(order))
        }
        (Some(Value::Numbers(has)), Some(Value::Numbers(order))) => {
            let both = has.iter().filter(|number| order.contains(number));
            both.eq(order)
        }
        (None, None) => true,
        (Some(has), Some(wanted)) => has.is_like(wanted),
        _ => false,
    }
}

/// A theme that isn't the one that is on is off, and nothing says so.
fn is_off(one: &doma_firefox::Extension) -> bool {
    !one.enabled || one.kind == ExtensionKind::Theme
}

/// Whether something is another one that nobody has asked for, or whether nobody can say it any more. The second one is a file that we have
/// damaged.
fn touches_others(before: &Found, after: &Found, plan: &Plan) -> bool {
    let wanted = &plan.changes;
    let changes_one = |is_one: fn(&Key) -> bool| wanted.keys().any(is_one);
    // Firefox deletes them at its end from now on.
    let clears_sites = changes_one(sites::says_whether_they_are_cleared);
    let (was, is) = (&before.known.unknown, &after.known.unknown);
    let mut lost = is.parts.difference(&was.parts);
    if lost.any(|part| *part != Part::Sites || !clears_sites) {
        return true;
    }
    let known = |settings: &Settings| -> Settings {
        let known = settings.iter().filter(|(key, _)| !was.has(key));
        known
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    let others = changes(
        &known(&before.known.settings),
        &known(&after.known.settings),
    );
    others.keys().any(|key| {
        // An order changes with what is in it, and the rows of buttons with the place of the tabs.
        let follows = match key {
            Key::Extension(id) => plan.park.contains(id),
            Key::EngineOrder => changes_one(|key| matches!(key, Key::Engine(_))),
            Key::ContainerOrder => changes_one(|key| matches!(key, Key::Container(_))),
            Key::Toolbar(_) => wanted.contains_key(&Key::preference(list::VERTICAL_TABS)),
            Key::Site(..) => clears_sites,
            key => key.is_aside(),
        };
        // An extension that is on again has its say.
        let is_controlled = after.facts.controlled.contains_key(key);
        !follows && !is_controlled && !wanted.contains_key(key)
    })
}

/// Each part by its own writer. One that can't be written doesn't stop the others.
fn write(contents: &Contents, wish: &Wish) -> Result<Prepared, Trouble> {
    let of = |file| bytes(contents, file);
    let plan = &wish.plan;
    let lines = prefs::parse(of(File::Prefs))?;
    let mut new = Prepared::default();
    let mut more: Lines = Lines::new();
    let is_wanted = |parts: &[Part]| plan.changes.keys().any(|key| parts.contains(&key.part()));
    let mut take =
        |new: &mut Prepared, parts: &[Part], written: Result<Written, Trouble>| match written {
            Ok(written) => {
                new.contents.extend(written.contents);
                new.forgets_extensions |= written.forgets_extensions;
                new.gone.extend(written.gone);
                more.extend(written.lines);
            }
            Err(_) => {
                let keys = plan.changes.keys();
                let keys = keys.filter(|key| parts.contains(&key.part()));
                new.left.extend(keys.cloned());
            }
        };
    let file = |file: File, written: Result<Vec<u8>, Trouble>| {
        written.map(|bytes| Written {
            contents: Contents::from([(file, bytes)]),
            ..Written::default()
        })
    };
    let only = |lines: Lines| Written {
        lines,
        ..Written::default()
    };
    if is_wanted(&[Part::Preferences]) {
        take(&mut new, &[], Ok(only(prefs::lines(wish))));
    }
    let side = Key::preference(list::VERTICAL_TABS);
    let mut turned = wish.clone();
    let mut away = Away::default();
    if is_wanted(&[Part::Extensions, Part::Theme]) || !plan.park.is_empty() {
        let written = extensions::write(stored(contents), &lines, wish);
        if let Ok(written) = &written {
            away = extensions::away(stored(contents), plan);
            // An extension can put the tabs to the side, too, and gives that back here.
            if let Some(line) = written.lines.get(list::VERTICAL_TABS) {
                turned.plan.changes.insert(side.clone(), line.clone());
            }
        }
        take(&mut new, &[Part::Extensions, Part::Theme], written);
    }
    let mut is_stuck = false;
    if is_wanted(&[Part::Toolbar]) || turned.plan.changes.contains_key(&side) {
        let rows = toolbar::lines(&lines, &turned);
        // The switch alone would leave the buttons in the wrong rows.
        is_stuck = rows.is_err() && turned.plan.changes.contains_key(&side);
        take(&mut new, &[Part::Toolbar], rows.map(only));
    }
    if is_wanted(&[Part::Search]) || !away.extensions.is_empty() {
        let written = search::write(of(File::Search), wish, &away).map(|written| {
            new.left.extend(written.left);
            let file = written.file.map(|bytes| (File::Search, bytes));
            Written {
                contents: file.into_iter().collect(),
                ..Written::default()
            }
        });
        take(&mut new, &[Part::Search], written);
    }
    if is_wanted(&[Part::Containers]) {
        let written = containers::write(of(File::Containers), wish);
        take(
            &mut new,
            &[Part::Containers],
            file(File::Containers, written),
        );
    }
    if is_wanted(&[Part::Kinds]) {
        take(
            &mut new,
            &[Part::Kinds],
            handlers::write(of(File::Handlers), &lines, wish),
        );
    }
    if is_wanted(&[Part::MenuBar]) {
        take(
            &mut new,
            &[Part::MenuBar],
            menu_bar::write(of(File::MenuBar), &lines, wish),
        );
    }
    if is_wanted(&[Part::Sites]) {
        let written = sites::write(of(File::Sites), of(File::SitesJournal), &lines, wish);
        take(&mut new, &[Part::Sites], file(File::Sites, written));
    }
    if is_wanted(&[Part::Zoom]) {
        let written = zoom::write(of(File::Zoom), of(File::ZoomLog), wish);
        take(&mut new, &[Part::Zoom], file(File::Zoom, written));
    }
    if let Some(tree) = &plan.bookmarks {
        let written = Written {
            contents: Contents::from([(File::Import, bookmarks_html::write(tree))]),
            lines: bookmarks_html::lines(&wish.place, true),
            ..Written::default()
        };
        take(&mut new, &[], Ok(written));
    } else if plan.ends_import {
        take(
            &mut new,
            &[],
            Ok(only(bookmarks_html::lines(&wish.place, false))),
        );
    }
    if is_stuck {
        more.remove(list::VERTICAL_TABS);
        new.left.insert(side);
    }
    if !more.is_empty() {
        let written = prefs::write(of(File::Prefs), &more)?;
        new.contents.insert(File::Prefs, written);
    }
    new.contents
        .retain(|file, bytes| contents.get(file) != Some(bytes));
    Ok(new)
}

/// `LastVersion` in `compatibility.ini`: which Firefox was open last.
fn last_version(file: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(file).ok()?;
    let mut versions = text
        .lines()
        .filter_map(|line| line.strip_prefix("LastVersion="));
    let version = versions.next()?.trim();
    let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"._/-".contains(&c);
    let is_one = (1..=100).contains(&version.len()) && version.bytes().all(is_fine);
    is_one.then(|| version.into())
}

/// Whether Firefox has written everything before it ended: `sessionCheckpoints.json`. After a crash or a signal it hasn't, and then its other threads
/// may still write for a moment although the lock is free.
pub fn ended_in_order(file: &[u8]) -> bool {
    let steps: Option<serde_json::Value> = serde_json::from_slice(file).ok();
    let last = steps
        .as_ref()
        .and_then(|steps| steps.get("profile-before-change"));
    last.and_then(serde_json::Value::as_bool) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::Extension;

    #[test]
    fn the_last_firefox_says_its_version() {
        let file = b"[Compatibility]\nLastVersion=162.0.2_20261218144139/20261218144139\nLastOSABI=Linux\n";
        let version = last_version(file);
        assert_eq!(
            version.as_deref(),
            Some("162.0.2_20261218144139/20261218144139")
        );
        assert_eq!(last_version(b"LastVersion=\x1b[31m"), None);
        assert_eq!(last_version(b"\xff"), None);
    }

    #[test]
    fn an_end_is_in_order_only_if_firefox_says_so() {
        assert!(ended_in_order(
            b"{\"profile-after-change\":true,\"profile-before-change\":true}"
        ));
        for other in [
            "{\"profile-after-change\":true}",
            "{\"profile-before-change\":1}",
            "",
            "[",
        ] {
            assert!(!ended_in_order(other.as_bytes()), "{other}");
        }
    }

    #[test]
    fn a_wish_is_there_if_firefox_would_have_it() {
        let key = Key::Extension("a@b".into());
        let one = |enabled| {
            Value::Extension(Extension {
                name: "A".into(),
                enabled,
                ..Extension::default()
            })
        };
        let mut after = Found::default();
        let nobody = BTreeSet::new();
        let parked = BTreeSet::from([String::from("a@b")]);
        assert!(!is_there(&after, &key, Some(&one(true)), &nobody));
        assert!(is_there(&after, &key, None, &nobody));
        after.facts.arriving.insert("a@b".into());
        assert!(is_there(&after, &key, Some(&one(true)), &nobody));
        assert!(!is_there(&after, &key, None, &nobody), "it still comes");
        after.facts.arriving.clear();
        after.known.settings.insert(key.clone(), one(false));
        assert!(is_there(&after, &key, None, &parked) && !is_there(&after, &key, None, &nobody));
        after.known.settings.insert(key.clone(), one(true));
        assert!(!is_there(&after, &key, None, &parked), "it still runs");
        after.known.add(Known::unknown(Part::Extensions));
        assert!(
            !is_there(&after, &key, Some(&one(true)), &nobody),
            "nobody can say"
        );
    }

    #[test]
    fn nothing_else_may_change() {
        let zoom = |zoom| Settings::from([(Key::Zoom, Value::Number(zoom))]);
        let with = |settings| Found {
            known: Known {
                settings,
                ..Known::default()
            },
            ..Found::default()
        };
        let (before, after) = (with(zoom(125)), with(zoom(133)));
        let nothing = Plan::default();
        assert!(touches_others(&before, &after, &nothing));
        let wanted = Plan {
            changes: [(Key::Zoom, Some(Value::Number(133)))].into(),
            ..Plan::default()
        };
        assert!(!touches_others(&before, &after, &wanted));
        assert!(!touches_others(&before, &before, &nothing));
    }

    /// Then our own file is damaged, and the look after it would find nothing of what was there.
    #[test]
    fn what_was_known_stays_known() {
        let of = |part: Option<Part>, key: Option<Key>, zoom: Option<i64>| {
            let mut found = Found::default();
            found.known.unknown.parts.extend(part);
            found.known.unknown.keys.extend(key);
            let zoom = zoom.map(|zoom| (Key::Zoom, Value::Number(zoom)));
            found.known.settings.extend(zoom);
            found
        };
        let before = of(None, None, Some(125));
        let nothing = Plan::default();
        assert!(touches_others(
            &before,
            &of(Some(Part::Search), None, Some(125)),
            &nothing
        ));
        let lost = of(None, Some(Key::Zoom), None);
        assert!(touches_others(&before, &lost, &nothing));
        assert!(!touches_others(&lost, &lost, &nothing));
        // Clearing them at the end is a choice, and then nobody can say what websites may do.
        let cleared = of(Some(Part::Sites), None, Some(125));
        assert!(touches_others(&before, &cleared, &nothing));
        let clears = Plan {
            changes: [(
                Key::preference("privacy.clearOnShutdown_v2.siteSettings"),
                None,
            )]
            .into(),
            ..Plan::default()
        };
        assert!(!touches_others(&before, &cleared, &clears));
    }
}
