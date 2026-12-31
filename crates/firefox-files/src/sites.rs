//! What websites may do: `permissions.sqlite`, `user_version` 13.
//!
//! - Only the [kinds](Permission) that Firefox's settings have a list for. `storageAccessAPI` and the table `moz_origin_interactions` say where
//!   somebody has been, so nobody gets to see them, and they stay as they are.
//! - Only what counts for good. Firefox takes away by itself what ends with a time.
//! - A permission with 0 is no nonsense: somebody has taken away one that Firefox brings. Doma has no word for that, so it is unknown.
//! - **Unknown is all of it** while a write is only half done, and while Firefox [clears "site settings" at its end](clears): then it deletes them
//!   itself, and that isn't what a person did.

use crate::prefs::Prefs;
use crate::sqlite::{self, Cell, Form, Line, Object};
use crate::{Trouble, Wish};
use doma_firefox::{Key, Known, Part, Permission, Settings, Unknown, Value, limits};

const TABLE: &str = "moz_perms";

/// As Firefox 153 to 163 make it.
pub const FORM: Form = Form {
    user_version: 13,
    cookie: 3,
    has_log: false,
    has_map: false,
    objects: &[
        Object {
            kind: "table",
            name: TABLE,
            table: TABLE,
            fields: &[],
            made_by: Some(
                "CREATE TABLE moz_perms ( id INTEGER PRIMARY KEY,origin TEXT,type TEXT,permission INTEGER,expireType INTEGER,\
                 expireTime INTEGER,modificationTime INTEGER)",
            ),
        },
        Object {
            kind: "table",
            name: "moz_hosts",
            table: "moz_hosts",
            fields: &[],
            made_by: Some(
                "CREATE TABLE moz_hosts ( id INTEGER PRIMARY KEY,host TEXT,type TEXT,permission INTEGER,expireType INTEGER,\
                 expireTime INTEGER,modificationTime INTEGER,isInBrowserElement INTEGER)",
            ),
        },
        Object {
            kind: "table",
            name: "moz_origin_interactions",
            table: "moz_origin_interactions",
            fields: &[],
            made_by: Some(
                "CREATE TABLE moz_origin_interactions ( origin TEXT PRIMARY KEY,lastInteractionTime INTEGER)",
            ),
        },
        Object {
            kind: "index",
            name: "sqlite_autoindex_moz_origin_interactions_1",
            table: "moz_origin_interactions",
            fields: &[0],
            made_by: None,
        },
    ],
};

const CLEARS: &str = "privacy.sanitize.sanitizeOnShutdown";
const CLEARS_SITES: &str = "privacy.clearOnShutdown_v2.siteSettings";

/// Whether Firefox deletes the settings of all websites each time that it ends. The last name is from before Firefox 128, which takes its value
/// over at the end.
fn clears(prefs: &Prefs) -> bool {
    let is_on = |name| prefs.get(name) == Some(&Value::Flag(true));
    is_on(CLEARS) && (is_on(CLEARS_SITES) || is_on("privacy.clearOnShutdown.siteSettings"))
}

/// Whether a change of this one decides about that. If Firefox does it from then on, all of them are unknown.
pub(crate) fn says_whether_they_are_cleared(key: &Key) -> bool {
    matches!(key, Key::Preference(name) if [CLEARS, CLEARS_SITES].contains(&name.as_str()))
}

/// All rows, if somebody can say what is in there. No file is one without a row.
fn tables(
    file: Option<&[u8]>,
    journal: Option<&[u8]>,
    prefs: &Prefs,
) -> Result<sqlite::Tables, Trouble> {
    if journal.is_some_and(|journal| !journal.is_empty()) {
        // The next start of Firefox takes back what is half done, also out of a new file.
        return Err(Trouble::Busy);
    }
    if clears(prefs) {
        return Err(Trouble::UnknownForm);
    }
    match file {
        Some(file) => sqlite::read(file, &[], &FORM),
        None => Ok(FORM.empty()),
    }
}

/// Which choice a row is about, if it is one of ours. A site with `^` in it is one in a container or a private window.
fn key((_, row): &Line) -> Option<Key> {
    let origin = row[1].text();
    let permission = Permission::from_firefox(row[2].text())?;
    let is_site = origin.starts_with("https://") || origin.starts_with("http://");
    (is_site && !origin.contains('^')).then(|| Key::Site(origin.into(), permission))
}

