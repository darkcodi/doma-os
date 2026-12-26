//! Finds the app that opens a file.
//!
//! Going by the [MIME applications specification](https://specifications.freedesktop.org/mime-apps-spec/latest/): what the
//! owner has chosen comes first, then what the system suggests, then any app that says it can.

use crate::disk::read;
use crate::kinds;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// An app that is installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct App {
    /// The name of its desktop file without the ending.
    pub id: String,
    pub name: String,
    mimes: Vec<String>,
    hidden: bool,
    terminal: bool,
}

/// Where to look for apps.
#[derive(Debug, Clone, Default)]
pub struct Apps {
    /// `~/.config`, and the folders of the system for the same.
    pub settings: Vec<PathBuf>,
    /// Folders with `applications/` in them.
    pub data: Vec<PathBuf>,
}

impl Apps {
    pub fn from_environment(home: &Path) -> Self {
        let list = |name: &str| -> Vec<PathBuf> {
            let value = std::env::var_os(name).unwrap_or_default();
            std::env::split_paths(&value)
                .filter(|path| path.is_absolute())
                .collect()
        };
        let or = |list: Vec<PathBuf>, other: &[PathBuf]| {
            if list.is_empty() {
                other.to_vec()
            } else {
                list
            }
        };
        let mut settings = or(list("XDG_CONFIG_HOME"), &[home.join(".config")]);
        settings.extend(or(list("XDG_CONFIG_DIRS"), &["/etc/xdg".into()]));
        let mut data = or(list("XDG_DATA_HOME"), &[home.join(".local/share")]);
        data.extend(or(
            list("XDG_DATA_DIRS"),
            &["/usr/local/share".into(), "/usr/share".into()],
        ));
        Apps { settings, data }
    }

    /// The app for this file, if there is one.
    pub fn for_file(&self, path: &Path) -> Option<App> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.for_mime(kinds::mime_of(&name, &read::head(path, 512)))
    }

    /// Puts a file that was opened on the list that the main menu shows, and other apps in their dialogs.
    pub fn remember(&self, path: &Path) {
        let Some(data) = self.data.first() else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mime = kinds::mime_of(&name, &read::head(path, 512));
        let now = jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        if let Err(e) = doma_platform::recent::add(data, path, mime, "Explorer", &now) {
            tracing::info!("{name} isn't on the list of recent files: {e}");
        }
    }

    fn for_mime(&self, mime: &str) -> Option<App> {
        let installed = self.installed();
        // An editor for plain text also opens a `.toml`, and an unzipper a `.jar`.
        let mut names = vec![mime];
        let is_text = mime.starts_with("text/")
            || [
                "application/toml",
                "application/json",
                "application/yaml",
                "application/xml",
                "application/x-shellscript",
            ]
            .contains(&mime);
        if is_text && mime != "text/plain" {
            names.push("text/plain");
        }
        for mime in names {
            for list in self.lists() {
                let chosen = defaults(&list, mime)
                    .into_iter()
                    .find_map(|id| installed.get(&id));
                if let Some(app) = chosen {
                    return Some(app.clone());
                }
            }
            let mut can = installed
                .values()
                .filter(|app| app.mimes.iter().any(|known| known == mime));
            // An app that is hidden from menus is a helper. It is better than nothing.
            let found = can
                .clone()
                .find(|app| !app.hidden && !app.terminal)
                .or_else(|| can.next());
            if let Some(app) = found {
                return Some(app.clone());
            }
        }
        None
    }

    /// An app that shows a terminal.
    pub fn terminal(&self) -> Option<App> {
        // `for_mime` knows nothing about these, but their desktop files say what they are.
        self.installed()
            .into_values()
            .find(|app| app.mimes.iter().any(|mime| mime == TERMINAL))
    }

    /// The lists of choices, the most important first.
    fn lists(&self) -> Vec<String> {
        let places = self
            .settings
            .iter()
            .map(|folder| folder.join("mimeapps.list"));
        let places = places.chain(
            self.data
                .iter()
                .map(|folder| folder.join("applications/mimeapps.list")),
        );
        places
            .filter_map(|place| fs::read_to_string(place).ok())
            .collect()
    }

    fn installed(&self) -> BTreeMap<String, App> {
        let mut apps = BTreeMap::new();
        for folder in &self.data {
            self.find(&folder.join("applications"), "", &mut apps, 0);
        }
        apps
    }

    fn find(&self, folder: &Path, prefix: &str, apps: &mut BTreeMap<String, App>, depth: usize) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else { continue };
            if path.is_dir() {
                // `kde/konsole.desktop` has the ID `kde-konsole`.
                if depth < 4 {
                    self.find(&path, &format!("{prefix}{name}-"), apps, depth + 1);
                }
            } else if path.extension() == Some(OsStr::new("desktop")) {
                let id = format!("{prefix}{}", name.trim_end_matches(".desktop"));
                // The first folder wins, also with a file that says the app is gone.
                if !apps.contains_key(&id)
                    && let Ok(text) = fs::read_to_string(&path)
                {
                    let app = parse(&id, &text);
                    apps.insert(id, app);
                }
            }
        }
    }
}

