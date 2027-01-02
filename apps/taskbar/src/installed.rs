//! Finds the apps that are installed, by their
//! [desktop files](https://specifications.freedesktop.org/desktop-entry-spec/latest/), and their icons.

use crate::model::apps::{App, Catalog, Icon, Kind};
use crate::model::programs::Group;
use crate::model::{Recent, plain};
use crate::program::{Came, Unknown};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Where to look.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// Folders with `applications/` and `icons/` in them, the most important first.
    data: Vec<PathBuf>,
    /// Folders with programs.
    programs: Vec<PathBuf>,
    /// Which names to prefer, the best first: `de_AT`, `de`.
    languages: Vec<String>,
    /// The programs of the build that this one belongs to.
    own: Option<PathBuf>,
}

/// What [`Places::as_of`] says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AsOf(Vec<Option<(PathBuf, Option<SystemTime>)>>);

/// An app that somebody can open files with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    pub app: App,
    /// The MIME types that it names itself.
    pub kinds: Vec<String>,
    /// Whether it does anything with a file.
    pub takes_files: bool,
    pub in_terminal: bool,
}

/// What an app starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starts {
    /// Where its program was found, mostly a link.
    pub program: Result<PathBuf, Unknown>,
    /// What the app says about itself.
    pub about: String,
    pub came: Came,
}

