//! Dotted keys on the command line, and the values that go with them.

use crate::error::{Error, Result};
use crate::paths;
use doma_profile::{
    Change, Computers, Entry, Format, Kind, Schema, Setup, Shortcut, canonical_keys,
};
use serde_json::Value;

/// The setting a key belongs to, and what is left of the key: `software.apps.blender` is `blender` in `software.apps`.
fn setting(key: &str) -> Option<(&'static Entry, Option<&str>)> {
    let entries = &Schema::current().profile;
    entries.iter().find_map(|entry| {
        let rest = key.strip_prefix(entry.key.as_str())?;
        match rest.strip_prefix('.') {
            Some(inside) if !inside.is_empty() => Some((entry, Some(inside))),
            _ => rest.is_empty().then_some((entry, None)),
        }
    })
}

/// `get`: the value of a key in a setup. Null for a setting that nobody has set.
pub fn value(setup: &Setup, key: &str) -> Result<Value> {
    let whole = serde_json::to_value(setup).map_err(|e| Error::failed(e.to_string()))?;
    let at = |key: &str| {
        let mut parts = key.split('.');
        parts.try_fold(&whole, |value, part| value.get(part))
    };
    let Some((entry, inside)) = setting(key) else {
        // A whole section, such as `night-light`.
        if let Some(section) = at(key).filter(|value| value.is_object()) {
            return Ok(section.clone());
        }
        let known = Schema::current().profile.iter().map(|e| e.key.as_str());
        return Err(Error::not_found(format!(
            "There is no setting \"{key}\".{}",
            did_you_mean(key, known)
        )));
    };
    let value = at(&entry.key).cloned().unwrap_or_default();
    let Some(inside) = inside else {
        return Ok(value);
    };
    let missing = || Error::not_found(format!("There is no \"{inside}\" in {}.", entry.key));
    match (&entry.value, &value) {
        (Kind::List { identity, .. }, Value::Array(items)) => {
            let wanted = canonical(entry, inside);
            let named = |item: &Value| match identity {
                Some(field) => item.get(field).cloned().unwrap_or_default(),
                None => item.clone(),
            };
            let same = |item: &&Value| {
                let name = match named(item) {
                    Value::String(text) => text,
                    other => other.to_string(),
                };
                name == wanted
            };
            items.iter().find(same).cloned().ok_or_else(missing)
        }
        (Kind::Map { .. }, Value::Object(items)) => items
            .get(&canonical(entry, inside))
            .cloned()
            .ok_or_else(missing),
        // `appearance.wallpaper.fit`, where there may be no wallpaper.
        (Kind::Table { fields, .. }, _) if fields.iter().any(|f| f.key == inside) => {
            Ok(value.get(inside).cloned().unwrap_or_default())
        }
        _ => Err(missing()),
    }
}

/// How an item is called in a checked setup: `Super+B` for `super + b`, `~/test.txt` for what the shell made of it.
fn canonical(entry: &Entry, name: &str) -> String {
    match item_format(entry) {
        Some(Format::Keys) => canonical_keys(name).unwrap_or_else(|_| name.to_owned()),
        Some(Format::Folder | Format::RegularFile | Format::HomePath) => {
            paths::in_home(name).unwrap_or_else(|_| name.to_owned())
        }
        _ => name.to_owned(),
    }
}

/// What the name of an item in a list looks like.
fn item_format(entry: &Entry) -> Option<Format> {
    let of_text = |kind: &Kind| match kind {
        Kind::Text { format } => Some(*format),
        _ => None,
    };
    match &entry.value {
        Kind::Map { keys, .. } => Some(*keys),
        Kind::List { of, identity, .. } => match (&**of, identity) {
            (Kind::Table { fields, .. }, Some(name)) => {
                let field = fields.iter().find(|field| field.key == *name)?;
                of_text(&field.value)
            }
            (item, _) => of_text(item),
        },
        _ => None,
    }
}

/// `VALUE` is TOML if it can be read as that, and text otherwise. Where a setting is text, nothing but quotes makes a
/// difference, so `1.0` stays a release and `21:00` a time.
pub fn parse(kind: Option<&Kind>, text: &str) -> Value {
    let toml = toml::from_str::<toml::Table>(&format!("value = {text}"))
        .ok()
        // A line break could add settings of its own.
        .filter(|table| table.len() == 1)
        .and_then(|mut table| table.remove("value"));
    let is_text = matches!(kind, Some(Kind::Text { .. } | Kind::Choice { .. }));
    match toml {
        Some(toml::Value::String(inside)) => inside.into(),
        Some(value) if !is_text => as_json(value),
        _ => text.into(),
    }
}

