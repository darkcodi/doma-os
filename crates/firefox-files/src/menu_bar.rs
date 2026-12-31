//! Whether the menu bar shows: `xulstore.json`. The file has no number for its form.
//!
//! - `autohide` of `toolbar-menubar` is empty while the bar is hidden. A text that begins with `-moz-missing` means that it shows. So does no
//!   entry at all, **because Doma shows it from the start** (`DisplayMenuBar` in `nix/modules/firefox.nix`).
//! - Firefox does what that policy says once for each profile, also in a new one in which we have hidden the bar. A line in `prefs.js` says that it
//!   has done so.

use crate::prefs::Prefs;
use crate::{Contents, File, Lines, Trouble, Wish, Written, json};
use doma_firefox::{Key, Known, Part, Settings, Value};
use serde_json::{Value as Json, json};

const WINDOW: &str = "chrome://browser/content/browser.xhtml";
const BAR: &str = "toolbar-menubar";
const SHOWS: &str = "-moz-missing\n";
/// What the policy has done last: whether it has hidden the bar.
const DONE: &str = "browser.policies.runOncePerModification.displayMenuBar";

pub fn read(file: Option<&[u8]>) -> Known {
    let Some(file) = file else {
        return Known::default();
    };
    let Ok(json) = json::read(file) else {
        return Known::unknown(Part::MenuBar);
    };
    match json.pointer(&format!("/{}/{BAR}/autohide", WINDOW.replace('/', "~1"))) {
        None => Known::default(),
        Some(Json::String(text)) => {
            let shows = text.starts_with(SHOWS.trim_end());
            Known::of(Settings::from([(Key::MenuBar, Value::Flag(shows))]))
        }
        Some(_) => Known::unknown(Part::MenuBar),
    }
}

pub fn write(file: Option<&[u8]>, prefs: &Prefs, wish: &Wish) -> Result<Written, Trouble> {
    let mut json = file.map_or_else(|| Ok(json!({})), json::read)?;
    let mut lines = Lines::new();
    if let Some(value) = wish.plan.changes.get(&Key::MenuBar) {
        let shows = *value != Some(Value::Flag(false));
        let window = json::inside(&mut json, WINDOW)?;
        let bar = window.entry(BAR).or_insert_with(|| json!({}));
        let autohide = if shows { SHOWS } else { "" };
        json::object(bar)?.insert("autohide".into(), autohide.into());
        if !prefs.contains_key(DONE) {
            lines.insert(DONE.into(), Some(Value::Text("false".into())));
        }
    }
    Ok(Written {
        contents: Contents::from([(File::MenuBar, json::write(&json))]),
        lines,
        ..Written::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::Changes;
    use doma_firefox::look::Plan;

    fn wish(value: Option<Value>) -> Wish {
        Wish {
            plan: Plan {
                changes: Changes::from([(Key::MenuBar, value)]),
                ..Plan::default()
            },
            ..Wish::default()
        }
    }

    #[test]
    fn hidden_and_shown_again() {
        let hidden = Known::of(Settings::from([(Key::MenuBar, Value::Flag(false))]));
        assert_eq!(read(None), Known::default());
        let file = json!({WINDOW: {"sidebar-title": {"value": SHOWS}, BAR: {"autohide": SHOWS}}, "later": 1});
        for file in [None, Some(json::write(&file))] {
            assert_eq!(read(file.as_deref()), Known::default());
            let new = write(
                file.as_deref(),
                &Prefs::new(),
                &wish(Some(Value::Flag(false))),
            );
            let new = new.unwrap();
            assert_eq!(new.lines[DONE], Some(Value::Text("false".into())));
            let new = &new.contents[&File::MenuBar];
            assert_eq!(read(Some(new)), hidden);
            let done = Prefs::from([(DONE.into(), Value::Text("true".into()))]);
            let back = write(Some(new), &done, &wish(None)).unwrap();
            assert_eq!(back.lines, Lines::new());
            let back = &back.contents[&File::MenuBar];
            assert_eq!(read(Some(back)), Known::default());
            if let Some(file) = file {
                assert_eq!(back, &file, "something else has changed");
            }
        }
    }

    #[test]
    fn what_nobody_knows_is_unknown() {
        let strange = json::write(&json!({WINDOW: {BAR: {"autohide": true}}}));
        for file in [b"".as_slice(), b"[]", &strange] {
            assert_eq!(read(Some(file)), Known::unknown(Part::MenuBar));
        }
        let strange = json::write(&json!({WINDOW: []}));
        assert!(write(Some(&strange), &Prefs::new(), &wish(None)).is_err());
        let file = json::write(&json!({WINDOW: {BAR: {"autohide": ""}}}));
        for at in 0..file.len() {
            for byte in 0..=255 {
                let mut changed = file.clone();
                changed[at] = byte;
                let _ = read(Some(&changed));
                let _ = write(Some(&changed), &Prefs::new(), &wish(None));
            }
        }
    }
}
