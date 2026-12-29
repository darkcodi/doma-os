//! Finding third-party apps, by the name they have in the profile or by their desktop file.
//!
//! The file format is the [Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Where to look.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// Folders with `applications/` in them, the most important first.
    pub data: Vec<PathBuf>,
    /// Folders with programs, the most important first.
    pub programs: Vec<PathBuf>,
    pub home: PathBuf,
    /// Where the lists can be that say which app somebody has chosen for what, see [`doma_bus::handler::LISTS`].
    pub settings: Vec<PathBuf>,
}

impl Places {
    pub fn from_environment(get: impl Fn(&str) -> Option<OsString>, home: &Path) -> Self {
        let list = |value: Option<OsString>| -> Vec<PathBuf> {
            value
                .map(|value| {
                    std::env::split_paths(&value)
                        .filter(|path| path.is_absolute())
                        .collect()
                })
                .unwrap_or_default()
        };
        let own = list(get("XDG_DATA_HOME"))
            .into_iter()
            .next()
            .unwrap_or_else(|| home.join(".local/share"));
        let mut data = vec![own];
        let shared = list(get("XDG_DATA_DIRS"));
        if shared.is_empty() {
            data.extend(["/usr/local/share".into(), "/usr/share".into()]);
        } else {
            data.extend(shared);
        }
        Places {
            data,
            programs: list(get("PATH")),
            home: home.to_owned(),
            settings: list(get("XDG_CONFIG_HOME"))
                .into_iter()
                .take(1)
                .chain([home.join(".config")])
                .chain(list(get("XDG_CONFIG_DIRS")))
                .chain(["/etc/xdg".into()])
                .collect(),
        }
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        let is_program = |path: &Path| {
            std::fs::metadata(path)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        };
        if name.is_empty() {
            None
        } else if name.contains('/') {
            Some(PathBuf::from(name)).filter(|path| path.is_absolute() && is_program(path))
        } else {
            self.programs
                .iter()
                .map(|folder| folder.join(name))
                .find(|path| is_program(path))
        }
    }

    /// Expands `~/`, which is how Doma's programs write paths in the home folder.
    pub fn expand(&self, file: &str) -> OsString {
        match file.strip_prefix("~/") {
            Some(rest) => self.home.join(rest).into(),
            None if file == "~" => self.home.clone().into(),
            None => file.into(),
        }
    }
}

/// A program to start.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub folder: Option<PathBuf>,
}

/// Finds out how to start `app` with these files. More than one result means that the app takes one file at a time.
///
/// `app` is the ID of a desktop file, or a name from `software.apps`. That is a package's name in nixpkgs, which usually is
/// also the last part of the ID or the name of the program.
pub fn find(app: &str, files: &[String], places: &Places) -> Result<Vec<Launch>, String> {
    let missing = || format!("\"{app}\" isn't installed, so it can't be opened.");
    if app.is_empty() || app.contains('/') || app.starts_with('.') {
        return Err(missing());
    }
    let entries = entries(places);
    let wanted = doma_bus::handler::desktop_id(app);
    let last = |id: &str| id.rsplit('.').next().unwrap_or(id).to_lowercase();
    let found = entries
        .get(app)
        .or_else(|| entries.get(wanted))
        .or_else(|| {
            entries
                .iter()
                .find(|(id, _)| last(id) == wanted.to_lowercase())
                .map(|(_, entry)| entry)
        })
        .or_else(|| {
            let runs = |entry: &&Entry| {
                let program = split(&entry.exec).ok()?.into_iter().next()?;
                Some(Path::new(&program).file_name()? == OsStr::new(wanted))
            };
            // One that shows in Search is the app itself. The others are helpers, such as for opening an address.
            let mut same: Vec<&Entry> =
                entries.values().filter(|e| runs(e) == Some(true)).collect();
            same.sort_by_key(|entry| entry.no_display);
            same.into_iter().next()
        });
    let files: Vec<OsString> = files.iter().map(|file| places.expand(file)).collect();
    match found {
        // No terminal takes a folder as a file. It starts in it instead.
        Some(entry) if entry.is_terminal && files.len() == 1 && Path::new(&files[0]).is_dir() => {
            let mut launches = entry.launch(app, &[], places)?;
            for launch in &mut launches {
                launch.folder = Some(PathBuf::from(&files[0]));
            }
            Ok(launches)
        }
        Some(entry) => entry.launch(app, &files, places),
        None => places
            .program(wanted)
            .map(|program| {
                vec![Launch {
                    program,
                    arguments: files,
                    folder: None,
                }]
            })
            .ok_or_else(missing),
    }
}

