//! Apps that were there before there was isolation go on as they are. In a room they would find an empty home, and their bookmarks
//! and sign-ins would seem to be gone.
//!
//! **How it knows that this computer was used before.** Nix keeps the systems that this computer had, to go back to them, and a link
//! leads to each. A system with Doma that has no permission service is from before. After an update there is at least one: the system
//! that was running until then, also if the update happens in the middle of a session. A new installation has none, because its very
//! first system has the service. Other signs don't tell that: a new installation has Doma's state and folders of apps after a few
//! minutes, too, and dates are only as good as the clock.
//!
//! **Why it happens only once.** The answer to "was it used before, and which apps were there?" is a single file, `.begun.json`,
//! written whole before anybody can ask this service anything. Without it, nothing has been decided, so a crash before that changes
//! nothing. With it, it is never worked out again. The apps in it have no files of their own until something about them changes, and
//! from then on their file counts. So there is no list to work through, in which a crash could leave something half done.

use crate::places::Places;
use doma_permissions::Source;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Every system with isolation has this.
const SERVICE: &str = "sw/share/dbus-1/services/os.doma.Permissions.service";

/// `.begun.json`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Begun {
    /// The apps that go on without a room.
    pub apps_from_before: BTreeSet<String>,
}

impl Begun {
    /// For the first start of this service on this computer.
    pub fn now(places: &Places) -> Begun {
        let used_before = is_from_before(places);
        let apps_from_before = match used_before {
            true => installed(places),
            false => BTreeSet::new(),
        };
        tracing::info!(
            "App isolation begins on this computer. {}",
            match used_before {
                true => format!(
                    "{} apps were there before and go on without a room.",
                    apps_from_before.len()
                ),
                false => "It is a new one, so every app gets a room.".into(),
            }
        );
        Begun { apps_from_before }
    }
}

/// Whether one of the systems of this computer has Doma, and no isolation yet.
fn is_from_before(places: &Places) -> bool {
    let links = places
        .systems
        .iter()
        .filter_map(|folder| folder.read_dir().ok());
    links.flatten().flatten().any(|link| {
        let name = link.file_name();
        let name = name.to_str().unwrap_or_default();
        // `system-19-link`, `system`, `booted-system` and `current-system`
        let is_system = name.starts_with("system") || name.ends_with("-system");
        let system = link.path();
        // One that has been cleared away says nothing.
        let has_doma = ["doma", "sw/bin/doma-compositor"].map(|place| system.join(place).exists());
        is_system && has_doma.contains(&true) && !system.join(SERVICE).exists()
    })
}

/// Every app there is now, by the ID of its desktop file. Not Doma's own, which never have a room.
fn installed(places: &Places) -> BTreeSet<String> {
    let own = places.programs.parent().map(|build| build.join("share"));
    let own = own.map(|share| entries(&share)).unwrap_or_default();
    let all = places.data.iter().flat_map(|folder| entries(folder));
    all.filter(|app| !own.contains(app) && Source::of(app) == Source::Nixpkgs)
        .collect()
}

fn entries(data: &Path) -> BTreeSet<String> {
    files(data).into_keys().collect()
}

/// What the apps on this computer are called, Doma's own among them, but not `except`.
pub fn names(places: &Places, except: &str) -> impl Iterator<Item = String> {
    let own = places.programs.parent().map(|build| build.join("share"));
    let all = places.data.iter().cloned().chain(own);
    let others = all.flat_map(|folder| files(&folder));
    let others = others.filter(move |(app, _)| app != except);
    others.filter_map(|(_, path)| {
        let text = std::fs::read_to_string(path).ok()?;
        let mut lines = text.lines().map(str::trim);
        let name = lines.find_map(|line| line.strip_prefix("Name="))?;
        Some(name.trim().to_owned())
    })
}

/// The desktop files in there, by the ID of their app.
fn files(data: &Path) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    let folder = data.join("applications");
    // On NixOS, every entry is a link. The depth ends any circle.
    let mut folders = vec![(folder.clone(), 0)];
    while let Some((inside, depth)) = folders.pop() {
        for path in inside.read_dir().into_iter().flatten().flatten() {
            let path = path.path();
            if path.is_dir() {
                if depth < 4 {
                    folders.push((path, depth + 1));
                }
                continue;
            }
            let id = path.strip_prefix(&folder).ok().and_then(Path::to_str);
            let id = id.and_then(|id| id.strip_suffix(".desktop"));
            if let Some(id) = id.map(|id| id.replace('/', "-")) {
                found.insert(id, path);
            }
        }
    }
    found
}