fn as_json(value: toml::Value) -> Value {
    match value {
        toml::Value::Datetime(time) => time.to_string().into(),
        toml::Value::Array(items) => items.into_iter().map(as_json).collect(),
        toml::Value::Table(fields) => {
            let fields = fields.into_iter().map(|(key, value)| (key, as_json(value)));
            Value::Object(fields.collect())
        }
        other => serde_json::to_value(other).unwrap_or_default(),
    }
}

/// What the value of a key is made of, if this build knows the key.
fn kind_of(key: &str) -> Option<&'static Kind> {
    let (entry, inside) = setting(key)?;
    match (&entry.value, inside) {
        (Kind::Table { fields, .. }, Some(name)) => {
            fields.iter().find(|f| f.key == name).map(|f| &f.value)
        }
        (Kind::List { of, .. } | Kind::Map { of, .. }, Some(_)) => Some(of),
        (kind, None) => Some(kind),
        _ => None,
    }
}

pub fn set(key: &str, text: &str) -> Change {
    Change::Set {
        key: key.to_owned(),
        value: parse(kind_of(key), text),
        computers: Computers::All,
    }
}

/// What a new shortcut or startup entry does.
#[derive(Debug, Clone, Default, clap::Args)]
#[group(multiple = false)]
pub struct Does {
    /// The app it opens, by its name in software.apps
    #[arg(long, value_name = "APP")]
    pub open: Option<String>,
    /// What Doma does itself, such as lock
    #[arg(long = "do", value_name = "ACTION")]
    pub action: Option<String>,
    /// A shell command
    #[arg(long, value_name = "COMMAND")]
    pub run: Option<String>,
}

impl Does {
    fn is_empty(&self) -> bool {
        self.open.is_none() && self.action.is_none() && self.run.is_none()
    }
}

