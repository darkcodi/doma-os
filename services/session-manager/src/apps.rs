//! Finding third-party apps, by the name they have in the profile or by their desktop file.
//!
//! The file format is the [Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/).

use crate::takeover::App;
use doma_bus::handler::{Kinds, LISTS, List};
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
    /// Doma's own programs and apps. `None`: nobody has said where they are, and no app gets a room.
    pub build: Option<PathBuf>,
    /// The part of `data` that belongs to the system. Its apps are a part of it, see `crates/profile/src/needs-system.txt`.
    pub system: PathBuf,
}

/// Where the system has its programs, and `share` with their desktop files.
pub const SYSTEM: &str = "/run/current-system/sw";
/// Downloads and Flathub, below the home folder, by the start of their IDs. Only Doma writes there, so nothing else can call itself
/// one of them.
pub(crate) const SOURCES: [(&str, &str); 2] = [
    ("download.", ".local/share/doma/downloads"),
    ("flathub.", ".local/share/doma/flathub"),
];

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
        data.extend(SOURCES.map(|(_, folder)| home.join(folder)));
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
            build: None,
            system: SYSTEM.into(),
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

    /// Whether a program that nothing else is known about runs in a room of its own: one from the Nix store that is neither Doma's nor
    /// a part of the system. What the owner has put somewhere else is their own work.
    fn needs_room(&self, program: &Path) -> bool {
        self.build.is_some()
            && !program.starts_with(&self.system)
            && !self.is_domas(program)
            && package_of(program).is_some()
    }

    fn is_domas(&self, program: &Path) -> bool {
        let in_build = |build: &PathBuf| program.starts_with(build);
        self.build.as_ref().is_some_and(in_build) || doma_beside::in_build(program).is_some()
    }

    /// What an app in Electron needs to keep its passwords in Doma Keys. One that gets a room has another way, and `doma-room` knows it.
    fn for_passwords(&self, program: &Path, room: &Option<InRoom>) -> Option<OsString> {
        let needs =
            room.is_none() && !self.is_domas(program) && doma_who::electron::runs_in(program);
        needs.then(|| doma_who::electron::KEEPS_PASSWORDS.into())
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
    /// The ID of its desktop file. `None` if it has none.
    pub id: Option<String>,
    /// It runs in a room of its own, see [`InRoom::through`]. `None`: an app of Doma's own, a part of the system, something that the
    /// owner has made, or what runs in a terminal.
    pub room: Option<InRoom>,
}

impl Launch {
    /// The same in its room, if it needs one. Without the program for that it is refused, whatever it is: it would run with all of the
    /// owner's rights otherwise.
    pub fn in_room(mut self, doma_room: &Path) -> Result<Launch, String> {
        let Some(room) = self.room.take() else {
            return Ok(self);
        };
        if !doma_room.is_file() {
            return Err(
                "It runs only in a room of its own, and this version of Doma has none.".into(),
            );
        }
        (self.program, self.arguments) =
            room.through(doma_room.to_owned(), self.program, self.arguments);
        Ok(self)
    }
}

/// What `doma-room` has to know about an app.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InRoom {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// The package that the desktop file is from.
    pub package: Option<PathBuf>,
    /// What the owner opens with it.
    pub files: Vec<PathBuf>,
    /// `X-Doma-Root` and `X-Doma-App-Dir`
    pub root: Option<PathBuf>,
    pub app_dir: Option<PathBuf>,
}

impl InRoom {
    /// The same program, started by `doma-room`.
    pub fn through(
        &self,
        doma_room: PathBuf,
        program: PathBuf,
        arguments: Vec<OsString>,
    ) -> (PathBuf, Vec<OsString>) {
        let mut all: Vec<OsString> = vec!["run".into()];
        let texts = [
            ("--app", &self.id),
            ("--name", &self.name),
            ("--icon", &self.icon),
        ];
        for (option, text) in texts {
            if !text.is_empty() {
                all.extend([option.into(), text.into()]);
            }
        }
        let source = source_of(&self.id);
        all.extend(["--source".into(), source.into()]);
        let files = self.files.iter().map(|file| ("--file", file));
        let paths = [
            ("--package", &self.package),
            ("--root", &self.root),
            ("--app-dir", &self.app_dir),
        ];
        let paths = paths
            .into_iter()
            .filter_map(|(option, path)| Some((option, path.as_ref()?)));
        for (option, path) in paths.chain(files) {
            all.extend([option.into(), path.into()]);
        }
        all.extend(["--".into(), program.into()]);
        all.extend(arguments);
        (doma_room, all)
    }
}

