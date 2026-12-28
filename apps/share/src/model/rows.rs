//! The list of everything that goes along, line by line.

use super::Form;
use crate::words::{self, and_more, folder_of, last, plain, size};
use doma_bus::types::{ShareReview, SharedFile, Warning};
use doma_profile::{Difference, FileRule, Setup, app_title};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Warning(Caution),
    /// An entry in the profile whose file isn't there any more.
    Gone {
        path: String,
    },
    Setting(Setting),
    /// An included folder. Opens to show every file.
    Folder {
        path: String,
        name: String,
        detail: String,
        files: usize,
        open: bool,
    },
    File {
        path: String,
        /// Below an open folder, the way to it from there.
        name: String,
        detail: String,
        inside: bool,
        kind: FileKind,
    },
    /// Something the setup needs and can't bring.
    Missing {
        text: String,
    },
}

/// Something to look at before it leaves the computer. It stays on the list after it was left out, so that it can be
/// put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Caution {
    pub kind: String,
    pub path: Option<String>,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub left_out: bool,
    /// Whether **Leave out** would change anything. Everything that was left out can be put back.
    #[serde(default = "yes")]
    pub can_be_left_out: bool,
}

fn yes() -> bool {
    true
}

/// The setup itself. It is what is shared, so it can't stay behind.
const SETUP: &str = "doma.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: String,
    pub name: String,
    pub detail: String,
    pub icon: SettingIcon,
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingIcon {
    /// An app, by its name in nixpkgs.
    App(String),
    Shortcut,
    Service,
    Picture,
    Folder,
    Other,
}

/// What a file is, by its name. Only for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Text,
    Picture,
    Sound,
    Film,
    Archive,
    Pdf,
    Table,
    Key,
    Toml,
    Other,
}

impl FileKind {
    pub fn of(path: &str) -> FileKind {
        let name = last(path).to_lowercase();
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        if doma_profile::looks_secret(path, b"").is_some() {
            return FileKind::Key;
        }
        match ending {
            "txt" | "md" | "log" | "rs" | "py" | "sh" | "json" | "html" | "css" | "js" => {
                FileKind::Text
            }
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "tif" | "tiff" => FileKind::Picture,
            "flac" | "mp3" | "ogg" | "opus" | "wav" | "m4a" => FileKind::Sound,
            "mp4" | "mkv" | "mov" | "webm" | "avi" => FileKind::Film,
            "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "doma" | "iso" => FileKind::Archive,
            "pdf" => FileKind::Pdf,
            "ods" | "csv" | "xlsx" => FileKind::Table,
            "key" | "age" | "pem" => FileKind::Key,
            "toml" => FileKind::Toml,
            _ => FileKind::Other,
        }
    }
}

impl Caution {
    /// The words for a warning. For what Doma's service may add later, its own sentence. `extra` if it is about one of the
    /// files for just this once, which are chosen in a list of their own.
    pub fn new(warning: &Warning, bytes: Option<u64>, extra: bool) -> Caution {
        let path = warning.path.as_deref();
        let name = path.map(|p| plain(last(p)));
        let place = path.map(|p| plain(&folder_of(p)));
        let (title, detail) = match (warning.kind.as_str(), name, place) {
            ("large", Some(name), Some(place)) => (
                match bytes {
                    Some(bytes) => format!("{name} is {}", size(bytes)),
                    None => format!("{name} is large"),
                },
                format!("{place}. Git hosts have their own limits."),
            ),
            ("looks-secret", Some(name), Some(place)) => (
                format!("{name} usually holds keys or passwords"),
                format!("{place}. You decide."),
            ),
            ("own-picture", Some(name), _) => (
                format!("{name} is a picture of your own"),
                "Wallpaper. Whoever gets this can see it.".into(),
            ),
            ("stays-behind", Some(name), _) if !name.is_empty() && name != "~" => {
                (format!("{name} stays behind"), plain(&warning.text))
            }
            ("stays-behind", ..) => ("Some files stay behind".into(), plain(&warning.text)),
            ("elsewhere", Some(name), _) => (format!("{name} is a link"), plain(&warning.text)),
            ("name", Some(_), _) if path == Some(SETUP) => (
                "Your setup has a name of yours in it".into(),
                plain(&warning.text),
            ),
            ("name", Some(name), _) => (
                format!("{name} has a name of yours in it"),
                plain(&warning.text),
            ),
            ("unencrypted", ..) => (
                "The other files aren’t encrypted".into(),
                "Whoever gets this can read them.".into(),
            ),
            ("unfree", ..) => (
                "Some of the software is unfree".into(),
                plain(&warning.text),
            ),
            (_, Some(name), _) => (name, plain(&warning.text)),
            (_, None, _) => ("Before you share".into(), plain(&warning.text)),
        };
        Caution {
            kind: warning.kind.clone(),
            path: warning.path.clone(),
            title,
            detail,
            left_out: false,
            can_be_left_out: path.is_some_and(|path| path != SETUP)
                && !extra
                && !matches!(warning.kind.as_str(), "stays-behind" | "elsewhere"),
        }
    }