/// `add software.apps blender`, `add shortcut Super+B --open blender`, `add keep.folders ~/Projects`.
pub fn add(key: &str, item: Option<&str>, does: &Does) -> Result<Change> {
    let (entry, kind) = list(key)?;
    let needs = |what: &str| Error::new("unsupported", format!("Say {what}."));
    if !does.is_empty() && !["shortcut", "startup"].contains(&key) {
        return Err(Error::new(
            "unsupported",
            format!("--open, --do and --run are for shortcuts and startup, not for {key}."),
        ));
    }
    if key == "startup" {
        let mut fields = serde_json::Map::new();
        for (name, value) in [("open", &does.open), ("run", &does.run)] {
            if let Some(value) = value {
                fields.insert(name.into(), value.clone().into());
            }
        }
        if fields.is_empty() || item.is_some() {
            return Err(needs("what to start with --open APP or --run COMMAND"));
        }
        let value = Value::Object(fields);
        return Ok(Change::Set {
            key: format!("startup.{value}"),
            value,
            computers: Computers::All,
        });
    }
    let item = item.ok_or_else(|| needs(&format!("what to add to {key}")))?;
    Ok(match key {
        "software.apps" => Change::AddApp {
            app: item.into(),
            computers: Computers::All,
        },
        "keep.folders" => Change::Keep {
            folder: paths::in_home(item)?,
            computers: Computers::All,
        },
        "keep.files" => Change::KeepFile {
            path: paths::in_home(item)?,
            keep: true,
            computers: Computers::All,
        },
        "keep.temporary" => Change::LetGo {
            path: paths::in_home(item)?,
            computers: Computers::All,
        },
        "files" => Change::SetFile {
            path: paths::in_home(item)?,
            include: Some(true),
            encrypted: None,
            computers: Computers::All,
        },
        "shortcut" => {
            if does.is_empty() {
                return Err(needs(
                    "what the shortcut does with --open APP, --do ACTION or --run COMMAND",
                ));
            }
            Change::SetShortcut {
                shortcut: Shortcut {
                    keys: item.into(),
                    open: does.open.clone(),
                    action: does.action.clone(),
                    run: does.run.clone(),
                },
                computers: Computers::All,
            }
        }
        _ => {
            let value = parse(Some(kind), item);
            let name = match &entry.value {
                Kind::List {
                    identity: Some(field),
                    ..
                } => value.get(field).unwrap_or(&value),
                _ => &value,
            };
            let name = match name {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            Change::Set {
                key: format!("{key}.{name}"),
                value,
                computers: Computers::All,
            }
        }
    })
}

/// Takes one item out of a list.
pub fn remove(key: &str, item: &str) -> Result<Change> {
    list(key)?;
    Ok(match key {
        "software.apps" => Change::RemoveApp {
            app: item.into(),
            computers: Computers::All,
        },
        "keep.folders" => Change::StopKeeping {
            folder: paths::in_home(item)?,
            computers: Computers::All,
        },
        "keep.files" => Change::KeepFile {
            path: paths::in_home(item)?,
            keep: false,
            computers: Computers::All,
        },
        "keep.temporary" => Change::AskAgain {
            path: paths::in_home(item)?,
            computers: Computers::All,
        },
        "shortcut" => Change::RemoveShortcut {
            keys: item.into(),
            computers: Computers::All,
        },
        "files" => Change::SetFile {
            path: paths::in_home(item)?,
            include: None,
            encrypted: None,
            computers: Computers::All,
        },
        _ => Change::Unset {
            key: format!("{key}.{item}"),
            computers: Computers::All,
        },
    })
}

fn list(key: &str) -> Result<(&'static Entry, &'static Kind)> {
    let adds_up = |entry: &&Entry| matches!(entry.value, Kind::List { .. } | Kind::Map { .. });
    let lists = || Schema::current().profile.iter().filter(adds_up);
    let entry = lists().find(|entry| entry.key == key).ok_or_else(|| {
        if setting(key).is_some() {
            return Error::new(
                "unsupported",
                format!("{key} has one value. Use \"doma profile set {key} VALUE\"."),
            );
        }
        let names = lists().map(|entry| entry.key.as_str());
        Error::not_found(format!(
            "There is no list \"{key}\".{}",
            did_you_mean(key, names)
        ))
    })?;
    let (Kind::List { of, .. } | Kind::Map { of, .. }) = &entry.value else {
        return Err(Error::failed(format!("{key} isn't a list.")));
    };
    Ok((entry, of))
}

pub fn did_you_mean<'a>(given: &str, known: impl Iterator<Item = &'a str>) -> String {
    known
        .map(|name| (strsim::jaro_winkler(given, name), name))
        .filter(|(likeness, _)| *likeness > 0.85)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, name)| format!(" Did you mean \"{name}\"?"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_value_is_toml_or_text() {
        for (key, text, value) in [
            ("appearance.wallpaper.fit", "center", json!("center")),
            ("services.printing", "true", json!(true)),
            ("system.time-zone", "Europe/Berlin", json!("Europe/Berlin")),
            (
                "system.time-zone",
                "\"Europe/Berlin\"",
                json!("Europe/Berlin"),
            ),
            ("night-light.warmth", "3400", json!(3400)),
            // Text that would mean something else in TOML.
            ("night-light.from", "21:00", json!("21:00")),
            ("night-light.from", "21:00:00", json!("21:00:00")),
            ("build", "1.0", json!("1.0")),
            ("name", "true", json!("true")),
            (
                "appearance.wallpaper",
                "{ file = \"assets/harbor.jpg\", fit = \"fill\" }",
                json!({"file": "assets/harbor.jpg", "fit": "fill"}),
            ),
            ("software.apps", "[\"krita\"]", json!(["krita"])),
            // Not two settings.
            (
                "services.printing",
                "true\nname = 1",
                json!("true\nname = 1"),
            ),
        ] {
            let Change::Set { value: parsed, .. } = set(key, text) else {
                panic!()
            };
            assert_eq!(parsed, value, "{key} {text}");
        }
    }

    #[test]
    fn minutes_and_never_are_both_a_value() {
        for (text, value) in [("20", json!(20)), ("never", json!("never"))] {
            let Change::Set { value: parsed, .. } = set("away.sleep", text) else {
                panic!()
            };
            assert_eq!(parsed, value);
        }
    }

    #[test]
    fn lists_say_what_they_need() {
        let none = Does::default();
        let blender = Does {
            open: Some("blender".into()),
            ..Does::default()
        };
        assert_eq!(
            add("software.apps", Some("blender"), &none).unwrap(),
            Change::AddApp {
                app: "blender".into(),
                computers: Computers::All
            }
        );
        assert!(matches!(
            add("shortcut", Some("Super+B"), &blender).unwrap(),
            Change::SetShortcut { shortcut, .. } if shortcut.open.as_deref() == Some("blender")
        ));
        let Change::Set { key, value, .. } =
            add("network.open-ports", Some("8080"), &none).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (key.as_str(), value),
            ("network.open-ports.8080", json!(8080))
        );
        for (key, item, does) in [
            ("shortcut", Some("Super+B"), &none),
            ("software.apps", None, &none),
            ("software.apps", Some("blender"), &blender),
            ("startup", None, &none),
            ("system.kernel", Some("latest"), &none),
        ] {
            let error = add(key, item, does).unwrap_err();
            assert_eq!(error.code, "unsupported", "{key}: {}", error.message);
        }
        let error = add("software.app", Some("x"), &none).unwrap_err();
        assert!(error.message.contains("Did you mean \"software.apps\"?"));
    }
}