#[derive(Debug, Clone, Default)]
struct Entry {
    path: PathBuf,
    name: String,
    icon: Option<String>,
    exec: String,
    folder: Option<PathBuf>,
    /// It has to run in a terminal.
    terminal: bool,
    /// It is one.
    is_terminal: bool,
    categories: Vec<String>,
    /// Kinds of files, and of addresses as `x-scheme-handler/mailto`.
    handles: Vec<String>,
    no_display: bool,
}

/// By its program, because another calculator can have the same last part in its ID.
const CALCULATOR: &str = "doma-calculator";

/// Apps that some keyboards have a key for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Browser,
    Mail,
    Music,
    Calendar,
    Calculator,
}

impl Kind {
    /// By the names in `setup.rs`.
    pub fn named(name: &str) -> Option<Kind> {
        Some(match name {
            "browser" => Kind::Browser,
            "mail" => Kind::Mail,
            "music" => Kind::Music,
            "calendar" => Kind::Calendar,
            "calculator" => Kind::Calculator,
            _ => return None,
        })
    }

    /// The kind of file or address that such an app is chosen for, and the category of its desktop file. An app needs only one
    /// of them. A film player also plays music, but nobody means it with that key, so the category has to say it there.
    fn signs(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Kind::Browser => (Some("x-scheme-handler/https"), None),
            Kind::Mail => (Some("x-scheme-handler/mailto"), None),
            Kind::Music => (None, Some("Music")),
            Kind::Calendar => (Some("text/calendar"), Some("Calendar")),
            // Doma has its own, see [`of_kind`].
            Kind::Calculator => (None, None),
        }
    }
}

/// Prefer the chosen app, then Doma Mail for the Mail key, then a visible app. The calculator is always Doma's own.
/// `None` if there is no such app.
pub fn of_kind(kind: Kind, places: &Places) -> Option<String> {
    if kind == Kind::Calculator {
        let is_there = find(CALCULATOR, &[], places).is_ok();
        return is_there.then(|| CALCULATOR.to_owned());
    }
    let entries = entries(places);
    let (handles, category) = kind.signs();
    let fits = |entry: &Entry| {
        handles.is_some_and(|kind| entry.handles.iter().any(|one| one == kind))
            || category.is_some_and(|name| entry.categories.iter().any(|one| one == name))
    };
    let folders = places.data.iter().map(|data| data.join("applications"));
    let lists = places.settings.iter().cloned().chain(folders);
    let chosen = handles.and_then(|kind| {
        lists
            .flat_map(|folder| doma_bus::handler::LISTS.map(|list| folder.join(list)))
            .filter_map(|list| std::fs::read_to_string(list).ok())
            .find_map(|text| chosen(&text, kind, &entries))
    });
    let shown = || {
        let mut fitting = entries
            .iter()
            .filter(|(_, entry)| fits(entry) && !entry.no_display);
        fitting.next().map(|(id, _)| id.clone())
    };
    chosen
        .or_else(|| {
            // Mail reads an inbox and replies. It cannot handle a mailto link.
            (kind == Kind::Mail && places.program("doma-mail").is_some()).then(|| "mail".into())
        })
        .or_else(shown)
}

/// The first installed app that a `mimeapps.list` has for this.
fn chosen(list: &str, kind: &str, entries: &BTreeMap<String, Entry>) -> Option<String> {
    let lines = list
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Default Applications]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    lines
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| key.trim() == kind)
        .flat_map(|(_, apps)| apps.split(';'))
        .map(|app| doma_bus::handler::desktop_id(app.trim()))
        .find(|app| entries.contains_key(*app))
        .map(str::to_owned)
}