fn is_for_good((_, row): &Line) -> bool {
    row[4] == Cell::Number(0)
}

pub fn read(file: Option<&[u8]>, journal: Option<&[u8]>, prefs: &Prefs) -> Known {
    let Ok(tables) = tables(file, journal, prefs) else {
        return Known::unknown(Part::Sites);
    };
    let mut found = Settings::new();
    let mut unknown = Unknown::default();
    for row in tables.table(TABLE).iter().filter(|row| is_for_good(row)) {
        let Some(Key::Site(site, permission)) = key(row) else {
            continue;
        };
        // No website has such a name, and the profile takes none.
        if site.len() > limits::ADDRESS {
            continue;
        }
        let rule = permission.rule(row.1[3].number());
        let key = Key::Site(site, permission);
        match rule {
            Some(rule) => _ = found.insert(key, Value::Site(rule)),
            None => _ = unknown.keys.insert(key),
        }
    }
    let mut known = Known::of(found);
    known.unknown.add(unknown);
    if known.unknown.keys.len() > limits::ENTRIES {
        return Known::unknown(Part::Sites);
    }
    let Known { settings, unknown } = &mut known;
    settings.retain(|key, _| !unknown.has(key));
    known
}

pub fn write(
    file: Option<&[u8]>,
    journal: Option<&[u8]>,
    prefs: &Prefs,
    wish: &Wish,
) -> Result<Vec<u8>, Trouble> {
    let mut tables = tables(file, journal, prefs)?;
    for (wanted, value) in &wish.plan.changes {
        let Key::Site(site, permission) = wanted else {
            continue;
        };
        // One that ends with a time, too, or there would be two for the same thing.
        tables
            .table_mut(TABLE)?
            .retain(|row| key(row).as_ref() != Some(wanted));
        let Some(value) = value else { continue };
        let number = match value {
            Value::Site(rule) => permission.number(*rule),
            _ => None,
        };
        let row = vec![
            Cell::Null,
            Cell::Text(site.clone()),
            Cell::Text(permission.in_firefox().into()),
            Cell::Number(number.ok_or(Trouble::NotTheSame)?),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(wish.now),
        ];
        tables.add(TABLE, row)?;
    }
    sqlite::write(&tables, &FORM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::look::Plan;
    use doma_firefox::{Changes, Rule};

    fn site(site: &str, permission: Permission) -> Key {
        Key::Site(site.into(), permission)
    }

    fn row(site: &str, kind: &str, number: i64, ends: i64) -> Vec<Cell> {
        let text = |text: &str| Cell::Text(text.into());
        let [number, ends] = [number, ends].map(Cell::Number);
        let time = Cell::Number(1_798_745_434_972);
        let zero = Cell::Number(0);
        vec![Cell::Null, text(site), text(kind), number, ends, zero, time]
    }

    /// What Firefox has after some weeks.
    fn used() -> Vec<u8> {
        let mut tables = FORM.empty();
        for row in [
            row("https://meet.example", "camera", 1, 0),
            row("https://meet.example", "microphone", 1, 2),
            row("https://meet.example^userContextId=2", "camera", 1, 0),
            row("https://seen.example", "storageAccessAPI", 1, 2),
            row("https://addons.mozilla.org", "install", 0, 0),
            row("https://odd.example", "camera", 99, 0),
            row("file:///home/t/a.html", "popup", 1, 0),
            row("http://192.168.1.1:8080", "popup", 1, 0),
        ] {
            tables.add(TABLE, row).unwrap();
        }
        let visit = |site: &str| vec![Cell::Text(site.into()), Cell::Number(1_798_745_434_972_000)];
        for site in ["https://z.example", "https://seen.example"] {
            tables.add("moz_origin_interactions", visit(site)).unwrap();
        }
        tables.counter = 41;
        sqlite::write(&tables, &FORM).unwrap()
    }

    fn wish(changes: &[(Key, Option<Rule>)]) -> Wish {
        let value = |(key, rule): &(Key, Option<Rule>)| (key.clone(), rule.map(Value::Site));
        let changes: Changes = changes.iter().map(value).collect();
        Wish {
            plan: Plan {
                changes,
                ..Plan::default()
            },
            now: 7,
            ..Wish::default()
        }
    }

    #[test]
    fn only_what_somebody_has_set_for_good_counts() {
        let known = read(Some(&used()), None, &Prefs::new());
        let camera = site("https://meet.example", Permission::Camera);
        let pop_ups = site("http://192.168.1.1:8080", Permission::PopUps);
        let expected = Settings::from([
            (camera, Value::Site(Rule::Allow)),
            (pop_ups, Value::Site(Rule::Allow)),
        ]);
        assert_eq!(known.settings, expected);
        let unknown = [
            site("https://addons.mozilla.org", Permission::InstallExtensions),
            site("https://odd.example", Permission::Camera),
        ];
        assert_eq!(known.unknown.keys, unknown.into());
        assert!(known.unknown.parts.is_empty());
    }

    #[test]
    fn a_wish_changes_nothing_else() {
        let camera = site("https://meet.example", Permission::Camera);
        let microphone = site("https://meet.example", Permission::Microphone);
        let pop_ups = site("http://192.168.1.1:8080", Permission::PopUps);
        let wish = wish(&[
            (camera.clone(), Some(Rule::Block)),
            (microphone.clone(), Some(Rule::Ask)),
            (pop_ups.clone(), None),
        ]);
        let old = used();
        let new = write(Some(&old), None, &Prefs::new(), &wish).unwrap();
        let known = read(Some(&new), None, &Prefs::new());
        let expected = Settings::from([
            (camera, Value::Site(Rule::Block)),
            (microphone, Value::Site(Rule::Ask)),
        ]);
        assert_eq!(known.settings, expected);
        let [old, new] = [old, new].map(|file| sqlite::read(&file, &[], &FORM).unwrap());
        let others = |tables: &sqlite::Tables| -> Vec<Line> {
            let rows = tables.table(TABLE).iter();
            rows.filter(|(number, _)| (3..=7).contains(number))
                .cloned()
                .collect()
        };
        assert_eq!((others(&old).len(), others(&old)), (5, others(&new)));
        assert_eq!(old.tables[1..], new.tables[1..]);
        assert_eq!(new.counter, old.counter + 1);
        assert_eq!(new.table(TABLE).last().unwrap().1[6], Cell::Number(7));
    }

    #[test]
    fn a_firefox_that_was_never_open_gets_a_file_of_its_own() {
        let camera = site("https://meet.example", Permission::Camera);
        let new = write(
            None,
            None,
            &Prefs::new(),
            &wish(&[(camera.clone(), Some(Rule::Allow))]),
        );
        let known = read(Some(&new.unwrap()), Some(b""), &Prefs::new());
        assert_eq!(known.settings, [(camera, Value::Site(Rule::Allow))].into());
        assert_eq!(read(None, None, &Prefs::new()), Known::default());
    }

    #[test]
    fn what_firefox_deletes_itself_says_nothing_about_a_person() {
        let on = |names: &[&str]| -> Prefs {
            let line = |name: &&str| (name.to_string(), Value::Flag(true));
            names.iter().map(line).collect()
        };
        let both = [
            "privacy.sanitize.sanitizeOnShutdown",
            "privacy.clearOnShutdown_v2.siteSettings",
        ];
        let nobody_knows = Known::unknown(Part::Sites);
        assert_eq!(read(Some(&used()), None, &on(&both)), nobody_knows);
        assert_eq!(read(None, None, &on(&both)), nobody_knows);
        let wish = wish(&[]);
        assert!(write(Some(&used()), None, &on(&both), &wish).is_err());
        // One of them alone deletes nothing.
        for one in both {
            assert_eq!(read(Some(&used()), None, &on(&[one])).settings.len(), 2);
        }
        // A write that was cut off.
        assert_eq!(read(Some(&used()), Some(b"\xd9"), &on(&[])), nobody_knows);
        let half = write(Some(&used()), Some(b"\xd9"), &on(&[]), &wish);
        assert_eq!(half, Err(Trouble::Busy));
        // Neither an empty file nor another one is a Firefox without a site.
        assert_eq!(read(Some(b""), None, &on(&[])), nobody_knows);
    }
}
