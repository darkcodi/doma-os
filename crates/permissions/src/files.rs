//! The answers of this computer on its disk, in `~/.local/state/doma/permissions/`. Only the permission service writes the files of the
//! apps, and `.begun.json`. The profile service reads them, and leaves [`ARRIVING`] and [`IN_PROFILE`] beside them.
//!
//! # Which copy wins
//!
//! There are three: what counts here (`krita.json`), the profile (`permissions.toml`), and what both said when they last agreed
//! ([`IN_PROFILE`]).
//!
//! 1. **What an app may do here is only ever read from here.** So an answer counts at once, whatever becomes of the profile.
//! 2. **Changed only here:** the profile gets it. If the profile service was gone, it finds out at its next start by comparing.
//! 3. **Changed only in the profile:** what allows less always comes here. What allows more comes only if the profile service saw the
//!    change happen while it ran: with **Get changes**, **Undo** or an edit by hand, where the owner has decided. A change that it finds
//!    when it starts, or after something went wrong, can come from a crash, or from an older Doma that went back in History. Then the
//!    answer from here goes back.
//! 4. **Changed in both:** the one that allows less.
//! 5. **Nothing known here,** as on a computer that was just set up again, or if somebody has deleted a file: what both agreed on last. A
//!    file is only gone if its name leads nowhere. On Btrfs, one that is replaced right now can be missing in the list of its folder.
//! 6. **A file in the profile that is gone or can't be read as a whole** takes nothing away and gives nothing: of what is left in it, only
//!    what allows less counts. A file here that can't be read allows nothing, and what both had agreed to refuse stays refused.
//!
//! On the way here, answers wait in [`ARRIVING`]. The permission service renames that to [`TAKING`], writes the files of the apps and then
//! removes it. Every file is replaced whole and is on the disk before the next step. If that breaks off, what is left in [`TAKING`] only
//! takes rights away, because the owner can have answered since. An older Doma knows only the files of the apps, and those are what counts.

use crate::kept::{Kept, Lines};
use crate::types::{App, Everywhere, Source};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

pub const EVERYWHERE: &str = ".everywhere.json";
pub const BEGUN: &str = ".begun.json";
/// Answers from the profile that this computer doesn't have yet: [`Arriving`].
pub const ARRIVING: &str = ".arriving.json";
/// The same, once the permission service works on it.
pub const TAKING: &str = ".taking.json";
/// The answers as the profile and this computer last had them together: [`Lines`] by the ID of the app.
pub const IN_PROFILE: &str = ".in-profile.json";

/// In place of the ID of an app: what counts for all of them.
pub const ALL_APPS: &str = "";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Arriving(pub BTreeMap<String, Arrival>);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Arrival {
    /// The answers here when this was written.
    pub was: Lines,
    pub then: Lines,
}

/// What is on the disk here.
#[derive(Debug, Clone, Default)]
pub struct Here {
    /// `None`: the file can't be read.
    pub apps: BTreeMap<String, Option<App>>,
    /// `None`: there is no file, or none that can be read.
    pub everywhere: Option<Everywhere>,
}

/// `None`: it isn't there, or can't be read.
pub fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

impl Here {
    /// Reads the answers of this computer, with those that are arriving.
    pub fn read(folder: &Path) -> io::Result<Here> {
        Ok(Here::read_both(folder)?.1)
    }

    /// The answers here without and with those that are arriving. What the permission service takes right now is in both.
    pub fn read_both(folder: &Path) -> io::Result<(Here, Here)> {
        let on_the_way = || [TAKING, ARRIVING].map(|name| std::fs::read(folder.join(name)).ok());
        loop {
            let known = on_the_way();
            let mut now = Here::files(folder)?;
            now.take(folder, TAKING);
            let mut then = now.clone();
            then.take(folder, ARRIVING);
            // Else it has taken something meanwhile, and that could be missing in here.
            if on_the_way() == known {
                return Ok((now, then));
            }
        }
    }

    fn files(folder: &Path) -> io::Result<Here> {
        #[derive(Default, Deserialize)]
        #[serde(rename_all = "kebab-case", default)]
        struct Begun {
            apps_from_before: BTreeSet<String>,
        }
        let mut here = Here {
            everywhere: read(&folder.join(EVERYWHERE)),
            ..Here::default()
        };
        let begun: Begun = read(&folder.join(BEGUN)).unwrap_or_default();
        let agreed: BTreeMap<String, Lines> = read(&folder.join(IN_PROFILE)).unwrap_or_default();
        for id in apps(folder, &agreed)? {
            let app = match std::fs::read(folder.join(file_name(&id))) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Some(App::agreed(&id, &before_arrival(folder, &agreed, &id)))
                }
                text => text
                    .ok()
                    .and_then(|text| serde_json::from_slice(&text).ok()),
            };
            let app = app.map(|app: App| app.known_as(&id, begun.apps_from_before.contains(&id)));
            here.apps.insert(id, app);
        }
        if here.everywhere.is_none()
            && !folder.join(EVERYWHERE).exists()
            && agreed.contains_key(ALL_APPS)
        {
            let lines = before_arrival(folder, &agreed, ALL_APPS);
            here.everywhere = Some(Everywhere::default().take(&Lines::new(), &lines, true));
        }
        Ok(here)
    }

    fn take(&mut self, folder: &Path, name: &str) {
        let arriving: Arriving = read(&folder.join(name)).unwrap_or_default();
        for (id, Arrival { was, then }) in arriving.0 {
            if id == ALL_APPS {
                // One that can't be read allows nothing.
                if self.everywhere.is_some() || !folder.join(EVERYWHERE).exists() {
                    let all = self.everywhere.take().unwrap_or_default();
                    self.everywhere = Some(all.take(&was, &then, true));
                }
            } else if is_app(&id) {
                let app = self.apps.entry(id.clone());
                let app = app.or_insert_with(|| Some(App::new(&id)));
                *app = app.as_ref().map(|app| app.take(&was, &then, true));
            }
        }
    }
}