/// Every app by the ID of its desktop file, without `.desktop`.
fn entries(places: &Places) -> BTreeMap<String, Entry> {
    let mut found: BTreeMap<String, Option<Entry>> = BTreeMap::new();
    for folder in &places.data {
        let folder = folder.join("applications");
        let mut files = Vec::new();
        list(&folder, 0, &mut files);
        for path in files {
            let Ok(relative) = path.strip_prefix(&folder) else {
                continue;
            };
            let Some(id) = relative
                .to_str()
                .and_then(|name| name.strip_suffix(".desktop"))
            else {
                continue;
            };
            // The first one counts, even if it says that the app is hidden.
            found
                .entry(id.replace('/', "-"))
                .or_insert_with(|| Entry::read(&path, places));
        }
    }
    found
        .into_iter()
        .filter_map(|(id, entry)| Some((id, entry?)))
        .collect()
}

fn list(folder: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        // Links are followed, because on NixOS every entry is one. The depth ends any circle.
        if path.is_dir() {
            if depth < 4 {
                list(&path, depth + 1, files);
            }
        } else if path.extension() == Some(OsStr::new("desktop")) {
            files.push(path);
        }
    }
}

/// The parts of a list such as `Audio;Music;`.
fn parts(list: &str) -> Vec<String> {
    let parts = list.split(';').map(str::trim);
    parts
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Entry {
    fn read(path: &Path, places: &Places) -> Option<Entry> {
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        let mut entry = Entry {
            path: path.to_owned(),
            ..Entry::default()
        };
        let mut inside = false;
        let mut is_app = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line == "[Desktop Entry]";
                continue;
            }
            let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
                continue;
            };
            let value = value.trim_start();
            match key.trim_end() {
                "Type" => is_app = value == "Application",
                "Name" => entry.name = unescape(value),
                "Icon" => entry.icon = Some(unescape(value)),
                "Exec" => entry.exec = unescape(value),
                "Path" if !value.is_empty() => entry.folder = Some(unescape(value).into()),
                "Terminal" => entry.terminal = value == "true",
                "NoDisplay" => entry.no_display = value == "true",
                "Categories" => {
                    entry.categories = parts(value);
                    entry.is_terminal =
                        entry.categories.iter().any(|one| one == "TerminalEmulator");
                }
                "MimeType" => entry.handles = parts(value),
                "Hidden" if value == "true" => return None,
                "TryExec" => {
                    places.program(&unescape(value))?;
                }
                _ => {}
            }
        }
        (is_app && !entry.exec.is_empty()).then_some(entry)
    }

    fn launch(
        &self,
        app: &str,
        files: &[OsString],
        places: &Places,
    ) -> Result<Vec<Launch>, String> {
        let broken = || {
            format!(
                "\"{app}\" can't be opened, because {} has a mistake in its Exec line.",
                self.path.display()
            )
        };
        let words = split(&self.exec).map_err(|()| broken())?;
        let one_by_one = words.iter().any(|word| word == "%f" || word == "%u");
        let groups: Vec<&[OsString]> = if one_by_one && files.len() > 1 {
            files.chunks(1).collect()
        } else {
            vec![files]
        };
        groups
            .into_iter()
            .map(|files| {
                let mut words = self.fill_in(&words, files).into_iter();
                let first = words.next().ok_or_else(broken)?;
                let first = first.to_str().ok_or_else(broken)?;
                let program = places.program(first).ok_or_else(|| {
                    format!("\"{app}\" can't be opened, because the program {first} is missing.")
                })?;
                let mut launch = Launch {
                    program,
                    arguments: words.collect(),
                    folder: self.folder.clone().filter(|folder| folder.is_dir()),
                };
                if self.terminal {
                    let terminal = places.program("xdg-terminal-exec").ok_or_else(|| {
                        format!("\"{app}\" runs in a terminal, and there is none to open it in.")
                    })?;
                    launch.arguments.insert(0, launch.program.into());
                    launch.program = terminal;
                }
                Ok(launch)
            })
            .collect()
    }

    /// Replaces the codes such as `%U`.
    fn fill_in(&self, words: &[String], files: &[OsString]) -> Vec<OsString> {
        let mut filled = Vec::new();
        let mut took_files = false;
        for word in words {
            match word.as_str() {
                "%f" | "%u" => {
                    took_files = true;
                    filled.extend(files.first().cloned());
                }
                "%F" | "%U" => {
                    took_files = true;
                    filled.extend(files.iter().cloned());
                }
                "%i" => {
                    if let Some(icon) = self.icon.as_ref().filter(|icon| !icon.is_empty()) {
                        filled.extend(["--icon".into(), icon.into()]);
                    }
                }
                word => {
                    let mut text = OsString::new();
                    let mut characters = word.chars();
                    while let Some(c) = characters.next() {
                        if c != '%' {
                            text.push(c.to_string());
                            continue;
                        }
                        match characters.next() {
                            Some('%') => text.push("%"),
                            Some('c') => text.push(&self.name),
                            Some('k') => text.push(&self.path),
                            Some('f' | 'u') => {
                                took_files = true;
                                if let Some(file) = files.first() {
                                    text.push(file);
                                }
                            }
                            // Codes that nobody uses any more stand for nothing.
                            _ => {}
                        }
                    }
                    filled.push(text);
                }
            }
        }
        if !took_files {
            filled.extend(files.iter().cloned());
        }
        filled
    }
}