/// Whether this is a download or from Flathub.
fn is_source(id: &str) -> bool {
    SOURCES.iter().any(|(start, _)| id.starts_with(start))
}

fn source_of(id: &str) -> &'static str {
    match id.split('.').next() {
        Some("flathub") => "flathub",
        Some("download") => "download",
        _ => "nixpkgs",
    }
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
        .get_key_value(app)
        .or_else(|| entries.get_key_value(wanted))
        .or_else(|| {
            entries
                .iter()
                .find(|(id, _)| last(id) == wanted.to_lowercase())
        })
        .or_else(|| {
            let runs = |entry: &Entry| {
                let program = split(entry.command()).ok()?.into_iter().next()?;
                Some(Path::new(&program).file_name()? == OsStr::new(wanted))
            };
            // One that shows in Search is the app itself. The others are helpers, such as for opening an address.
            let mut same: Vec<(&String, &Entry)> = entries
                .iter()
                .filter(|(_, entry)| runs(entry) == Some(true))
                .collect();
            same.sort_by_key(|(_, entry)| entry.no_display);
            same.into_iter().next()
        });
    let files: Vec<OsString> = files.iter().map(|file| places.expand(file)).collect();
    match found {
        // No terminal takes a folder as a file. It starts in it instead.
        Some((id, entry))
            if entry.is_terminal && files.len() == 1 && Path::new(&files[0]).is_dir() =>
        {
            let mut launches = entry.launch(app, id, &[], places)?;
            for launch in &mut launches {
                launch.folder = Some(PathBuf::from(&files[0]));
            }
            Ok(launches)
        }
        Some((id, entry)) => entry.launch(app, id, &files, places),
        None => places
            .program(wanted)
            .map(|program| {
                // It has no desktop file, so its own name is all that it is known by.
                let room = places.needs_room(&program).then(|| InRoom {
                    id: wanted.to_owned(),
                    name: wanted.to_owned(),
                    files: paths(&files),
                    ..InRoom::default()
                });
                let more = places.for_passwords(&program, &room);
                vec![Launch {
                    program,
                    arguments: more.into_iter().chain(files).collect(),
                    folder: None,
                    id: None,
                    room,
                }]
            })
            .ok_or_else(missing),
    }
}

/// The package in the Nix store that a file is from. The way there leads through sets of links, which aren't packages of anybody.
fn package_of(file: &Path) -> Option<PathBuf> {
    const STORE: &str = "/nix/store";
    let mut at = file.to_owned();
    // As many as the kernel follows.
    for _ in 0..40 {
        let folder = at.parent()?.canonicalize().ok()?;
        at = folder.join(at.file_name()?);
        let item = at
            .strip_prefix(STORE)
            .ok()
            .and_then(|rest| rest.components().next());
        if let Some(item) = item.map(|item| Path::new(STORE).join(item))
            && !is_set(&item)
        {
            return Some(item);
        }
        at = folder.join(at.read_link().ok()?);
    }
    None
}

/// The same rule as in `services/room/src/store.rs`.
fn is_set(item: &Path) -> bool {
    let name = item.file_name().unwrap_or_default().to_string_lossy();
    let name = name.split_once('-').map_or("", |(_, name)| name);
    matches!(
        name,
        "system-path" | "etc" | "doma-apps" | "home-manager-path" | "user-environment" | "profile"
    ) || item.join("doma/parts.json").exists()
}