impl Places {
    pub fn from_environment(get: impl Fn(&str) -> Option<OsString>) -> Places {
        let list = |name: &str| -> Vec<PathBuf> {
            let all = get(name).unwrap_or_default();
            std::env::split_paths(&all)
                .filter(|path| path.is_absolute())
                .collect()
        };
        let mut data = list("XDG_DATA_HOME");
        data.truncate(1);
        if data.is_empty()
            && let Some(home) = get("HOME")
        {
            data.push(PathBuf::from(home).join(".local/share"));
        }
        let shared = list("XDG_DATA_DIRS");
        if shared.is_empty() {
            data.extend(["/usr/local/share".into(), "/usr/share".into()]);
        } else {
            data.extend(shared);
        }
        let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| get(name).filter(|value| !value.is_empty()))
            .and_then(|value| value.into_string().ok())
            .unwrap_or_default();
        Places {
            data,
            programs: list("PATH"),
            languages: languages(&language),
            own: doma_beside::build().map(|build| build.join("bin")),
        }
    }

    /// Folders with `applications/`, `icons/` and `mime/` in them, the most important first.
    pub fn data(&self) -> &[PathBuf] {
        &self.data
    }

    /// Everything that has a desktop file. Reads the disk, so it belongs beside the interface.
    pub fn read(&self) -> Catalog {
        let mut missing = Vec::new();
        for app in Catalog::own_apps() {
            if self.own_program(&app.id).is_none() {
                missing.push(app.id);
            }
        }
        let apps = self.each(|id, path| {
            let entry = self.entry(path)?;
            let has_program = self.named(id, path, &entry.exec).program.is_ok();
            Some((self.app(id, entry), has_program))
        });
        let without = apps.iter().filter(|(_, has_program)| !has_program);
        missing.extend(without.map(|(app, _)| app.id.clone()));
        Catalog::new(apps.into_iter().map(|(app, _)| app).collect())
            .on_a_drive(doma_platform::drives::brings_doma())
            .without_program(missing)
    }

    /// Where the lists of apps are and when they have changed. For as long as this is the same, so is what
    /// [`read`](Places::read) finds. It takes a moment, and reading takes much longer.
    ///
    /// The set of apps is a folder in the store, and another set is another folder. So the time alone says nothing.
    pub fn as_of(&self) -> AsOf {
        let folders = self.data.iter().map(|data| {
            let folder = data.join("applications").canonicalize().ok()?;
            let time = std::fs::metadata(&folder).ok()?.modified().ok();
            Some((folder, time))
        });
        AsOf(folders.collect())
    }

    /// The same apps by what they open. Reads the disk, too.
    pub fn openers(&self) -> Vec<Opener> {
        self.each(|id, path| {
            let mut entry = self.entry(path)?;
            Some(Opener {
                kinds: std::mem::take(&mut entry.kinds),
                takes_files: entry.takes_files,
                in_terminal: entry.in_terminal,
                app: self.app(id, entry),
            })
        })
    }

    fn each<T>(&self, make: impl Fn(&str, &Path) -> Option<T>) -> Vec<T> {
        let mut found: BTreeMap<String, Option<T>> = BTreeMap::new();
        for data in &self.data {
            let folder = data.join("applications");
            let mut files = Vec::new();
            desktop_files(&folder, 0, &mut files);
            for path in files {
                let Some(id) = path
                    .strip_prefix(&folder)
                    .ok()
                    .and_then(|path| path.to_str())
                    .and_then(|path| path.strip_suffix(".desktop"))
                    .map(|path| path.replace('/', "-"))
                else {
                    continue;
                };
                // The first one counts, even if all it says is that the app is hidden.
                found.entry(id).or_insert_with_key(|id| make(id, &path));
            }
        }
        found.into_values().flatten().collect()
    }

    /// What the app with this ID starts: one of Doma's own, or one with a desktop file. Reads the disk, too.
    pub fn starts(&self, id: &str) -> Option<Starts> {
        let entry = self.each(|known, path| (known == id).then(|| path.to_owned()));
        let entry = entry.into_iter().next().and_then(|path| {
            let entry = Entry::read(&read(&path)?, &self.languages)?;
            let exec = match Came::of(id, &path) {
                Some(Came::Download(_) | Came::Flathub(_)) => entry
                    .doma_exec
                    .as_deref()
                    .filter(|exec| !exec.is_empty())
                    .unwrap_or(&entry.exec),
                _ => &entry.exec,
            };
            Some(Starts {
                about: entry.about,
                ..self.named(id, &path, exec)
            })
        });
        if Catalog::own(id).is_none() {
            return entry;
        }
        Some(Starts {
            program: self.own_program(id).ok_or(Unknown::Missing),
            about: entry.map(|entry| entry.about).unwrap_or_default(),
            came: Came::Usual,
        })
    }

    /// What the entry in this file starts, by its ID and its command.
    fn named(&self, id: &str, path: &Path, exec: &str) -> Starts {
        let came = Came::of(id, path);
        let program = match (&came, words(exec)) {
            (Some(came), Some(words)) => came.program(&words, |name| self.program(name)),
            (Some(_), None) => Err(Unknown::NoCommand),
            (None, _) => Err(Unknown::Missing),
        };
        Starts {
            program,
            about: String::new(),
            came: came.unwrap_or_default(),
        }
    }

    /// Where the program of one of Doma's own apps is: in the build that runs here, or where any other is.
    pub fn own_program(&self, id: &str) -> Option<PathBuf> {
        let name = format!("doma-{id}");
        let own = self.own.as_ref().map(|own| own.join(&name));
        own.filter(|own| own.is_file())
            .or_else(|| self.program(&name))
    }

    /// Where the program with this name is, as whoever starts it finds it.
    pub(crate) fn program(&self, name: &str) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(PathBuf::from(name)).filter(|path| path.is_file());
        }
        // The session manager starts nothing that is named from where it stands.
        let is_name = !name.is_empty() && !name.contains('/');
        let mut places = self.programs.iter().map(|folder| folder.join(name));
        places.find(|path| is_name && path.is_file())
    }

    /// The files that were opened last. Reads the disk as well.
    pub fn recent(&self) -> Vec<Recent> {
        let Some(own) = self.data.first() else {
            return Vec::new();
        };
        let files = doma_platform::recent::read(own, MOST_RECENT).into_iter();
        files
            .filter_map(|file| {
                Some(Recent {
                    name: file.path.file_name()?.to_string_lossy().into_owned(),
                    path: file.path.to_str()?.to_owned(),
                    icon: icon_for(&file.mime),
                })
            })
            .collect()
    }

    fn entry(&self, path: &Path) -> Option<Entry> {
        let entry = Entry::read(&read(path)?, &self.languages)?;
        let needs = entry.only_with.as_ref();
        needs
            .is_none_or(|program| self.has(program))
            .then_some(entry)
    }

    fn app(&self, id: &str, entry: Entry) -> App {
        App {
            icon: self.app_icon(id, entry.icon.as_deref()),
            id: id.to_owned(),
            name: entry.name,
            class: entry.class,
            hidden: entry.hidden,
            kind: entry.kind,
            group: entry.group,
        }
    }

    fn has(&self, program: &str) -> bool {
        if program.starts_with('/') {
            return Path::new(program).exists();
        }
        self.programs
            .iter()
            .any(|folder| folder.join(program).exists())
    }

    /// Doma has drawings of its own for well-known apps, in the same hand as everything else.
    fn app_icon(&self, id: &str, name: Option<&str>) -> Icon {
        // Some IDs end like the name of the file does: `org.telegram.desktop`.
        let last = |id: &str| {
            let id = id.strip_suffix(".desktop").unwrap_or(id);
            id.rsplit('.').next().unwrap_or(id).to_lowercase()
        };
        let known = |wanted: &str| {
            doma_look::icon_names()
                .find(|icon| *icon == wanted)
                .map(Icon::look)
        };
        known(&last(id))
            .or_else(|| known(&last(name?)))
            .or_else(|| self.icon(name?, None).map(Icon::File))
            .unwrap_or_else(|| Icon::look("app"))
    }

    /// The file for the name of an icon. `folder` is one that an app brings itself.
    pub fn icon(&self, name: &str, folder: Option<&Path>) -> Option<PathBuf> {
        if name.starts_with('/') {
            return picture(Path::new(name));
        }
        // Anything else that isn't a plain name could lead out of the folders.
        if name.is_empty() || name.contains('/') || name.contains('\0') || name.starts_with('.') {
            return None;
        }
        // Some put the ending into the name.
        let name = ENDINGS
            .iter()
            .find_map(|ending| name.strip_suffix(ending)?.strip_suffix('.'))
            .unwrap_or(name);
        let in_folder = |folder: &Path| {
            ENDINGS
                .iter()
                .find_map(|ending| picture(&folder.join(format!("{name}.{ending}"))))
        };
        let in_theme = |icons: &Path| {
            THEMES.iter().find_map(|theme| {
                let theme = icons.join(theme);
                // Most don't exist, and one look saves dozens.
                theme.is_dir().then_some(())?;
                SIZES.iter().find_map(|size| {
                    let size = theme.join(size);
                    size.is_dir().then_some(())?;
                    KINDS.iter().find_map(|kind| in_folder(&size.join(kind)))
                })
            })
        };
        folder
            .and_then(|own| in_folder(own).or_else(|| in_theme(own)))
            .or_else(|| {
                self.data
                    .iter()
                    .find_map(|data| in_theme(&data.join("icons")))
            })
            .or_else(|| {
                self.data
                    .iter()
                    .find_map(|data| in_folder(&data.join("pixmaps")))
            })
    }
}