    /// It isn't about something that goes along, only about something that doesn't.
    pub fn is_news(&self) -> bool {
        self.kind == "stays-behind"
    }

    fn same_as(&self, other: &Caution) -> bool {
        self.kind == other.kind && self.path == other.path
    }
}

/// Puts new warnings together with the ones on the list. The order stays, so nothing jumps away under the pointer, and
/// what was left out stays on the list.
pub fn merge_cautions(
    shown: &[Caution],
    new: Vec<Caution>,
    left: &BTreeSet<String>,
) -> Vec<Caution> {
    let is_left = |c: &Caution| c.path.as_ref().is_some_and(|path| left.contains(path));
    let mut new = new;
    let mut list = Vec::new();
    for old in shown {
        match new.iter().position(|c| c.same_as(old)) {
            Some(at) => list.push(new.remove(at)),
            None if is_left(old) => list.push(old.clone()),
            None => {}
        }
    }
    list.append(&mut new);
    for caution in &mut list {
        caution.left_out = is_left(caution);
    }
    list
}

/// Everything for the list, in its order: what to look at, the setup, the files, and what is missing.
pub fn rows(
    form: Form,
    review: &ShareReview,
    cautions: &[Caution],
    left: &BTreeSet<String>,
    setup: Option<&Setup>,
    open: &BTreeSet<String>,
) -> Vec<Row> {
    let files = form.carries_files();
    let mut rows = Vec::new();
    rows.extend(
        review
            .gone
            .iter()
            .map(|path| Row::Gone { path: path.clone() }),
    );
    rows.extend(
        cautions
            .iter()
            // The setup alone carries no file, so there is none to worry about.
            .filter(|c| files || c.path.as_deref().is_none_or(|path| path == SETUP))
            .cloned()
            .map(Row::Warning),
    );
    rows.extend(settings(review).into_iter().map(Row::Setting));
    if files {
        let shared: Vec<&SharedFile> = review
            .files
            .iter()
            .filter(|f| !left.contains(&f.path))
            .collect();
        file_rows(&shared, review, setup, open, &mut rows);
        rows.extend(review.extra.iter().map(|file| Row::File {
            path: file.path.clone(),
            name: plain(words::place(&file.path)),
            detail: format!("{}, just this once", size(file.size)),
            inside: false,
            kind: FileKind::of(&file.path),
        }));
    }
    rows.extend(
        review
            .missing
            .iter()
            .map(|text| Row::Missing { text: plain(text) }),
    );
    rows
}

fn wallpaper_file(review: &ShareReview) -> Option<&SharedFile> {
    let wallpaper = review
        .settings
        .iter()
        .find(|s| s.key == "appearance.wallpaper")?;
    let (_, name) = wallpaper.text.split_once(": ")?;
    // `harbor.jpg, tiled` names the same file.
    let name = name.split(", ").next()?;
    review
        .files
        .iter()
        .find(|f| !f.path.starts_with("~/") && last(&f.path) == name)
}

fn settings(review: &ShareReview) -> Vec<Setting> {
    if review.settings.is_empty() {
        return review
            .setup
            .iter()
            .map(|text| Setting {
                key: String::new(),
                name: plain(text),
                detail: String::new(),
                icon: SettingIcon::Other,
                sensitive: false,
            })
            .collect();
    }
    let picture = wallpaper_file(review).map(|f| f.size);
    let mut list: Vec<(u8, Setting)> = review
        .settings
        .iter()
        // Files are listed one by one.
        .filter(|s| !s.key.starts_with("files."))
        .map(|s| setting(s, picture))
        .collect();
    list.sort_by_key(|(rank, _)| *rank);
    list.into_iter().map(|(_, setting)| setting).collect()
}

