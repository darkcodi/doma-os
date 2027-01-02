//! `org.freedesktop.impl.portal.Settings`: apps ask whether the desktop is light or dark, and which font and pointers it has.
//! Doma is always light. What older apps read is the same, see `nix/modules/session.nix`.
//!
//! Only the size of the pointers can change. It is in the profile, and the session manager says when to look there again.

use std::{collections::HashMap, time::Duration};

use doma_profile::PointerSize;
use zbus::{Connection, OwnedVariant, Variant, fdo, message::Header, object_server::SignalEmitter};

use super::{PATH, Portal, value};

mod launch;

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

/// As the profile says it. Without an answer it is the usual one.
async fn pointer_size(bus: &Connection) -> i32 {
    let asked = async {
        let setup = doma_bus::ProfileProxy::new(bus).await?.setup().await?;
        zbus::Result::Ok(serde_json::from_str::<serde_json::Value>(&setup).unwrap_or_default())
    };
    let setup = tokio::time::timeout(Duration::from_secs(5), asked).await;
    let setup = setup.ok().and_then(Result::ok).unwrap_or_default();
    let size = serde_json::from_value::<PointerSize>(setup["mouse"]["pointer-size"].clone());
    size.unwrap_or_default().pixels() as i32
}

fn all(pointer_size: i32) -> [(&'static str, &'static str, OwnedVariant); 10] {
    [
        (APPEARANCE, "color-scheme", value(LIGHT)),
        (APPEARANCE, "contrast", value(USUAL)),
        (INTERFACE, "color-scheme", value("prefer-light")),
        // 9 points are 12 pixels.
        (INTERFACE, "font-name", value("Tahoma 9")),
        (INTERFACE, "document-font-name", value("Tahoma 9")),
        (INTERFACE, "monospace-font-name", value("IBM Plex Mono 10")),
        (INTERFACE, "cursor-theme", value("doma")),
        (INTERFACE, "cursor-size", value(pointer_size)),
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
    async fn read_all(
        &self,
        namespaces: Vec<String>,
        #[zbus(connection)] bus: &Connection,
    ) -> HashMap<String, HashMap<String, OwnedVariant>> {
        let _busy = self.portal.busy();
        let mut found: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
        for (namespace, key, value) in all(pointer_size(bus).await) {
            if is_wanted(namespace, &namespaces) {
                let values = found.entry(namespace.into()).or_default();
                values.insert(key.into(), value);
            }
        }
        found
    }

    async fn read(
        &self,
        namespace: &str,
        key: &str,
        #[zbus(connection)] bus: &Connection,
    ) -> fdo::Result<OwnedVariant> {
        let _busy = self.portal.busy();
        let size = match key {
            "cursor-size" => pointer_size(bus).await,
            _ => 0,
        };
        let mut all = all(size).into_iter();
        all.find(|(space, name, _)| *space == namespace && *name == key)
            .map(|(.., value)| value)
            .ok_or_else(|| fdo::Error::Failed("There is no such setting.".into()))
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Variant<'_>,
    ) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

/// Doma's own calls on the portal's bus name.
pub struct Pointers {
    portal: Portal,
    launches: launch::Holds,
}

impl Pointers {
    pub(super) fn new(portal: Portal) -> Self {
        Self {
            portal,
            launches: launch::Holds::default(),
        }
    }
}

#[zbus::interface(name = "os.doma.Pointers1")]
impl Pointers {
    async fn look_again(&self, #[zbus(connection)] bus: &Connection) -> fdo::Result<()> {
        let _busy = self.portal.busy();
        let size = pointer_size(bus).await.into();
        let emitter = SignalEmitter::new(bus, PATH)?;
        Settings::setting_changed(&emitter, INTERFACE, "cursor-size", size).await?;
        Ok(())
    }

    /// Keep this portal alive for the launcher's dedicated connection.
    async fn hold_for_launch(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> fdo::Result<()> {
        let sender = header.sender().ok_or_else(crate::rooms::denied)?;
        self.launches.hold(&self.portal, bus, sender).await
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