/// The icon for a kind of file.
pub fn icon_for(mime: &str) -> &'static str {
    let (kind, more) = mime.split_once('/').unwrap_or((mime, ""));
    match (kind, more) {
        ("text", _) | (_, "json" | "toml" | "xml" | "yaml" | "x-shellscript") => "text",
        ("image", _) => "image",
        ("audio", _) => "audio",
        ("video", _) => "video",
        ("model", _) | (_, "x-blender") => "model",
        (_, "pdf") => "pdf",
        (_, more) if more.contains("spreadsheet") || more.contains("excel") => "sheet",
        (_, more) if more.contains("presentation") => "slides",
        (_, more) if more.contains("text") || more.contains("word") => "document",
        (_, more) if ["zip", "tar", "compress"].iter().any(|a| more.contains(a)) => "archive",
        _ => "file",
    }
}

/// So many recent files are in the menu.
const MOST_RECENT: usize = 15;
const ENDINGS: [&str; 2] = ["svg", "png"];
const THEMES: [&str; 2] = ["hicolor", "Adwaita"];
/// The best for something 16 to 48 pixels large first.
const SIZES: [&str; 13] = [
    "scalable", "48x48", "64x64", "32x32", "128x128", "96x96", "72x72", "256x256", "512x512",
    "24x24", "22x22", "16x16", "symbolic",
];
const KINDS: [&str; 5] = ["apps", "status", "panel", "devices", "legacy"];
/// Larger files aren't icons.
const MOST_BYTES: u64 = 4 << 20;

