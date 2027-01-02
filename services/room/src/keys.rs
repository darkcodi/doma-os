//! The way from Firefox to Doma Keys. The add-on in there starts a small program, which carries its messages to the service with the
//! keys. That one asks the owner before it gives anything away, and sees which room a message comes from.

use crate::{Extras, Room};
use doma_keys::{door, firefox};
use std::fs;
use std::path::{Path, PathBuf};

/// Only these get it, whatever another app says that it is called. The names are those of `doma_permissions::App::app`.
pub(crate) const BROWSERS: &[&str] = &[
    "firefox",
    "firefox-devedition",
    "firefox-esr",
    "flathub.org.mozilla.firefox",
];
/// What Firefox reads to find the program (`nix/modules/firefox.nix`). `/etc/firefox` is the same in the room.
const MANIFEST: &str = "/etc/firefox/doma/keys.json";

/// Before the room is made. Without Doma Keys, Firefox starts as always.
pub fn open(room: &Room, extras: &mut Extras) {
    // On a virtual screen, it is a folder of that screen. In the room, the program looks where it always does.
    let folder = door::folder().map(|folder| folder.join("firefox"));
    if let Some(folder) = folder {
        add(&room.app, Path::new(MANIFEST), &folder, extras);
    }
}

fn add(app: &str, manifest: &Path, folder: &Path, extras: &mut Extras) {
    if !BROWSERS.contains(&app) || !folder.is_dir() {
        return;
    }
    if let Some(program) = program(manifest) {
        extras.store.push(program);
        // The folder and not the socket in it, because there is a new one when Doma Keys starts again.
        extras.read(folder, firefox::FOLDER);
    }
}

fn program(manifest: &Path) -> Option<PathBuf> {
    let text = fs::read(manifest).ok()?;
    let manifest: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let program = PathBuf::from(manifest["path"].as_str()?);
    crate::store::item(&program).map(|_| program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_firefox_gets_to_the_keys() {
        let here = tempfile::tempdir().unwrap();
        let (manifest, folder) = (here.path().join("keys.json"), here.path().join("firefox"));
        let program =
            "/nix/store/00000000000000000000000000000000-doma-0.3.0/bin/doma-keys-firefox";
        fs::write(&manifest, format!(r#"{{"path": "{program}"}}"#)).unwrap();
        let of = |app: &str| {
            let mut extras = Extras::default();
            add(app, &manifest, &folder, &mut extras);
            extras
        };
        // There is no Doma Keys yet.
        assert_eq!(of("firefox"), Extras::default());
        fs::create_dir(&folder).unwrap();
        let firefox = of("firefox");
        assert_eq!(firefox.store, [Path::new(program)]);
        assert_eq!(firefox.binds.len(), 1);
        assert_eq!(firefox.binds[0].to, Path::new("/run/doma-keys/firefox"));
        for other in ["chromium", "Firefox", "flathub.org.mozilla.thunderbird", ""] {
            assert_eq!(of(other), Extras::default(), "{other}");
        }
        // Whatever else is at this place, no other file of the owner gets into the room by it.
        for odd in [r#"{"path": "/home/sam/.ssh/id_ed25519"}"#, "{}", "x"] {
            fs::write(&manifest, odd).unwrap();
            assert_eq!(of("firefox"), Extras::default(), "{odd}");
        }
    }
}
