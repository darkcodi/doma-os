//! The default zoom: one row of `content-prefs.sqlite`, `user_version` 6. **The rows of single websites say where somebody has been,** so nobody
//! gets to see them, and they stay as they are.
//!
//! Firefox leaves the newest changes in the `-wal` if the session ends it. For reading that is no difference. A new file is only made if nothing is in
//! there, because a `-wal` that stays behind wins over it.

use crate::sqlite::{self, Cell, Form, Object, Tables};
use crate::{Trouble, Wish};
use doma_firefox::{Key, Known, Part, Settings, Value};

const SETTING: &str = "browser.content.full-zoom";

/// As Firefox 162 and 163 make it. ESR 153 has it without a `-wal`, so there it is unknown.
pub const FORM: Form = Form {
    user_version: 6,
    cookie: 6,
    has_log: true,
    has_map: true,
    objects: &[
        Object {
            kind: "table",
            name: "groups",
            table: "groups",
            fields: &[],
            made_by: Some(
                "CREATE TABLE groups (id           INTEGER PRIMARY KEY,                    name         TEXT NOT NULL)",
            ),
        },
        Object {
            kind: "table",
            name: "settings",
            table: "settings",
            fields: &[],
            made_by: Some(
                "CREATE TABLE settings (id           INTEGER PRIMARY KEY,                    name         TEXT NOT NULL)",
            ),
        },
        Object {
            kind: "table",
            name: "prefs",
            table: "prefs",
            fields: &[],
            made_by: Some(
                "CREATE TABLE prefs (id           INTEGER PRIMARY KEY,                    \
                 groupID      INTEGER REFERENCES groups(id),                    \
                 settingID    INTEGER NOT NULL REFERENCES settings(id),                    \
                 value        BLOB,                    \
                 timestamp    INTEGER NOT NULL DEFAULT 0)",
            ),
        },
        Object {
            kind: "index",
            name: "groups_idx",
            table: "groups",
            fields: &[1],
            made_by: Some("CREATE INDEX groups_idx ON groups(name)"),
        },
        Object {
            kind: "index",
            name: "settings_idx",
            table: "settings",
            fields: &[1],
            made_by: Some("CREATE INDEX settings_idx ON settings(name)"),
        },
        Object {
            kind: "index",
            name: "prefs_idx",
            table: "prefs",
            fields: &[4, 1, 2],
            made_by: Some("CREATE INDEX prefs_idx ON prefs(timestamp, groupID, settingID)"),
        },
    ],
};

/// The number that Firefox has given to the zoom.
fn setting(tables: &Tables) -> Option<i64> {
    let mut settings = tables.table("settings").iter();
    let zoom = settings.find(|(_, row)| row[1].text() == SETTING);
    zoom.map(|(number, _)| *number)
}

/// Whether a row of `prefs` is about all pages and not about one website.
fn is_default(row: &[Cell], setting: i64) -> bool {
    row[1] == Cell::Null && row[2] == Cell::Number(setting)
}

pub fn read(file: Option<&[u8]>, log: Option<&[u8]>) -> Known {
    let log = log.unwrap_or_default();
    let tables = match file {
        Some(file) => sqlite::read(file, log, &FORM),
        None if log.is_empty() => return Known::default(),
        None => Err(Trouble::Damaged),
    };
    let Ok(tables) = tables else {
        return Known::unknown(Part::Zoom);
    };
    let rows = tables.table("prefs").iter().rev();
    let zoom = setting(&tables).and_then(|setting| {
        let mut rows = rows.filter(|(_, row)| is_default(row, setting));
        rows.next().map(|(_, row)| &row[3])
    });
    // In percent, because Firefox shows it like that. It has 1.25 or, after some ways through its own code, 1.2499.
    let percent = match zoom {
        None => return Known::default(),
        Some(Cell::Number(zoom)) => zoom.saturating_mul(100),
        Some(Cell::Real(zoom)) => (zoom * 100.0).round() as i64,
        Some(_) => return Known::unknown(Part::Zoom),
    };
    Known::of(Settings::from([(Key::Zoom, Value::Number(percent))]))
}