/// The escapes that every value can have.
fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(c) = characters.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match characters.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some('\\') => text.push('\\'),
            Some(other) => text.extend(['\\', other]),
            None => text.push('\\'),
        }
    }
    text
}

/// Splits an Exec line into words. No shell is involved, so nothing else in it has a meaning.
fn split(exec: &str) -> Result<Vec<String>, ()> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut characters = exec.chars();
    while let Some(c) = characters.next() {
        match c {
            ' ' | '\t' | '\n' => words.extend(word.take()),
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match characters.next().ok_or(())? {
                        '"' => break,
                        '\\' => word.push(characters.next().ok_or(())?),
                        c => word.push(c),
                    }
                }
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if words.is_empty() {
        return Err(());
    }
    Ok(words)
}

/// A file as the address that `org.freedesktop.Application` expects. Addresses stay as they are.
pub fn to_address(file: &OsStr) -> String {
    use std::os::unix::ffi::OsStrExt;
    if !file.as_bytes().starts_with(b"/") {
        return file.to_string_lossy().into_owned();
    }
    let mut address = String::from("file://");
    for &byte in file.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            address.push(byte as char);
        } else {
            address.push_str(&format!("%{byte:02X}"));
        }
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Installed {
        folder: tempfile::TempDir,
        places: Places,
    }

    /// Programs and desktop files, in a folder of the owner's and a shared one.
    fn install(programs: &[&str], files: &[(&str, &str)]) -> Installed {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        for program in programs {
            let path = root.join("bin").join(program);
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let places = Places {
            data: vec![root.join("own"), root.join("shared")],
            programs: vec![root.join("bin")],
            home: "/home/ada".into(),
            settings: vec![root.join("settings")],
        };
        Installed { folder, places }
    }

    fn entry(exec: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=An App\nExec={exec}\n")
    }

    impl Installed {
        fn command(&self, app: &str, files: &[&str]) -> Vec<String> {
            let files: Vec<_> = files.iter().map(|f| f.to_string()).collect();
            let launches = find(app, &files, &self.places).unwrap();
            assert_eq!(launches.len(), 1);
            words(&launches[0], self.folder.path())
        }
    }

    fn words(launch: &Launch, root: &Path) -> Vec<String> {
        let program = launch.program.strip_prefix(root.join("bin")).unwrap();
        std::iter::once(program.to_string_lossy().into_owned())
            .chain(launch.arguments.iter().map(|a| a.to_string_lossy().into()))
            .collect()
    }

    #[test]
    fn a_key_finds_the_app_that_somebody_has_chosen() {
        let web = |name: &str| entry(name) + "MimeType=text/html;x-scheme-handler/https;\n";
        let list = "[Added Associations]\nx-scheme-handler/https=helper.desktop\n\
                    [Default Applications]\nx-scheme-handler/https=gone.desktop;zen.desktop\n";
        let hidden = web("firefox") + "NoDisplay=true\n";
        let files = [
            ("shared/applications/helper.desktop", hidden.as_str()),
            ("shared/applications/firefox.desktop", &web("firefox")),
            ("shared/applications/zen.desktop", &web("zen")),
            (
                "shared/applications/tunes.desktop",
                &(entry("tunes") + "Categories=AudioVideo;Audio;Music;\n"),
            ),
            (
                "shared/applications/org.other.Calculator.desktop",
                &(entry("tunes") + "Categories=Calculator;\n"),
            ),
        ];
        let programs = ["firefox", "zen", "tunes"];
        let installed = install(&programs, &files);
        let of = |kind, places: &Places| of_kind(kind, places);
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "firefox");
        assert_eq!(of(Kind::Music, &installed.places).unwrap(), "tunes");
        assert_eq!(of(Kind::Mail, &installed.places), None);
        // Doma's own or none.
        assert_eq!(of(Kind::Calculator, &installed.places), None);
        let chosen = [files.as_slice(), &[("settings/mimeapps.list", list)]].concat();
        let programs = ["firefox", "zen", "tunes", "doma-calculator"];
        let installed = install(&programs, &chosen);
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "zen");
        let own = BTreeMap::from([("x-scheme-handler/https".into(), "firefox".into())]);
        crate::openers::write(&installed.places.settings[0], &own).unwrap();
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "firefox");
        let calculator = of(Kind::Calculator, &installed.places).unwrap();
        assert_eq!(installed.command(&calculator, &[]), ["doma-calculator"]);
    }

    #[test]
    fn the_mail_key_opens_the_inbox_unless_somebody_chose_another_app() {
        let other = entry("other") + "MimeType=x-scheme-handler/mailto;\n";
        let programs = ["doma-mail", "other"];
        let installed = install(&programs, &[("shared/applications/other.desktop", &other)]);
        let key = || of_kind(Kind::Mail, &installed.places);
        assert_eq!(key().as_deref(), Some("mail"));
        let chosen = BTreeMap::from([(doma_bus::handler::MAIL.into(), "other".into())]);
        crate::openers::write(&installed.places.settings[0], &chosen).unwrap();
        assert_eq!(key().as_deref(), Some("other"));
    }

    #[test]
    fn a_terminal_opens_a_folder_by_starting_in_it() {
        let terminal = entry("foot --maximized") + "Categories=System;TerminalEmulator;\n";
        let installed = install(
            &["foot", "code"],
            &[
                ("shared/applications/foot.desktop", &terminal),
                ("shared/applications/code.desktop", &entry("code %F")),
            ],
        );
        let folder = installed.folder.path().to_owned();
        let open = |app: &str| {
            let files = [folder.to_str().unwrap().to_owned()];
            find(app, &files, &installed.places).unwrap().remove(0)
        };
        assert_eq!(words(&open("foot"), &folder), ["foot", "--maximized"]);
        assert_eq!(open("foot").folder.as_ref(), Some(&folder));
        // Any other app gets the folder itself.
        assert_eq!(open("code").arguments, [folder.as_os_str()]);
        assert_eq!(open("code").folder, None);
    }

    #[test]
    fn an_id_ending_in_desktop_survives_launch_and_default_selection() {
        let installed = install(
            &["Telegram", "other"],
            &[
                (
                    "shared/applications/org.telegram.desktop.desktop",
                    &(entry("Telegram -- %U") + "TryExec=Telegram\n"),
                ),
                ("shared/applications/org.telegram.desktop", &entry("other")),
            ],
        );
        let id = "org.telegram.desktop";
        let list = "[Default Applications]\nx-scheme-handler/tg=org.telegram.desktop.desktop\n";
        let apps = entries(&installed.places);
        assert_eq!(
            chosen(list, "x-scheme-handler/tg", &apps).as_deref(),
            Some(id)
        );
        assert_eq!(installed.command(id, &[]), ["Telegram", "--"]);
        assert_eq!(
            installed.command("org.telegram.desktop.desktop", &["tg://test"]),
            ["Telegram", "--", "tg://test"]
        );
    }

    #[test]
    fn an_app_is_found_by_every_name_it_has() {
        let installed = install(
            &["blender", "code", "htop", "firefox"],
            &[
                (
                    "shared/applications/org.blender.Blender.desktop",
                    &entry("blender %f"),
                ),
                (
                    "shared/applications/visual-studio.desktop",
                    &entry("code --new %F"),
                ),
                (
                    "shared/applications/a-url-handler.desktop",
                    &(entry("code --open-url %U") + "NoDisplay=true\n"),
                ),
                (
                    "shared/applications/mozilla/firefox.desktop",
                    &entry("firefox %U"),
                ),
            ],
        );
        for name in [
            "blender",
            "org.blender.Blender",
            "org.blender.Blender.desktop",
        ] {
            assert_eq!(installed.command(name, &[]), ["blender"], "{name}");
        }
        assert_eq!(installed.command("code", &[]), ["code", "--new"]);
        assert_eq!(installed.command("mozilla-firefox", &[]), ["firefox"]);
        assert_eq!(installed.command("htop", &[]), ["htop"]);
        for name in ["gimp", "", "../bin/htop", "/bin/sh", ".."] {
            let e = find(name, &[], &installed.places).unwrap_err();
            assert!(e.contains("isn't installed"), "{name}: {e}");
        }
    }

    #[test]
    fn the_owners_file_wins_and_can_hide_an_app() {
        let installed = install(
            &["a"],
            &[
                ("own/applications/one.desktop", &entry("a mine")),
                ("shared/applications/one.desktop", &entry("a theirs")),
                (
                    "own/applications/two.desktop",
                    &(entry("a") + "Hidden=true\n"),
                ),
                ("shared/applications/two.desktop", &entry("a")),
                (
                    "shared/applications/three.desktop",
                    &(entry("a") + "TryExec=missing\n"),
                ),
            ],
        );
        assert_eq!(installed.command("one", &[]), ["a", "mine"]);
        assert!(find("two", &[], &installed.places).is_err());
        assert!(find("three", &[], &installed.places).is_err());
    }

    #[test]
    fn files_go_where_the_app_wants_them() {
        let installed = install(
            &["a"],
            &[
                ("own/applications/one.desktop", &entry("a -o %f -x")),
                ("own/applications/many.desktop", &entry("a %F")),
                ("own/applications/none.desktop", &entry("a -x")),
            ],
        );
        let files = ["~/a b.txt", "/tmp/c"];
        let both = ["/home/ada/a b.txt", "/tmp/c"];
        assert_eq!(
            installed.command("many", &files),
            [&["a"][..], &both].concat()
        );
        assert_eq!(
            installed.command("none", &files),
            [&["a", "-x"][..], &both].concat()
        );
        let one = find("one", &files.map(String::from), &installed.places).unwrap();
        let one: Vec<_> = one
            .iter()
            .map(|l| words(l, installed.folder.path()))
            .collect();
        assert_eq!(
            one,
            [
                ["a", "-o", "/home/ada/a b.txt", "-x"],
                ["a", "-o", "/tmp/c", "-x"]
            ]
        );
        assert_eq!(installed.command("one", &[]), ["a", "-o", "-x"]);
    }

    #[test]
    fn quoting_and_codes() {
        let installed = install(
            &["a"],
            &[
                (
                    "own/applications/q.desktop",
                    &(entry(
                        r#"a "two words" "a \\"quote\\"" "\\$HOME" 100%% --name=%c %i %d ; rm $(x)"#,
                    ) + "Icon=pic\n"),
                ),
                ("own/applications/open.desktop", &entry("a \"never closed")),
                ("own/applications/gone.desktop", &entry("missing")),
                (
                    "own/applications/t.desktop",
                    &(entry("a -x") + "Terminal=true\n"),
                ),
            ],
        );
        assert_eq!(
            installed.command("q", &[]),
            [
                "a",
                "two words",
                "a \"quote\"",
                "$HOME",
                "100%",
                "--name=An App",
                "--icon",
                "pic",
                "",
                ";",
                "rm",
                "$(x)"
            ]
        );
        for (app, says) in [
            ("open", "mistake in its Exec line"),
            ("gone", "program missing is missing"),
            ("t", "runs in a terminal"),
        ] {
            let e = find(app, &[], &installed.places).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn a_circle_of_links_ends() {
        let installed = install(&["a"], &[("own/applications/one.desktop", &entry("a"))]);
        let folder = installed.folder.path().join("own/applications");
        std::os::unix::fs::symlink(&folder, folder.join("again")).unwrap();
        assert_eq!(installed.command("one", &[]), ["a"]);
    }

    #[test]
    fn addresses() {
        assert_eq!(
            to_address(OsStr::new("/home/ada/a b#1.txt")),
            "file:///home/ada/a%20b%231.txt"
        );
        assert_eq!(
            to_address(OsStr::new("doma:settings/shortcuts")),
            "doma:settings/shortcuts"
        );
    }
}