/// Stands in for a MIME type: this app is a terminal.
const TERMINAL: &str = "x-doma/terminal";

fn parse(id: &str, text: &str) -> App {
    let mut app = App {
        id: id.into(),
        name: id.into(),
        ..App::default()
    };
    let lines = text
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1);
    for line in lines.take_while(|line| !line.starts_with('[')) {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let list = || value.split(';').filter(|part| !part.is_empty());
        match key.trim() {
            "Name" => app.name = value.into(),
            "MimeType" => app.mimes.extend(list().map(String::from)),
            "Categories" if list().any(|part| part == "TerminalEmulator") => {
                app.mimes.push(TERMINAL.into())
            }
            "NoDisplay" => app.hidden = value == "true",
            "Terminal" => app.terminal = value == "true",
            // Written over an app of the system to remove it.
            "Hidden" if value == "true" => {
                app.mimes.clear();
                app.hidden = true;
                break;
            }
            _ => {}
        }
    }
    app
}

/// The apps that a list names for this type, the default first.
fn defaults(list: &str, mime: &str) -> Vec<String> {
    let mut found = [Vec::new(), Vec::new()];
    let mut group = None;
    for line in list.lines().map(str::trim) {
        match line {
            "[Default Applications]" => group = Some(0),
            "[Added Associations]" => group = Some(1),
            _ if line.starts_with('[') => group = None,
            _ => {
                let (Some(group), Some((key, value))) = (group, line.split_once('=')) else {
                    continue;
                };
                if key.trim() == mime {
                    let ids = value.split(';').map(str::trim).filter(|id| !id.is_empty());
                    found[group].extend(ids.map(|id| id.trim_end_matches(".desktop").to_owned()));
                }
            }
        }
    }
    found.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> (tempfile::TempDir, Apps) {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        fs::create_dir_all(at("own/applications/kde")).unwrap();
        fs::create_dir_all(at("system/applications")).unwrap();
        fs::create_dir_all(at("config")).unwrap();
        let write = |path: &str, text: &str| fs::write(at(path), text).unwrap();
        write(
            "system/applications/blender.desktop",
            "[Desktop Entry]\nName=Blender\nExec=blender %f\nMimeType=application/x-blender;\n[Desktop Action x]\nName=No\n",
        );
        write(
            "system/applications/a-helper.desktop",
            "[Desktop Entry]\nName=Helper\nNoDisplay=true\nMimeType=text/plain\n",
        );
        write(
            "system/applications/pad.desktop",
            "[Desktop Entry]\nName=Pad\nMimeType=text/plain;\n",
        );
        write(
            "system/applications/gone.desktop",
            "[Desktop Entry]\nName=Gone\nMimeType=image/png;\n",
        );
        write(
            "own/applications/gone.desktop",
            "[Desktop Entry]\nHidden=true\n",
        );
        write(
            "own/applications/kde/term.desktop",
            "[Desktop Entry]\nName=Term\nCategories=System;TerminalEmulator;\n",
        );
        let apps = Apps {
            settings: vec![at("config")],
            data: vec![at("own"), at("system")],
        };
        (dir, apps)
    }

    #[test]
    fn finds_the_app_for_a_file() {
        let (dir, apps) = apps();
        let name = |mime: &str| apps.for_mime(mime).map(|app| app.name);
        assert_eq!(name("application/x-blender").as_deref(), Some("Blender"));
        assert_eq!(name("text/plain").as_deref(), Some("Pad"));
        assert_eq!(name("application/toml").as_deref(), Some("Pad"));
        assert_eq!(name("image/png"), None);
        assert_eq!(apps.terminal().unwrap().id, "kde-term");
        let scene = dir.path().join("robot");
        fs::write(&scene, "BLENDER-v500").unwrap();
        assert_eq!(apps.for_file(&scene).unwrap().id, "blender");
    }

    #[test]
    fn what_the_owner_has_chosen_comes_first() {
        let (dir, apps) = apps();
        fs::write(
            dir.path().join("config/mimeapps.list"),
            "[Default Applications]\ntext/plain=missing.desktop;blender.desktop\n[Removed Associations]\ntext/plain=pad.desktop\n",
        )
        .unwrap();
        assert_eq!(apps.for_mime("text/plain").unwrap().id, "blender");
    }
}
