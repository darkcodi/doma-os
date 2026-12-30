//! The way from Firefox to Doma Keys. The add-on in there starts a small program, which carries its messages to the service with the
//! keys. That one asks the owner before it gives anything away, and sees which room a message comes from.

use crate::{Extras, Room};
use std::fs;
use std::path::{Path, PathBuf};

/// Only these get it, whatever another app says that it is called. The names are those of `doma_permissions::App::app`.
const BROWSERS: &[&str] = &[
    "firefox",
    "firefox-devedition",
    "firefox-esr",
    "flathub.org.mozilla.firefox",
];
/// What Firefox reads to find the program (`nix/modules/firefox.nix`). `/etc/firefox` is the same in the room.
const MANIFEST: &str = "/etc/firefox/doma/keys.json";
/// A folder and not the socket in it, because the service makes a new one when it starts again.
const FOLDER: &str = "doma/keys";

/// Before the room is made. Without Doma Keys, Firefox starts as always.
pub fn open(room: &Room, extras: &mut Extras) {
    let folder = room.runtime.join(FOLDER);
    let Some(program) = program(Path::new(MANIFEST)).filter(|_| folder.is_dir()) else {
        return;
    };
    if BROWSERS.contains(&&room.app[..]) {
        extras.store.push(program);
        extras.read(folder, room.in_runtime(FOLDER));
    }
}

fn program(manifest: &Path) -> Option<PathBuf> {
    let text = fs::read(manifest).ok()?;
    let manifest: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let program = PathBuf::from(manifest["path"].as_str()?);
    crate::store::item(&program).map(|_| program)
}