fn picture(path: &Path) -> Option<PathBuf> {
    let ending = path.extension()?.to_str()?;
    let file = std::fs::metadata(path).ok()?;
    (ENDINGS.contains(&ending) && file.is_file() && file.len() <= MOST_BYTES)
        .then(|| path.to_owned())
}

fn read(path: &Path) -> Option<String> {
    let file = std::fs::metadata(path).ok()?;
    (file.is_file() && file.len() <= 1 << 20)
        .then(|| std::fs::read(path).ok())?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn desktop_files(folder: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ending| ending == "desktop") {
            files.push(path);
        } else if depth < 4 && path.is_dir() {
            // Links are followed, because on NixOS every entry is one. The depth ends any circle.
            desktop_files(&path, depth + 1, files);
        }
    }
}

/// `de_AT.UTF-8@euro` → `de_AT@euro`, `de_AT`, `de@euro`, `de`.
fn languages(value: &str) -> Vec<String> {
    let (value, modifier) = match value.split_once('@') {
        Some((value, modifier)) => (value, Some(modifier)),
        None => (value, None),
    };
    let value = value.split('.').next().unwrap_or_default();
    if value.is_empty() || value == "C" || value == "POSIX" {
        return Vec::new();
    }
    let short = value.split('_').next().unwrap_or(value);
    let mut all = Vec::new();
    for language in [value, short] {
        if let Some(modifier) = modifier {
            all.push(format!("{language}@{modifier}"));
        }
        if !all.iter().any(|other| other == language) {
            all.push(language.to_owned());
        }
    }
    all
}

#[derive(Debug, Default, PartialEq)]
struct Entry {
    name: String,
    icon: Option<String>,
    class: Option<String>,
    /// The app is only there if this program is.
    only_with: Option<String>,
    hidden: bool,
    kind: Option<Kind>,
    group: Option<Group>,
    kinds: Vec<String>,
    takes_files: bool,
    in_terminal: bool,
    exec: String,
    doma_exec: Option<String>,
    /// A few words about the app, without a language.
    about: String,
}

impl Entry {
    /// `None` if it isn't an app, or was taken out.
    fn read(text: &str, languages: &[String]) -> Option<Entry> {
        let mut entry = Entry::default();
        let mut inside = false;
        let mut is_app = false;
        // Lower is better. The name without a language comes last.
        let mut best = usize::MAX;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line == "[Desktop Entry]";
                continue;
            }
            let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let yes = value == "true";
            match key {
                "Type" => is_app = value == "Application",
                "Hidden" if yes => return None,
                "NoDisplay" => entry.hidden |= yes,
                // Made for one other desktop, or not for this one.
                "OnlyShowIn" => entry.hidden |= !value.split(';').any(|name| name == "Doma"),
                "NotShowIn" => entry.hidden |= value.split(';').any(|name| name == "Doma"),
                "Categories" => {
                    entry.group = Group::of(value);
                    entry.kind = value.split(';').find_map(|name| match name {
                        "WebBrowser" => Some(Kind::Browser),
                        _ => None,
                    });
                }
                "MimeType" => {
                    let kinds = value.split(';').map(str::trim);
                    entry.kinds = kinds
                        .filter(|kind| !kind.is_empty())
                        .map(String::from)
                        .collect();
                }
                "Exec" => entry.exec = unescape(value),
                "X-Doma-Exec" => entry.doma_exec = Some(unescape(value)),
                "Terminal" => entry.in_terminal = yes,
                "Comment" => entry.about = plain(&unescape(value), 200),
                "GenericName" if entry.about.is_empty() => {
                    entry.about = plain(&unescape(value), 200);
                }
                "Icon" => entry.icon = Some(unescape(value)).filter(|icon| !icon.is_empty()),
                "StartupWMClass" => entry.class = Some(unescape(value)).filter(|c| !c.is_empty()),
                "TryExec" => entry.only_with = Some(unescape(value)).filter(|p| !p.is_empty()),
                _ => {
                    let language = match key.strip_prefix("Name") {
                        Some("") => languages.len(),
                        Some(rest) => {
                            let language = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']'));
                            match languages.iter().position(|l| Some(l.as_str()) == language) {
                                Some(place) => place,
                                None => continue,
                            }
                        }
                        None => continue,
                    };
                    if language < best {
                        best = language;
                        entry.name = plain(&unescape(value), 60);
                    }
                }
            }
        }
        // `%f`, `%F`, `%u` and `%U` stand for files and addresses.
        let exec = entry
            .doma_exec
            .as_deref()
            .filter(|exec| !exec.is_empty())
            .unwrap_or(&entry.exec);
        let codes = ["%f", "%F", "%u", "%U"];
        entry.takes_files = codes.iter().any(|code| exec.contains(code));
        (is_app && !entry.name.is_empty()).then_some(entry)
    }
}

