//! The Tray Icons window and the taskbar use the same keys. A sign which only appears
//! sometimes can be put away or brought back even while it is absent.

use crate::model::apps::Icon;
use crate::model::plain;
use crate::model::tray::{Picture, Pixels};
pub use doma_profile::TrayPlace as Place;
use doma_profile::{Change, Computers, Setup};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub picture: Picture,
    pub place: Place,
}

// The six signs at the top of Tray Icons, then those that only appear sometimes
// or on certain computers, in their order on the taskbar.
// These names stay put when the text of a sign changes, e.g. "3 unread".
const SYSTEM: &[(&str, &str, &str)] = &[
    ("tray.builds", "Build server", "tray-build-level"),
    ("tray.awake", "Stay awake", "tray-awake"),
    ("tray.wifi", "Wi-Fi", "tray-wifi-3"),
    ("tray.bluetooth", "Bluetooth", "tray-bluetooth"),
    ("tray.volume", "Volume", "tray-volume-3"),
    ("taskbar.missed", "Notification Center", "notifications"),
    ("tray.sharing", "Screen sharing", "tray-screen"),
    ("taskbar.changes", "Your changes", "tray-changes"),
    ("tray.printer", "Printing", "print"),
    ("tray.layout", "Keyboard layout", "keyboard"),
    ("tray.tailscale", "Tailscale", "tray-tailscale"),
    (
        "tray.night-light",
        "Brightness and night light",
        "tray-sun-3",
    ),
    ("tray.battery", "Battery", "tray-battery-high"),
];

fn look(icon: &str) -> Picture {
    Picture::Icon(Icon::look(icon))
}

/// Apps, including those saved on another computer, followed by Doma's signs.
pub fn inventory(setup: &Setup, apps: &[Row]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let place = |key: &str| setup.tray_icons.get(key).copied().unwrap_or_default();
    for app in apps {
        if app.key.starts_with("app.") && seen.insert(&app.key) {
            rows.push(Row {
                place: place(&app.key),
                ..app.clone()
            });
        }
    }
    for (key, &place) in &setup.tray_icons {
        if let Some(id) = key.strip_prefix("app.")
            && !seen.contains(key)
        {
            let (name, picture) = match id {
                "TelegramDesktop" => ("Telegram".into(), look("telegram")),
                _ => (plain(id, 60), look("app")),
            };
            rows.push(Row {
                key: key.clone(),
                name,
                picture,
                place,
            });
        }
    }
    rows.extend(SYSTEM.iter().map(|&(key, name, icon)| Row {
        key: key.into(),
        name: name.into(),
        picture: look(icon),
        place: place(key),
    }));
    rows
}

/// Save only a choice the owner changed. Other windows can still put apps beside Start,
/// and editing one icon leaves the others alone.
pub fn changes(setup: &Setup, rows: &[Row]) -> Vec<Change> {
    rows.iter()
        .filter(|row| setup.tray_icons.get(&row.key).copied().unwrap_or_default() != row.place)
        .map(|row| {
            let key = format!("tray-icons.{}", row.key);
            let computers = Computers::All;
            match row.place {
                Place::Tray => Change::Unset { key, computers },
                place => Change::Set {
                    key,
                    computers,
                    value: serde_json::json!(place),
                },
            }
        })
        .collect()
}

/// A snapshot from the taskbar, with inactive icons and without the apps' menus,
/// message contents, filenames or addresses on the bus.
pub async fn apps(bus: &zbus::Connection) -> zbus::Result<Vec<Row>> {
    let icons = crate::sni::icons(bus).await?;
    Ok(icons
        .into_iter()
        .filter_map(|(key, name, width, height, rgba)| {
            let id = key.strip_prefix("app.")?;
            if id.is_empty() || plain(&key, 100) != key {
                return None;
            }
            let (name, picture) = if id == "TelegramDesktop" {
                ("Telegram".into(), look("telegram"))
            } else {
                let picture = if (1..=1024).contains(&width)
                    && (1..=1024).contains(&height)
                    && rgba.len() == (width * height * 4) as usize
                {
                    Picture::Pixels(Arc::new(Pixels {
                        width,
                        height,
                        rgba,
                    }))
                } else {
                    look("app")
                };
                (plain(if name.is_empty() { id } else { &name }, 60), picture)
            };
            Some(Row {
                key,
                name,
                picture,
                place: Place::Tray,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inactive_apps_are_restorable_and_never_replace_system_icons() {
        let setup: Setup = serde_json::from_value(json!({
            "schema": 1, "name": "x", "build": "1.0",
            "tray-icons": { "app.tray.sharing": "hidden", "tray.sharing": "arrow", "app.TelegramDesktop": "hidden" }
        })).unwrap();
        let app = Row {
            key: "app.tray.sharing".into(),
            name: "Sharing tools".into(),
            picture: look("app"),
            place: Place::Tray,
        };
        let mut rows = inventory(&setup, &[app]);
        assert_eq!(rows.len(), SYSTEM.len() + 2);
        assert_eq!(rows[0].place, Place::Hidden);
        assert_eq!(rows[1].name, "Telegram");
        assert_eq!(rows[1].picture, look("telegram"));
        let sharing = rows.iter().find(|row| row.key == "tray.sharing").unwrap();
        assert_eq!(sharing.place, Place::Arrow);
        assert!(changes(&setup, &rows).is_empty());
        rows[0].place = Place::Arrow;
        rows[1].place = Place::Tray;
        assert_eq!(
            changes(&setup, &rows),
            [
                Change::Set {
                    key: "tray-icons.app.tray.sharing".into(),
                    value: json!("arrow"),
                    computers: Computers::All
                },
                Change::Unset {
                    key: "tray-icons.app.TelegramDesktop".into(),
                    computers: Computers::All
                },
            ]
        );
    }
}
