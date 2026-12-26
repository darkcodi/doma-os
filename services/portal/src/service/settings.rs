//! `org.freedesktop.impl.portal.Settings`: apps ask whether the desktop is light or dark, and which font and pointers it has.
//! Doma is always light. What older apps read is the same, see `nix/modules/session.nix`.

use std::collections::HashMap;

use zbus::{OwnedVariant, fdo};

use super::{Portal, value};

const APPEARANCE: &str = "org.freedesktop.appearance";
/// Where apps made with GTK look, on every desktop.
const INTERFACE: &str = "org.gnome.desktop.interface";
const FRAMES: &str = "org.gnome.desktop.wm.preferences";

/// 0 is no wish, 1 is dark, 2 is light.
const LIGHT: u32 = 2;
/// 0 is the usual contrast, 1 is a higher one.
const USUAL: u32 = 0;

pub struct Settings {
    portal: Portal,
}

impl Settings {
    pub(super) fn new(portal: Portal) -> Self {
        Settings { portal }
    }
}

fn all() -> [(&'static str, &'static str, OwnedVariant); 10] {
    [
        (APPEARANCE, "color-scheme", value(LIGHT)),
        (APPEARANCE, "contrast", value(USUAL)),
        (INTERFACE, "color-scheme", value("prefer-light")),
        // 9 points are 12 pixels.
        (INTERFACE, "font-name", value("Tahoma 9")),
        (INTERFACE, "document-font-name", value("Tahoma 9")),
        (INTERFACE, "monospace-font-name", value("IBM Plex Mono 10")),
        (INTERFACE, "cursor-theme", value("doma")),
        (INTERFACE, "cursor-size", value(24)),
        // Every window has a title bar from Doma, so an app that draws its own needs no buttons in there.
        (FRAMES, "button-layout", value(":")),
        (
            FRAMES,
            "action-double-click-titlebar",
            value("toggle-maximize"),
        ),
    ]
}

/// `org.freedesktop.*` stands for everything below, and nothing for everything there is.
fn is_wanted(namespace: &str, wanted: &[String]) -> bool {
    wanted.is_empty()
        || wanted.iter().any(|wanted| {
            wanted.is_empty()
                || wanted == namespace
                || wanted
                    .strip_suffix('*')
                    .is_some_and(|start| start.ends_with('.') && namespace.starts_with(start))
        })
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedVariant>> {
        let _busy = self.portal.busy();
        let mut found: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
        for (namespace, key, value) in all() {
            if is_wanted(namespace, &namespaces) {
                let values = found.entry(namespace.into()).or_default();
                values.insert(key.into(), value);
            }
        }
        found
    }

    fn read(&self, namespace: &str, key: &str) -> fdo::Result<OwnedVariant> {
        let _busy = self.portal.busy();
        let mut all = all().into_iter();
        all.find(|(space, name, _)| *space == namespace && *name == key)
            .map(|(.., value)| value)
            .ok_or_else(|| fdo::Error::Failed("There is no such setting.".into()))
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaces_match_as_the_portal_describes_it() {
        let wanted = |list: &[&str]| {
            let list: Vec<String> = list.iter().map(|text| (*text).to_owned()).collect();
            is_wanted(APPEARANCE, &list)
        };
        assert!(wanted(&[]) && wanted(&[""]) && wanted(&["org.freedesktop.*"]));
        assert!(wanted(&["org.gnome.desktop.interface", APPEARANCE]));
        assert!(!wanted(&["org.gnome.*"]) && !wanted(&["org.freedesktop.app*"]));
    }
}