/// The apps with a file here, and those that had an answer when both last agreed.
pub fn apps(folder: &Path, agreed: &BTreeMap<String, Lines>) -> io::Result<BTreeSet<String>> {
    let known = agreed.keys().filter(|id| is_app(id));
    let mut ids: BTreeSet<String> = known.cloned().collect();
    match folder.read_dir() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        files => {
            for file in files? {
                ids.extend(file?.file_name().to_str().and_then(from_file_name));
            }
        }
    }
    Ok(ids)
}

/// What both had agreed on last, without what of it is still on its way here.
fn before_arrival(folder: &Path, agreed: &BTreeMap<String, Lines>, id: &str) -> Lines {
    let mut lines = agreed.get(id).cloned().unwrap_or_default();
    for name in [ARRIVING, TAKING] {
        let arriving: Arriving = read(&folder.join(name)).unwrap_or_default();
        if let Some(Arrival { was, then }) = arriving.0.get(id) {
            lines.retain(|name, _| !then.contains_key(name));
            lines.extend(was.clone());
        }
    }
    lines
}

impl App {
    /// One whose file is gone: what both had agreed on last.
    pub fn agreed(id: &str, lines: &Lines) -> App {
        App::new(id).take(&Lines::new(), lines, true)
    }

    /// One that nobody has decided about.
    pub fn new(id: &str) -> App {
        App {
            app: id.into(),
            source: Source::of(id),
            ..App::default()
        }
    }

    /// As it was read from its file. `was_before`: it was installed before there was isolation. A Doma that doesn't know
    /// [`App::from_before`] yet doesn't say whether the owner has allowed everything since.
    pub fn known_as(mut self, id: &str, was_before: bool) -> App {
        self.app = id.into();
        self.source = Source::of(id);
        if self.everything && self.from_before.is_none() {
            self.from_before = Some(was_before);
        }
        self
    }
}

/// Whether this can be the ID of an app: something to read, and short enough for the name of a file.
pub fn is_app(id: &str) -> bool {
    let is_fine = |c: char| !c.is_control() && c != '/';
    !id.is_empty() && id.chars().all(is_fine) && escaped(id).len() <= 200
}

/// An ID with nothing but letters, digits, `.`, `-` and `_`. The rest is `%2B`.
pub fn escaped(id: &str) -> String {
    let mut name = String::new();
    for byte in id.bytes() {
        match byte {
            b'.' | b'-' | b'_' => name.push(byte.into()),
            _ if byte.is_ascii_alphanumeric() => name.push(byte.into()),
            _ => name.push_str(&format!("%{byte:02X}")),
        }
    }
    name
}

pub fn file_name(id: &str) -> String {
    let name = escaped(id);
    match name.strip_prefix('.') {
        Some(rest) => format!("%2E{rest}.json"),
        None => format!("{name}.json"),
    }
}

/// `None` for every file that isn't about an app.
pub fn from_file_name(name: &str) -> Option<String> {
    let name = name.strip_suffix(".json").filter(|n| !n.starts_with('.'))?;
    let mut bytes = Vec::new();
    let mut rest = name.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digits = [rest.next()?, rest.next()?];
        let digits = std::str::from_utf8(&digits).ok()?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
    }
    let id = String::from_utf8(bytes).ok()?;
    // Two files can't be about the same app.
    (is_app(&id) && file_name(&id) == format!("{name}.json")).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_has_a_file_of_its_own() {
        for (id, name) in [
            ("org.gimp.GIMP", "org.gimp.GIMP.json"),
            ("a b+c", "a%20b%2Bc.json"),
            (".hidden", "%2Ehidden.json"),
            ("%41", "%2541.json"),
            ("grün", "gr%C3%BCn.json"),
        ] {
            assert_eq!(file_name(id), name);
            assert_eq!(from_file_name(name).as_deref(), Some(id));
        }
        for name in [
            ".everywhere.json",
            "krita",
            "%4.json",
            "%41.json",
            "krita.json.unreadable",
        ] {
            assert_eq!(from_file_name(name), None, "{name}");
        }
        assert!(!is_app("../krita") && !is_app("") && !is_app(&"ü".repeat(60)));
    }
}