/// The words of a command, split as the session manager does that. `None` if a quote never ends.
fn words(exec: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut letters = exec.chars();
    while let Some(c) = letters.next() {
        match c {
            ' ' | '\t' | '\n' => words.extend(word.take()),
            '"' => loop {
                let word = word.get_or_insert_default();
                match letters.next()? {
                    '"' => break,
                    '\\' => word.push(letters.next()?),
                    c => word.push(c),
                }
            },
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Some(words)
}

fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut letters = value.chars();
    while let Some(c) = letters.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match letters.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn places(root: &Path, language: &str) -> Places {
        Places::from_environment(|name| {
            Some(match name {
                "XDG_DATA_HOME" => root.join("own").into(),
                "XDG_DATA_DIRS" => std::env::join_paths([
                    root.join("system"),
                    root.join("more"),
                    "relative".into(),
                ])
                .unwrap(),
                "PATH" => root.join("bin").into(),
                "LANG" => language.into(),
                _ => return None,
            })
        })
    }

    #[test]
    fn says_what_an_entry_starts() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let entry = root.join("system/applications/brush.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=Paint\nGenericName=Pictures\nExec=env A=b \"brush\" --new %F\n[Desktop Action new]\nExec=other\n";
        write(entry, text);
        write(root.join("bin/brush"), "");
        let starts = places(root, "C").starts("brush").unwrap();
        assert_eq!(starts.program, Ok(root.join("bin/brush")));
        assert_eq!(starts.about, "Pictures");
        assert_eq!(places(root, "C").starts("nothing"), None);
    }

    #[test]
    fn finds_apps_with_their_names_and_icons() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let app = |place: &str, id: &str, text: &str| {
            write(
                root.join(place)
                    .join("applications")
                    .join(format!("{id}.desktop")),
                &format!(
                    "[Desktop Entry]\nType=Application\n{text}\n[Desktop Action new]\nName=New window\n"
                ),
            );
        };
        app(
            "system",
            "org.mozilla.firefox",
            "Name=Firefox Web Browser\nName[de]=Firefox-Webbrowser\nIcon=firefox\nStartupWMClass=firefox\nCategories=Network;WebBrowser;",
        );
        app("system", "example", "Name=Example\\sapp\nIcon=example");
        app("system", "org.telegram.desktop", "Name=Telegram");
        app("more", "example", "Name=Not this one");
        app("system", "helper", "Name=Opens addresses\nNoDisplay=true");
        app("system", "gnome-only", "Name=For GNOME\nOnlyShowIn=GNOME;");
        app("system", "removed", "Name=Removed");
        app("own", "removed", "Name=Removed\nHidden=true");
        app("system", "there", "Name=There\nTryExec=there");
        app("system", "missing", "Name=Missing\nTryExec=missing");
        app("system", "sub/folder", "Name=In a folder");
        app("system", "broken", "Exec=no name");
        write(
            root.join("system/applications/link.desktop"),
            "[Desktop Entry]\nType=Link\nName=A link\n",
        );
        write(root.join("bin/there"), "");
        write(
            root.join("system/icons/hicolor/16x16/apps/example.png"),
            "small",
        );
        write(
            root.join("more/icons/hicolor/48x48/apps/example.png"),
            "large",
        );

        let catalog = places(root, "de_AT.UTF-8").read();
        let found: Vec<_> = catalog
            .installed()
            .map(|app| (app.id.as_str(), app.name.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("example", "Example app"),
                ("org.mozilla.firefox", "Firefox-Webbrowser"),
                ("sub-folder", "In a folder"),
                ("org.telegram.desktop", "Telegram"),
                ("there", "There"),
            ]
        );
        assert_eq!(catalog.quick()[1].id, "org.mozilla.firefox");
        assert_eq!(catalog.of_window("helper").name, "Opens addresses");
        assert_eq!(catalog.of_window("firefox").icon, Icon::look("firefox"));
        let telegram = catalog.of_window("org.telegram.desktop");
        assert_eq!(telegram.icon, Icon::look("telegram"));
        let groups: Vec<_> = catalog.installed().filter_map(|app| app.group).collect();
        assert_eq!(groups, [Group::Internet], "only Firefox says what it is");
        assert_eq!(
            catalog.of_window("example").icon,
            Icon::File(root.join("system/icons/hicolor/16x16/apps/example.png")),
            "the folder that comes first counts"
        );
        assert_eq!(catalog.of_window("there").icon, Icon::look("app"));
    }

    #[test]
    fn the_name_of_an_icon_never_leads_out_of_its_folders() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root.join("secret.png"), "x");
        write(root.join("own-theme/tray.png"), "x");
        write(root.join("own-theme/hicolor/22x22/status/away.svg"), "x");
        write(root.join("system/pixmaps/old.png"), "x");
        write(root.join("system/pixmaps/old.xpm"), "x");
        let places = places(root, "");
        let own = root.join("own-theme");
        let find = |name: &str| places.icon(name, Some(&own));
        assert_eq!(find("tray"), Some(own.join("tray.png")));
        assert_eq!(find("tray.png"), Some(own.join("tray.png")));
        assert_eq!(
            find("away"),
            Some(own.join("hicolor/22x22/status/away.svg"))
        );
        assert_eq!(find("old"), Some(root.join("system/pixmaps/old.png")));
        for bad in ["../secret", "", "..", "a/b", "nothing", "a\0b"] {
            assert_eq!(find(bad), None, "{bad:?}");
        }
        let absolute = root.join("secret.png");
        assert_eq!(find(absolute.to_str().unwrap()), Some(absolute));
        assert_eq!(find("/etc/passwd"), None, "not a picture");
    }

    #[test]
    fn prefers_the_language_that_fits_best() {
        let name = |language: &str| {
            let text = "[Desktop Entry]\nType=Application\nName[pt]=c\nName[pt_BR]=d\nName=a\nName[sr@latin]=e\n";
            Entry::read(text, &languages(language)).unwrap().name
        };
        assert_eq!(name("C.UTF-8"), "a");
        assert_eq!(name("en_US.UTF-8"), "a");
        assert_eq!(name("pt_BR.UTF-8"), "d");
        assert_eq!(name("pt_PT.UTF-8"), "c");
        assert_eq!(name("sr_RS.UTF-8@latin"), "e");
    }

    #[test]
    fn nonsense_is_not_an_app() {
        for text in [
            "",
            "[Desktop Entry]",
            "Type=Application\nName=x",
            "[Desktop Entry]\nName=x\n=\n\\",
        ] {
            assert_eq!(Entry::read(text, &[]), None, "{text:?}");
        }
        assert_eq!(unescape("a\\\\b\\"), "a\\b");
    }
}