/// Those that are files and not addresses.
fn paths(files: &[OsString]) -> Vec<PathBuf> {
    let files = files.iter().map(PathBuf::from);
    files.filter(|file| file.is_absolute()).collect()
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
    /// `X-Doma-Root`, `X-Doma-App-Dir` and `X-Doma-Exec`, for downloads.
    root: Option<PathBuf>,
    app_dir: Option<PathBuf>,
    doma_exec: Option<String>,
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
/// `None` if there is no such app. `profile` is `[open-with]`.
pub fn of_kind(kind: Kind, places: &Places, profile: &BTreeMap<String, String>) -> Option<String> {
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
    let said = handles.and_then(|kind| profile.get(kind));
    let said = said.filter(|app| entries.contains_key(*app)).cloned();
    // Mail reads an inbox and replies. It cannot handle a mailto link, so Doma's list never names it, and it comes before the app
    // that Doma only remembers for those.
    let inbox =
        || (kind == Kind::Mail && places.program("doma-mail").is_some()).then(|| "mail".to_owned());
    let (mut listed, mut removed) = (None, Vec::new());
    for mut list in handles.into_iter().flat_map(|_| lists(places)) {
        let of = |kinds: &mut Kinds| {
            handles
                .and_then(|kind| kinds.remove(kind))
                .unwrap_or_default()
        };
        let mut ids = of(&mut list.chosen).into_iter();
        listed = ids.find(|id| !removed.contains(id) && entries.contains_key(id));
        if listed.is_some() {
            break;
        }
        removed.extend(of(&mut list.removed));
    }
    let shown = || {
        let mut fitting = entries
            .iter()
            .filter(|(id, entry)| fits(entry) && !entry.no_display && !removed.contains(*id));
        fitting.next().map(|(id, _)| id.clone())
    };
    said.or_else(inbox).or(listed).or_else(shown)
}

/// What people and programs have chosen, the most important first.
pub fn lists(places: &Places) -> Vec<List> {
    let folders = places.data.iter().map(|data| data.join("applications"));
    let folders = places.settings.iter().cloned().chain(folders);
    let files = folders.flat_map(|folder| LISTS.map(|list| folder.join(list)));
    let texts = files.filter_map(|file| std::fs::read_to_string(file).ok());
    texts.map(|text| List::read(&text)).collect()
}

/// Every app that is installed, for [`takeover`](crate::takeover).
pub fn installed(places: &Places) -> BTreeMap<String, App> {
    let is_own = |file: &Path| {
        let in_build = |build: &PathBuf| file.starts_with(build);
        // Only root writes there. Anybody can make a folder somewhere else that looks like a build.
        let in_system = file.starts_with(&places.system);
        places.build.as_ref().is_some_and(in_build)
            || in_system && doma_beside::desktop_file_in_build(file).is_some()
    };
    let app = |(id, entry): (String, Entry)| {
        let kinds = entry
            .handles
            .into_iter()
            .filter(|kind| doma_profile::is_file_kind(kind));
        let app = App {
            own: is_own(&entry.path),
            name: entry.name,
            icon: entry.icon.unwrap_or_default(),
            kinds: kinds.collect(),
            hidden: entry.no_display,
        };
        (id, app)
    };
    entries(places).into_iter().map(app).collect()
}

/// The desktop file of an app in `software.apps`, if it has one and is there.
pub fn id_of(app: &str, places: &Places) -> Option<String> {
    find(app, &[], places).ok()?.into_iter().next()?.id
}

/// Every app by the ID of its desktop file, without `.desktop`.
fn entries(places: &Places) -> BTreeMap<String, Entry> {
    let mut found: BTreeMap<String, Option<Entry>> = BTreeMap::new();
    for data in &places.data {
        let is_source = SOURCES
            .iter()
            .any(|(_, from)| places.home.join(from) == *data);
        let from_source = is_source.then(|| data.clone());
        let folder = data.join("applications");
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
            let id = id.replace('/', "-");
            let source = SOURCES.iter().find(|(start, _)| id.starts_with(start));
            if source.map(|(_, from)| places.home.join(from)) != from_source {
                tracing::warn!("{} calls itself something that it isn't", path.display());
                continue;
            }
            // The first one counts, even if it says that the app is hidden.
            found
                .entry(id)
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
                "X-Doma-Root" => entry.root = Some(unescape(value).into()),
                "X-Doma-App-Dir" => entry.app_dir = Some(unescape(value).into()),
                "X-Doma-Exec" => entry.doma_exec = Some(unescape(value)),
                "TryExec" => {
                    places.program(&unescape(value))?;
                }
                _ => {}
            }
        }
        let is_source = SOURCES
            .iter()
            .any(|(_, from)| path.starts_with(places.home.join(from)));
        if !is_source {
            (entry.root, entry.app_dir, entry.doma_exec) = (None, None, None);
        }
        (is_app && !entry.command().is_empty()).then_some(entry)
    }

    /// The command to start: `X-Doma-Exec` for downloads (whose `Exec` routes host launches through `doma-room open`),
    /// falling back to `Exec` for older entries and all other apps.
    fn command(&self) -> &str {
        self.doma_exec
            .as_deref()
            .filter(|exec| !exec.is_empty())
            .unwrap_or(&self.exec)
    }

    fn launch(
        &self,
        app: &str,
        id: &str,
        files: &[OsString],
        places: &Places,
    ) -> Result<Vec<Launch>, String> {
        let broken = || {
            format!(
                "\"{app}\" can't be opened, because {} has a mistake in its Exec line.",
                self.path.display()
            )
        };
        let words = split(self.command()).map_err(|()| broken())?;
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
                let program = match &self.root {
                    // It is only there in the room.
                    Some(_) => PathBuf::from(first),
                    None => places.program(first).ok_or_else(|| {
                        format!(
                            "\"{app}\" can't be opened, because the program {first} is missing."
                        )
                    })?,
                };
                let room = self.needs_room(id, &program, places).then(|| InRoom {
                    id: id.to_owned(),
                    name: self.name.clone(),
                    icon: self.icon.clone().unwrap_or_default(),
                    package: package_of(&self.path),
                    files: paths(files),
                    root: self.root.clone(),
                    app_dir: self.app_dir.clone(),
                });
                let more = match self.terminal {
                    true => None,
                    false => places.for_passwords(&program, &room),
                };
                let mut launch = Launch {
                    program,
                    arguments: more.into_iter().chain(words).collect(),
                    folder: self.folder.clone().filter(|folder| folder.is_dir()),
                    id: Some(id.to_owned()),
                    room,
                };
                if self.terminal {
                    let terminal = places.program("xdg-terminal-exec").ok_or_else(|| {
                        format!("\"{app}\" runs in a terminal, and there is none to open it in.")
                    })?;
                    // A download can't run without its room, so that goes into the terminal.
                    let room = launch.room.take().zip(places.build.as_ref());
                    if let Some((room, build)) = room.filter(|_| is_source(id)) {
                        let doma_room = build.join("bin/doma-room");
                        (launch.program, launch.arguments) =
                            room.through(doma_room, launch.program, launch.arguments);
                    }
                    launch.arguments.insert(0, launch.program.into());
                    launch.program = terminal;
                }
                Ok(launch)
            })
            .collect()
    }

    /// Whether this app runs in a room of its own.
    fn needs_room(&self, id: &str, program: &Path, places: &Places) -> bool {
        if is_source(id) {
            return true;
        }
        let Some(build) = &places.build else {
            return false;
        };
        // The desktop file decides, because what it starts can be `env` or a shell, which are a part of the system.
        !self.path.starts_with(build)
            && !self.path.starts_with(&places.system)
            && match package_of(&self.path) {
                Some(_) => !places.is_domas(program),
                // The owner has written it.
                None => places.needs_room(program),
            }
    }

    /// Replaces the codes such as `%U`.
    fn fill_in(&self, words: &[String], files: &[OsString]) -> Vec<OsString> {
        let mut filled = Vec::new();
        let mut took_files = false;
        for word in words {
            match word.as_str() {
                "%f" | "%F" => {
                    took_files = true;
                    let most = if word == "%f" { 1 } else { files.len() };
                    filled.extend(files.iter().take(most).map(|file| to_path(file)));
                }
                "%u" => {
                    took_files = true;
                    filled.extend(files.first().cloned());
                }
                "%U" => {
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

/// The path behind the address of a file on this computer. Everything else stays as it is.
fn to_path(file: &OsStr) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    let read = || {
        let rest = file.to_str()?.strip_prefix("file://")?;
        let mut bytes = Vec::new();
        let mut letters = rest.starts_with('/').then(|| rest.bytes())?;
        while let Some(letter) = letters.next() {
            let mut digit = || char::from(letters.next()?).to_digit(16);
            bytes.push(match letter {
                b'%' => (digit()? * 16 + digit()?) as u8,
                letter => letter,
            });
        }
        (!bytes.contains(&0)).then(|| OsString::from_vec(bytes))
    };
    read().unwrap_or_else(|| file.to_owned())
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
            build: None,
            system: SYSTEM.into(),
        };
        Installed { folder, places }
    }

    fn entry(exec: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=An App\nExec={exec}\n")
    }

    fn remember(installed: &Installed, kind: &str, app: &str) {
        let list = List {
            chosen: Kinds::from([(kind.to_owned(), vec![app.to_owned()])]),
            ..List::default()
        };
        crate::openers::write(&installed.places.settings[0], &list).unwrap();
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
        let nothing = BTreeMap::new();
        let of = |kind, places: &Places| of_kind(kind, places, &nothing);
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "firefox");
        assert_eq!(of(Kind::Music, &installed.places).unwrap(), "tunes");
        assert_eq!(of(Kind::Mail, &installed.places), None);
        // Doma's own or none.
        assert_eq!(of(Kind::Calculator, &installed.places), None);
        let chosen = [files.as_slice(), &[("settings/mimeapps.list", list)]].concat();
        let programs = ["firefox", "zen", "tunes", "doma-calculator"];
        let installed = install(&programs, &chosen);
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "zen");
        remember(&installed, doma_bus::handler::WEB, "firefox");
        assert_eq!(of(Kind::Browser, &installed.places).unwrap(), "firefox");
        let calculator = of(Kind::Calculator, &installed.places).unwrap();
        assert_eq!(installed.command(&calculator, &[]), ["doma-calculator"]);
    }

    #[test]
    fn without_a_choice_the_browser_key_opens_a_browser() {
        let web = |name: &str| entry(name) + "MimeType=x-scheme-handler/https;\n";
        // What `nix/modules/session.nix` writes to /etc/xdg.
        let list = "[Default Applications]\n\
                    x-scheme-handler/https=librewolf.desktop;firefox.desktop;\n";
        let files = [
            ("shared/applications/chatgpt.desktop", web("chatgpt")),
            ("shared/applications/firefox.desktop", web("firefox")),
            ("system/doma-mimeapps.list", list.into()),
        ];
        let files = files.each_ref().map(|(path, text)| (*path, text.as_str()));
        let mut installed = install(&["chatgpt", "firefox"], &files);
        let system = installed.folder.path().join("system");
        installed.places.settings.push(system);
        let key = || of_kind(Kind::Browser, &installed.places, &BTreeMap::new());
        assert_eq!(key().as_deref(), Some("firefox"));
        remember(&installed, doma_bus::handler::WEB, "chatgpt");
        assert_eq!(key().as_deref(), Some("chatgpt"));
        // The real folder is there, whatever the environment says, and after the owner's.
        let real = Places::from_environment(|_| None, Path::new("/home/ada")).settings;
        assert_eq!(
            real,
            [Path::new("/home/ada/.config"), Path::new("/etc/xdg")]
        );
    }

    #[test]
    fn the_mail_key_opens_the_inbox_unless_somebody_chose_another_app() {
        let other = entry("other") + "MimeType=x-scheme-handler/mailto;\n";
        let programs = ["doma-mail", "other"];
        let installed = install(&programs, &[("shared/applications/other.desktop", &other)]);
        let key = |profile| of_kind(Kind::Mail, &installed.places, &profile);
        assert_eq!(key(BTreeMap::new()).as_deref(), Some("mail"));
        // What opens a link to an address is no choice for the key.
        remember(&installed, doma_bus::handler::MAIL, "other");
        assert_eq!(key(BTreeMap::new()).as_deref(), Some("mail"));
        let chosen = BTreeMap::from([(doma_bus::handler::MAIL.into(), "other".into())]);
        assert_eq!(key(chosen).as_deref(), Some("other"));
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
        assert_eq!(List::read(list).chosen["x-scheme-handler/tg"], [id]);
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

    /// Where each app runs: `room`, or nothing.
    fn room_of(installed: &Installed, app: &str, files: &[&str]) -> Option<InRoom> {
        let files: Vec<_> = files.iter().map(|f| f.to_string()).collect();
        find(app, &files, &installed.places).unwrap().remove(0).room
    }

    #[test]
    fn downloads_run_in_a_room_and_nothing_else_can_call_itself_one() {
        let download = entry("doma-room open download.free.0123 %U")
            + "Icon=free\nX-Doma-Root=/r\nX-Doma-App-Dir=/d\nX-Doma-Exec=\"/usr/bin/free\" %F\n";
        let legacy =
            entry("/usr/bin/legacy %U") + "Icon=legacy\nX-Doma-Root=/r\nX-Doma-App-Dir=/l\n";
        let mut installed = install(
            &["a", "xdg-terminal-exec"],
            &[
                (
                    "home/.local/share/doma/downloads/applications/download.free.0123.desktop",
                    &download,
                ),
                (
                    "home/.local/share/doma/downloads/applications/download.legacy.0456.desktop",
                    &legacy,
                ),
                (
                    "home/.local/share/doma/flathub/applications/flathub.org.x.Y.desktop",
                    &entry("a"),
                ),
                (
                    "home/.local/share/doma/flathub/applications/flathub.org.x.Top.desktop",
                    &(entry("a") + "Terminal=true\n"),
                ),
                // Somebody else's files.
                (
                    "shared/applications/download.other.0123.desktop",
                    &entry("a"),
                ),
                (
                    "shared/applications/one.desktop",
                    &(entry("a") + "X-Doma-Root=/\nX-Doma-Exec=/usr/bin/evil\n"),
                ),
                (
                    "home/.local/share/doma/downloads/applications/two.desktop",
                    &entry("a"),
                ),
                ("build/share/applications/terminal.desktop", &entry("a")),
            ],
        );
        let root = installed.folder.path().to_owned();
        let places = &mut installed.places;
        places.home = root.join("home");
        places
            .data
            .extend(SOURCES.map(|(_, folder)| root.join("home").join(folder)));
        places.data.push(root.join("build/share"));
        places.build = Some(root.join("build"));

        let free_launch = find(
            "download.free.0123",
            &["/tmp/a".into(), "claude://auth?code=1".into()],
            &installed.places,
        )
        .unwrap()
        .remove(0);
        assert_eq!(free_launch.program, Path::new("/usr/bin/free"));
        assert_eq!(
            free_launch.arguments,
            [
                OsString::from("/tmp/a"),
                OsString::from("claude://auth?code=1")
            ]
        );
        let room = free_launch.room.unwrap();
        assert_eq!(room.files, [PathBuf::from("/tmp/a")]);
        // Older downloaded entries without X-Doma-Exec keep working via Exec.
        let legacy_launch = find(
            "download.legacy.0456",
            &["claude://legacy".into()],
            &installed.places,
        )
        .unwrap()
        .remove(0);
        assert_eq!(legacy_launch.program, Path::new("/usr/bin/legacy"));
        assert_eq!(legacy_launch.arguments, [OsString::from("claude://legacy")]);
        // Untrusted X-Doma-Exec outside Doma's own folders is ignored.
        let one_launch = find("one", &[], &installed.places).unwrap().remove(0);
        assert_eq!(one_launch.program, root.join("bin/a"));
        // No stranger's program starts out here, whatever is missing.
        let doma_room = root.join("build/bin/doma-room");
        let start = |app: &str, places: &Places| {
            let launch = find(app, &[], places).unwrap().remove(0);
            launch.in_room(&doma_room)
        };
        for build in [Some(root.join("build")), None] {
            installed.places.build = build;
            for app in ["download.free.0123", "flathub.org.x.Y"] {
                assert!(start(app, &installed.places).is_err(), "{app}");
            }
            assert!(start("one", &installed.places).is_ok());
        }
        installed.places.build = Some(root.join("build"));
        std::fs::create_dir_all(root.join("build/bin")).unwrap();
        std::fs::write(&doma_room, "").unwrap();
        let launch = start("download.free.0123", &installed.places).unwrap();
        assert_eq!((launch.program, launch.room), (doma_room.clone(), None));
        assert_eq!(
            (room.root.clone(), room.app_dir.clone()),
            (Some("/r".into()), Some("/d".into()))
        );
        let (program, words) = room.through(
            "/b/doma-room".into(),
            "/usr/bin/free".into(),
            vec!["x".into()],
        );
        assert_eq!(program, Path::new("/b/doma-room"));
        let words: Vec<_> = words.iter().map(|word| word.to_str().unwrap()).collect();
        assert_eq!(
            words.join(" "),
            "run --app download.free.0123 --name An App --icon free --source download --root /r --app-dir /d --file /tmp/a \
             -- /usr/bin/free x"
        );
        assert_eq!(
            room_of(&installed, "flathub.org.x.Y", &[]).unwrap().id,
            "flathub.org.x.Y"
        );
        // The room is in the terminal, and not around it.
        let top = find("flathub.org.x.Top", &[], &installed.places)
            .unwrap()
            .remove(0);
        assert_eq!(top.room, None);
        assert_eq!(
            top.arguments[0],
            root.join("build/bin/doma-room").as_os_str()
        );

        for gone in ["download.other.0123", "two"] {
            assert!(find(gone, &[], &installed.places).is_err(), "{gone}");
        }
        // What the owner has made, and Doma's own.
        for app in ["one", "terminal"] {
            assert_eq!(room_of(&installed, app, &[]), None, "{app}");
        }
    }

    #[test]
    fn apps_from_the_store_run_in_a_room_unless_they_are_a_part_of_the_system() {
        // On NixOS, this is a program in the store. Elsewhere there is nothing to try.
        let Ok(shell) = std::fs::canonicalize("/bin/sh") else {
            return;
        };
        if package_of(&shell).is_none() {
            return;
        }
        let exec = shell.to_str().unwrap();
        let mut installed = install(
            &[],
            &[
                ("shared/applications/one.desktop", &entry(exec)),
                ("system/share/applications/two.desktop", &entry(exec)),
                (
                    "shared/applications/three.desktop",
                    &(entry(exec) + "Terminal=true\n"),
                ),
            ],
        );
        let root = installed.folder.path().to_owned();
        std::os::unix::fs::symlink(&shell, root.join("bin/xdg-terminal-exec")).unwrap();
        installed.places.data.push(root.join("system/share"));
        installed.places.system = root.join("system");
        assert_eq!(
            room_of(&installed, "one", &[]),
            None,
            "this build has no rooms"
        );
        installed.places.build = Some(root.join("build"));
        assert_eq!(room_of(&installed, "one", &[]).unwrap().id, "one");
        for app in ["two", "three"] {
            assert_eq!(room_of(&installed, app, &[]), None, "{app}");
        }
    }

    /// Electron doesn't know Doma, and would keep passwords in a file that every program can read.
    #[test]
    fn an_app_in_electron_hears_where_its_passwords_go() {
        let installed = install(
            &["electron", "signal", "gimp"],
            &[
                ("own/applications/signal.desktop", &entry("signal %U")),
                ("own/applications/gimp.desktop", &entry("gimp %U")),
            ],
        );
        let root = installed.folder.path();
        let electron = root.join("bin/electron");
        let starts = format!("#!/bin/sh\nexec \"{}\" app \"$@\"\n", electron.display());
        std::fs::write(root.join("bin/signal"), starts).unwrap();
        let find = |app: &str| {
            let found = find(app, &["/a.png".into()], &installed.places).unwrap();
            found[0].arguments.clone()
        };
        let first = OsString::from(doma_who::electron::KEEPS_PASSWORDS);
        assert_eq!(find("signal"), [first, "/a.png".into()]);
        assert_eq!(find("gimp"), ["/a.png"]);
        std::fs::remove_file(root.join("own/applications/signal.desktop")).unwrap();
        assert_eq!(find("signal").len(), 2, "without a desktop file, too");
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
        let installed = install(
            &["a"],
            &[
                ("own/applications/one.desktop", &entry("a %f")),
                ("own/applications/all.desktop", &entry("a %F")),
                ("own/applications/net.desktop", &entry("a %U")),
            ],
        );
        // An app in a room opens a file with itself in this way. It is no file that the owner has chosen.
        let file = "file:///home/ada/a%20b%231.txt";
        for (app, wanted) in [
            ("one", "/home/ada/a b#1.txt"),
            ("all", "/home/ada/a b#1.txt"),
            ("net", file),
        ] {
            assert_eq!(installed.command(app, &[file]), ["a", wanted]);
        }
        assert_eq!(paths(&[file.into(), "/a".into()]), [PathBuf::from("/a")]);
        for odd in ["https://x/%20", "file://other/x", "file:///%zz", "file:x"] {
            assert_eq!(installed.command("one", &[odd]), ["a", odd]);
        }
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