/// `Blender` and `App` instead of "Blender installed".
fn setting(said: &Difference, picture: Option<u64>) -> (u8, Setting) {
    let text = plain(&said.text);
    let key = said.key.as_str();
    let (rank, name, detail, icon) = if let Some(app) = key.strip_prefix("software.apps.") {
        let icon = SettingIcon::App(app.into());
        (1, plain(&app_title(app)), "App".into(), icon)
    } else if let Some(pressed) = key.strip_prefix("shortcut.") {
        let pressed = words::keys(pressed);
        let rest = text
            .strip_prefix(&pressed)
            .map(|rest| capital(rest.trim_start()));
        match rest {
            Some(rest) => (2, pressed, rest, SettingIcon::Shortcut),
            None => (2, text, "Shortcut".into(), SettingIcon::Shortcut),
        }
    } else if key.starts_with("services.") {
        match (text.strip_suffix(" on"), text.strip_suffix(" off")) {
            (Some(name), _) => (3, name.into(), "Service".into(), SettingIcon::Service),
            (_, Some(name)) => (3, name.into(), "Service, off".into(), SettingIcon::Service),
            _ => (3, text, "Service".into(), SettingIcon::Service),
        }
    } else if key == "appearance.wallpaper" {
        let name = text
            .split_once(": ")
            .map_or(text.as_str(), |(_, name)| name);
        let detail = match picture {
            Some(bytes) => format!("Wallpaper, {}", size(bytes)),
            None => "Wallpaper".into(),
        };
        (4, name.into(), detail, SettingIcon::Picture)
    } else if let Some(folder) = key.strip_prefix("keep.folders.") {
        let name = plain(words::place(folder));
        (6, name, "Folder to keep".into(), SettingIcon::Folder)
    } else if let Some((name, value)) = text.split_once(": ") {
        (5, name.into(), value.into(), SettingIcon::Other)
    } else {
        (5, text, "Setting".into(), SettingIcon::Other)
    };
    let setting = Setting {
        key: key.into(),
        name,
        detail,
        icon,
        sensitive: said.sensitive,
    };
    (if said.sensitive { 0 } else { rank }, setting)
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The entry of the profile that brings a file along, or else the folder it is in.
fn brought_by(path: &str, setup: Option<&Setup>) -> Option<String> {
    let entries = setup.map(|s| &s.files);
    let outermost = entries
        .into_iter()
        .flatten()
        .filter(|(_, rule)| is_readable(rule))
        .map(|(entry, _)| entry.trim_end_matches('/'))
        .filter(|entry| is_inside(entry, path) || *entry == path)
        .min_by_key(|entry| entry.len());
    if let Some(entry) = outermost {
        return (entry != path).then(|| entry.to_string());
    }
    // Nobody can say yet which entry it is.
    let (first, rest) = path.strip_prefix("~/")?.split_once('/')?;
    (!rest.is_empty()).then(|| format!("~/{first}"))
}

fn is_inside(folder: &str, path: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn is_readable(rule: &FileRule) -> bool {
    rule.include && !rule.encrypted
}

fn file_rows(
    files: &[&SharedFile],
    review: &ShareReview,
    setup: Option<&Setup>,
    open: &BTreeSet<String>,
    rows: &mut Vec<Row>,
) {
    let picture = wallpaper_file(review).map(|f| f.path.as_str());
    let mut single = Vec::new();
    let mut folders: BTreeMap<String, Vec<&SharedFile>> = BTreeMap::new();
    for file in files {
        // The setup itself is already on the list, line by line.
        let known = ["doma.toml", "flake.lock"].contains(&file.path.as_str());
        if known || picture == Some(file.path.as_str()) {
            continue;
        }
        match brought_by(&file.path, setup) {
            Some(folder) => folders.entry(folder).or_default().push(file),
            None => single.push(*file),
        }
    }
    let row = |file: &SharedFile, name: &str, inside: bool| Row::File {
        path: file.path.clone(),
        name: plain(name),
        detail: size(file.size),
        inside,
        kind: FileKind::of(&file.path),
    };
    rows.extend(
        single
            .iter()
            .map(|file| row(file, words::place(&file.path), false)),
    );
    for (folder, files) in folders {
        let bytes: u64 = files.iter().map(|f| f.size).sum();
        let is_open = open.contains(&folder);
        rows.push(Row::Folder {
            name: plain(words::place(&folder)),
            detail: format!(
                "{} in {}",
                size(bytes),
                words::count(files.len(), "file", "files")
            ),
            files: files.len(),
            open: is_open,
            path: folder.clone(),
        });
        if is_open {
            let start = folder.len() + 1;
            rows.extend(
                files
                    .iter()
                    .map(|f| row(f, f.path.get(start..).unwrap_or(&f.path), true)),
            );
        }
    }
}

/// "contract.pdf is encrypted, so it stays behind." Only for files that somebody could expect to go along, because the
/// folder around them does.
pub fn stays_behind(setup: &Setup, extra: &[SharedFile]) -> Option<String> {
    let inside: Vec<String> = setup
        .files
        .iter()
        .filter(|(path, rule)| {
            rule.include
                && rule.encrypted
                && setup
                    .files
                    .iter()
                    .any(|(above, r)| is_readable(r) && above != *path && is_inside(above, path))
                // Just this once, it does go along.
                && !extra.iter().any(|f| f.path == **path || is_inside(path, &f.path))
        })
        .map(|(path, _)| plain(last(path)))
        .collect();
    match inside.len() {
        0 => None,
        1 => Some(format!("{} is encrypted, so it stays behind.", inside[0])),
        _ => Some(format!(
            "{} are encrypted, so they stay behind.",
            and_more(&inside, 2)
        )),
    }
}

/// Whether two reviews list the same things. Their IDs can differ, because one of them knows where the share goes.
pub fn same_content(a: &ShareReview, b: &ShareReview) -> bool {
    a.snapshot == b.snapshot
        && a.setup == b.setup
        && a.files == b.files
        && a.extra == b.extra
        && a.missing == b.missing
        && a.gone == b.gone
        // Encryption of the other files is the only warning that hangs on more than the content.
        && a.warnings == b.warnings
}