pub fn write(file: Option<&[u8]>, log: Option<&[u8]>, wish: &Wish) -> Result<Vec<u8>, Trouble> {
    if log.is_some_and(|log| !log.is_empty()) {
        return Err(Trouble::Busy);
    }
    let mut tables = match file {
        Some(file) => sqlite::read(file, &[], &FORM)?,
        None => FORM.empty(),
    };
    if let Some(wanted) = wish.plan.changes.get(&Key::Zoom) {
        let setting = match setting(&tables) {
            Some(setting) => setting,
            None => tables.add("settings", vec![Cell::Null, Cell::Text(SETTING.into())])?,
        };
        let rows = tables.table_mut("prefs")?;
        rows.retain(|(_, row)| !is_default(row, setting));
        let zoom = match wanted {
            None => None,
            Some(Value::Number(percent)) if percent % 100 == 0 => Some(Cell::Number(percent / 100)),
            Some(Value::Number(percent)) => Some(Cell::Real(*percent as f64 / 100.0)),
            Some(_) => return Err(Trouble::NotTheSame),
        };
        if let Some(zoom) = zoom {
            // Seconds, unlike everywhere else.
            let time = Cell::Number(wish.now / 1000);
            let row = vec![Cell::Null, Cell::Null, Cell::Number(setting), zoom, time];
            tables.add("prefs", row)?;
        }
    }
    sqlite::write(&tables, &FORM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::look::Plan;

    fn wish(percent: Option<i64>) -> Wish {
        Wish {
            plan: Plan {
                changes: [(Key::Zoom, percent.map(Value::Number))].into(),
                ..Plan::default()
            },
            now: 1_798_745_434_972,
            ..Wish::default()
        }
    }

    fn has(file: &[u8]) -> Option<i64> {
        let known = read(Some(file), None);
        assert_eq!(known.unknown, Default::default());
        known.settings.get(&Key::Zoom).map(|value| match value {
            Value::Number(percent) => *percent,
            other => panic!("{other:?}"),
        })
    }

    #[test]
    fn each_zoom_that_firefox_offers_comes_back() {
        let mut file = write(None, None, &wish(None)).unwrap();
        assert_eq!(has(&file), None);
        for percent in [
            30, 50, 67, 80, 90, 110, 120, 133, 150, 170, 200, 240, 300, 400, 500,
        ] {
            file = write(Some(&file), Some(b""), &wish(Some(percent))).unwrap();
            assert_eq!(has(&file), Some(percent));
        }
        let tables = sqlite::read(&file, &[], &FORM).unwrap();
        assert_eq!(tables.table("prefs").len(), 1, "the old ones are gone");
        assert_eq!(tables.table("prefs")[0].1[4], Cell::Number(1_798_745_434));
        file = write(Some(&file), None, &wish(None)).unwrap();
        assert_eq!(has(&file), None);
    }

    /// A Firefox in which somebody has made one website larger.
    fn used(zoom: Option<Cell>) -> Tables {
        let mut tables = FORM.empty();
        let text = |text: &str| vec![Cell::Null, Cell::Text(text.into())];
        let group = tables.add("groups", text("bank.example")).unwrap();
        tables.add("settings", text("spellcheck.lang")).unwrap();
        let setting = tables.add("settings", text(SETTING)).unwrap();
        let time = Cell::Real(1_798_745_434.972);
        let mut row = |group, zoom| {
            let row = vec![Cell::Null, group, Cell::Number(setting), zoom, time.clone()];
            tables.add("prefs", row).unwrap()
        };
        row(Cell::Number(group), Cell::Real(1.7));
        if let Some(zoom) = zoom {
            row(Cell::Null, zoom);
        }
        tables
    }

    #[test]
    fn a_website_has_its_own_and_keeps_it() {
        let old = used(None);
        let file = sqlite::write(&old, &FORM).unwrap();
        assert_eq!(has(&file), None);
        let new = write(Some(&file), None, &wish(Some(125))).unwrap();
        assert_eq!(has(&new), Some(125));
        let mut new = sqlite::read(&new, &[], &FORM).unwrap();
        assert_eq!(
            new.table_mut("prefs").unwrap().pop().unwrap().1[3],
            Cell::Real(1.25)
        );
        assert_eq!(new.tables, old.tables);
    }

    #[test]
    fn a_strange_zoom_is_nobodys_choice() {
        let of = |zoom| {
            let file = sqlite::write(&used(Some(zoom)), &FORM).unwrap();
            read(Some(&file), None)
        };
        let is_unknown = |known: Known| known.unknown.has(&Key::Zoom) && known.settings.is_empty();
        assert_eq!(
            of(Cell::Real(1.329_999_9)).settings[&Key::Zoom],
            Value::Number(133)
        );
        assert_eq!(of(Cell::Number(1)), Known::default());
        for zoom in [
            Cell::Number(i64::MAX),
            Cell::Real(f64::INFINITY),
            Cell::Real(-1.0),
            Cell::Text("1.25".into()),
            Cell::Null,
        ] {
            assert!(is_unknown(of(zoom.clone())), "{zoom:?}");
        }
        assert!(is_unknown(read(Some(b""), None)));
        assert!(is_unknown(read(None, Some(b"x"))));
    }

    #[test]
    fn nothing_is_written_beside_a_log() {
        let file = write(None, None, &wish(Some(125))).unwrap();
        let written = write(Some(&file), Some(b"x"), &wish(Some(133)));
        assert_eq!(written, Err(Trouble::Busy));
    }
}
