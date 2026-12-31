//! What is there right now that starts by itself. Runs with the rights of the owner and never with more: every name, link and file in
//! a home folder can be meant to lead somebody astray.

use crate::places::{Counts, PLACES, Place, What};
use crate::settings::{self, Format, Name, Setting};
use rustix::fs::{FileType, Mode, OFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// Larger files are compared by their ends and their size. They are programs, and nobody waits for 200 MB at every start.
const WHOLE: u64 = 16 << 20;
/// An earlier version of a larger file isn't kept, so nothing takes its place when it is put away.
pub const KEPT: u64 = 1 << 20;
/// A folder with more than that isn't somebody's work. It goes as a whole.
const MOST_IN_A_PLACE: usize = 4000;
const DEEPEST: usize = 12;
/// How often one file may name another.
const LONGEST_CHAIN: usize = 3;
const MOST_NAMED: usize = 200;

/// A path below the home folder as text. Whatever isn't plain text is written as `%` with two digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Below(String);

impl Below {
    pub fn of(path: &Path) -> Below {
        let bytes = path.as_os_str().as_bytes();
        let mut text = String::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            for letter in chunk.valid().chars() {
                match letter {
                    '%' => text.push_str("%25"),
                    c if c.is_control() => {
                        let mut buffer = [0; 4];
                        for byte in c.encode_utf8(&mut buffer).bytes() {
                            text.push_str(&format!("%{byte:02X}"));
                        }
                    }
                    c => text.push(c),
                }
            }
            for byte in chunk.invalid() {
                text.push_str(&format!("%{byte:02X}"));
            }
        }
        Below(text)
    }

    /// The path itself. `None` if it leads out of the home folder, which nothing in here ever writes.
    pub fn path(&self) -> Option<PathBuf> {
        let bytes = decode(&self.0)?;
        let path = PathBuf::from(OsStr::from_bytes(&bytes));
        let is_plain = path
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        (is_plain && !bytes.is_empty() && !bytes.contains(&0)).then_some(path)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The last name.
    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }
}

/// What `Below::of` has written, also about something that isn't below the home folder.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        rest = more;
        match first {
            b'%' => {
                let digits = str::from_utf8(rest.get(..2)?).ok()?;
                bytes.push(u8::from_str_radix(digits, 16).ok()?);
                rest = &rest[2..];
            }
            byte => bytes.push(*byte),
        }
    }
    Some(bytes)
}

/// How it is there, and so how it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Form {
    File,
    /// The link goes, and what it leads to stays.
    Link(String),
    /// One setting in a file.
    Setting(Format),
    /// Too large, too many or no file at all. It stays in its folder, under a name that nobody reads.
    Odd,
}

/// Something that starts by itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Thing {
    pub path: Below,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<Name>,
    pub what: What,
    pub form: Form,
    /// A checksum of what counts about it. As long as that is the same, it is the same thing.
    pub print: String,
    #[serde(default)]
    pub mode: u32,
    /// The checksum of the whole file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The file itself, in hexadecimal digits, if it is small and nobody knows this text yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// It only starts because this one names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<Below>,
    /// What a setting says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Which file it was, see [`stamp`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stamp: String,
}

/// What the system has. Whatever leads there is declared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct System {
    /// Folders with the programs of the system and of the apps.
    pub programs: Vec<PathBuf>,
    /// Folders with their menu entries.
    pub apps: Vec<PathBuf>,
    /// Folders in the store with files that the system itself puts into the home folder.
    pub declared: Vec<PathBuf>,
    pub git: PathBuf,
}

pub fn print(parts: &[&[u8]]) -> String {
    let mut sum = Sha256::new();
    for part in parts {
        sum.update((part.len() as u64).to_le_bytes());
        sum.update(part);
    }
    hex::encode(sum.finalize())
}

/// Which file is there, and in which state: its number and the time of its last change, for a link also those of what it leads to. With them
/// comes the later one of these times. The kernel sets that time whenever something is written, renamed or put back, and only root can set
/// it otherwise.
pub fn stamp(path: &Path) -> Option<(String, i128)> {
    let of = |about: &fs::Metadata| {
        let time = i128::from(about.ctime()) * 1_000_000_000 + i128::from(about.ctime_nsec());
        (format!("{}.{time}", about.ino()), time)
    };
    let there = fs::symlink_metadata(path).ok()?;
    let own = of(&there);
    if !there.is_symlink() {
        return Some(own);
    }
    Some(match fs::metadata(path) {
        Ok(real) => {
            let real = of(&real);
            (format!("{} {}", own.0, real.0), own.1.max(real.1))
        }
        Err(_) => own,
    })
}

/// The files that a place means, below this folder in place of the home folder itself. `Err` is a folder with too many.
pub fn files(home: &Path, folder: &Path, at: &str, place: &Place) -> Result<Vec<PathBuf>, PathBuf> {
    let mut found = Files::default();
    let parts: Vec<&str> = at.split('/').collect();
    expand(home, folder, &parts, place, &mut found);
    found.too_many.map_or(Ok(found.files), Err)
}

/// One file as `look` sees it. None if it isn't there, or nothing in it counts. `programs` and `apps` are the names that the system has.
pub fn one(
    home: &Path,
    system: &System,
    (programs, apps): (BTreeSet<Vec<u8>>, BTreeSet<Vec<u8>>),
    place: &Place,
    path: &Path,
) -> Option<Thing> {
    let known = BTreeSet::new();
    let mut eye = Eye {
        home,
        system,
        known: &known,
        programs,
        apps,
        things: BTreeMap::new(),
        named: Vec::new(),
        stamp: String::new(),
    };
    eye.see(place, path);
    eye.things.into_values().next()
}

/// `known` are the texts that nobody needs again.
pub fn look(home: &Path, system: &System, known: &BTreeSet<String>) -> Vec<Thing> {
    let mut eye = Eye {
        home,
        system,
        known,
        programs: names(&system.programs, 0),
        apps: names(&system.apps, 4),
        things: BTreeMap::new(),
        named: Vec::new(),
        stamp: String::new(),
    };
    for place in PLACES {
        match files(home, Path::new(""), place.at, place) {
            Err(folder) => eye.add_odd(&folder, place.what, "too many files"),
            Ok(files) => {
                for path in files {
                    eye.see(place, &path);
                }
            }
        }
    }
    eye.follow_names();
    eye.things.into_values().collect()
}

/// The names in some folders. With a depth, those below them too, written with `-` as in the ID of an app.
pub fn names(folders: &[PathBuf], depth: usize) -> BTreeSet<Vec<u8>> {
    let mut found = BTreeSet::new();
    let mut open: Vec<(PathBuf, Vec<u8>, usize)> = folders
        .iter()
        .map(|folder| (folder.clone(), Vec::new(), 0))
        .collect();
    while let Some((folder, start, deep)) = open.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let mut name = start.clone();
            name.extend_from_slice(entry.file_name().as_bytes());
            if deep < depth && entry.path().is_dir() {
                name.push(b'-');
                open.push((entry.path(), name, deep + 1));
            } else {
                found.insert(name);
            }
        }
    }
    found
}

#[derive(Default)]
struct Files {
    files: Vec<PathBuf>,
    seen: usize,
    too_many: Option<PathBuf>,
}

struct Eye<'a> {
    home: &'a Path,
    system: &'a System,
    known: &'a BTreeSet<String>,
    programs: BTreeSet<Vec<u8>>,
    apps: BTreeSet<Vec<u8>>,
    things: BTreeMap<(Below, Option<Name>), Thing>,
    /// Texts that may name other files.
    named: Vec<(String, usize, Below)>,
    /// Of the file that this looks at, from before it was read. If somebody changes it meanwhile, it isn't the one that is there then.
    stamp: String,
}

/// All files that a place means.
fn expand(home: &Path, below: &Path, parts: &[&str], place: &Place, found: &mut Files) {
    let Some((first, rest)) = parts.split_first() else {
        found.files.push(below.to_owned());
        return;
    };
    if !first.contains('*') {
        // Without looking whether it is there.
        return expand(home, &below.join(first), rest, place, found);
    }
    let everything = *first == "**";
    let mut folders = vec![(below.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let mut entries: Vec<_> = fs::read_dir(home.join(&folder))
            .into_iter()
            .flatten()
            .flatten()
            .take(MOST_IN_A_PLACE + 1)
            .map(|entry| entry.file_name())
            .collect();
        found.seen += entries.len();
        if found.seen > MOST_IN_A_PLACE {
            found.too_many = Some(below.to_owned());
            return;
        }
        entries.sort();
        for name in entries {
            let path = folder.join(&name);
            // Through a link too, as the programs do.
            let is_folder = home.join(&path).is_dir();
            let bytes = name.as_bytes();
            if everything {
                if is_folder {
                    if depth < DEEPEST {
                        folders.push((path, depth + 1));
                    }
                } else if ends_with_one(bytes, place.ends) {
                    found.files.push(path);
                }
            } else if matches(first.as_bytes(), bytes) {
                if !rest.is_empty() {
                    expand(home, &path, rest, place, found);
                } else if !is_folder && ends_with_one(bytes, place.ends) {
                    found.files.push(path);
                }
            }
        }
    }
}

impl Eye<'_> {
    fn see(&mut self, place: &Place, path: &Path) {
        let full = self.home.join(path);
        self.stamp = stamp(&full).unwrap_or_default().0;
        let Ok(there) = fs::symlink_metadata(&full) else {
            return;
        };
        let link = there
            .is_symlink()
            .then(|| fs::read_link(&full).unwrap_or_default());
        let real = fs::canonicalize(&full).ok();
        let is_declared = |real: &PathBuf| {
            let mut all = self.system.declared.iter();
            all.any(|declared| real.starts_with(declared))
        };
        if real.as_ref().is_some_and(is_declared) {
            return;
        }
        let form = match &link {
            Some(link) => Form::Link(Below::of(link).0),
            None => Form::File,
        };
        if let Counts::NixProfile = place.counts {
            return self.see_nix_profile(place, path, real, form);
        }
        let Some(about) = fs::metadata(&full).ok().filter(|about| !about.is_dir()) else {
            // systemd goes by the name of a link in `x.target.wants`. For everybody else, there is nothing.
            if let (What::Service, Some(link)) = (place.what, &link)
                && real.is_none()
            {
                let print = print(&[b"leads nowhere", link.as_os_str().as_bytes()]);
                self.add(path, place.what, form, print, 0, None);
            }
            return;
        };
        if !about.is_file() {
            // A link to /dev/null keeps a unit from starting. A pipe would keep a shell waiting for ever.
            let is_mask = place.what == What::Service && link.is_some();
            match is_mask {
                true => self.add(path, place.what, form, print(&[b"masked"]), 0, None),
                false => self.add_odd(path, place.what, "not a file"),
            }
            return;
        }
        let name = path.file_name().unwrap_or_default().as_bytes();
        match place.counts {
            Counts::NameOfProgram => {
                if about.mode() & 0o111 == 0 || !self.programs.contains(name) {
                    return;
                }
                // Programs that update themselves lead to a folder with their version, and that changes every few days.
                if let Some(link) = &link
                    && let Some(plain) = without_version(link, real.as_deref())
                {
                    let print = print(&[b"leads to", &plain]);
                    return self.add(path, place.what, form, print, 0, None);
                }
            }
            Counts::NameOfApp => {
                let inside = path.strip_prefix(place.at.trim_end_matches("/**"));
                let id = inside.map(|inside| inside.as_os_str().as_bytes().to_vec());
                let id = id.unwrap_or_default();
                let id: Vec<u8> = id.split(|b| *b == b'/').collect::<Vec<_>>().join(&b'-');
                if !self.apps.contains(&id) {
                    return;
                }
            }
            _ => {}
        }
        let Some(content) = read(&full) else { return };
        let mode = about.mode() & 0o7777;
        let bytes = match content {
            Content::Large(print) => {
                return match place.counts {
                    Counts::NameOfProgram => self.add(path, place.what, form, print, mode, None),
                    // Nobody writes settings of this size.
                    _ => self.add_odd(path, place.what, &print),
                };
            }
            Content::Whole(bytes) => bytes,
        };
        let text = || String::from_utf8_lossy(&bytes);
        let counts = match place.counts {
            Counts::Settings(format, settings) => {
                match settings::find(format, settings, &bytes, &self.system.git) {
                    Ok(found) => {
                        return self.add_settings(place, path, format, settings, found);
                    }
                    // Its own program may still make something of it.
                    Err(settings::Unreadable) => print(&[&bytes]),
                }
            }
            Counts::Lines(starts) => {
                let text = text();
                let lines: Vec<&str> = text.lines().filter(|line| starts(line)).collect();
                if lines.is_empty() {
                    return;
                }
                let lines = lines.join("\n");
                let print = print(&[lines.as_bytes()]);
                self.named.push((lines, 0, Below::of(path)));
                print
            }
            _ => {
                let is_empty = |line: &str| line.trim().is_empty() || line.starts_with('#');
                match place.what {
                    What::Shell | What::Settings if text().lines().all(is_empty) => return,
                    What::Program => {}
                    _ => self.named.push((text().into_owned(), 0, Below::of(path))),
                }
                print(&[&bytes])
            }
        };
        self.add(path, place.what, form, counts, mode, Some(&bytes));
    }

    fn add_settings(
        &mut self,
        place: &Place,
        path: &Path,
        format: Format,
        settings: &'static [Setting],
        found: Vec<settings::Found>,
    ) {
        for one in found {
            let text = one.text();
            let (first, last) = (one.name[0].as_str(), text.clone());
            if format == Format::Git && first.starts_with("include") {
                self.see_includes(path, settings, &one.value);
            }
            self.named.push((last, 0, Below::of(path)));
            let thing = Thing {
                path: Below::of(path),
                setting: Some(one.name.clone()),
                what: place.what,
                form: Form::Setting(format),
                print: print(&[text.as_bytes()]),
                mode: 0,
                text: None,
                content: None,
                because: None,
                value: Some(one.value),
                stamp: self.stamp.clone(),
            };
            self.things
                .insert((thing.path.clone(), Some(one.name)), thing);
        }
    }

    /// Git reads more files if one says so.
    fn see_includes(&mut self, path: &Path, settings: &'static [Setting], value: &Value) {
        let all = value.as_array().into_iter().flatten();
        for name in all.filter_map(Value::as_str) {
            let Some(other) = self.below(name, path.parent()) else {
                continue;
            };
            if self
                .things
                .keys()
                .any(|(path, _)| *path == Below::of(&other))
            {
                continue;
            }
            // It names no places of this list, so there is no end to what it can be called.
            if self.things.len() < MOST_IN_A_PLACE {
                let place = Place {
                    at: "",
                    ends: &[],
                    what: What::Settings,
                    counts: Counts::Settings(Format::Git, settings),
                };
                self.see(&place, &other);
            }
        }
    }

    /// Where a name in a text leads, if it is in the home folder.
    fn below(&self, name: &str, beside: Option<&Path>) -> Option<PathBuf> {
        let home = self.home.to_str()?;
        let starts = ["~/", "$HOME/", "${HOME}/", "%h/"];
        let rest = starts.iter().find_map(|start| name.strip_prefix(start));
        let rest = rest.or_else(|| name.strip_prefix(home)?.strip_prefix('/'));
        let path = match (rest, beside) {
            (Some(rest), _) => PathBuf::from(rest),
            (None, Some(beside)) if !name.starts_with('/') => beside.join(name),
            _ => return None,
        };
        let is_plain = |part: Component| matches!(part, Component::Normal(_));
        (path.components().next().is_some() && path.components().all(is_plain)).then_some(path)
    }

    fn see_nix_profile(&mut self, place: &Place, path: &Path, real: Option<PathBuf>, form: Form) {
        let Some(real) = real.filter(|real| real.is_dir()) else {
            return;
        };
        let mut starts: Vec<Vec<u8>> = Vec::new();
        let mut note = |folder: &str, only: Option<&BTreeSet<Vec<u8>>>| {
            let folder = real.join(folder);
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = entry.file_name();
                if only.is_none_or(|only| only.contains(name.as_bytes())) {
                    let real = fs::canonicalize(entry.path()).unwrap_or_default();
                    // Without the path of the profile itself, which is another one with each app.
                    starts.push([name.as_bytes(), b"\0", real.as_os_str().as_bytes()].concat());
                }
            }
        };
        note("bin", Some(&self.programs));
        note("share/applications", Some(&self.apps));
        for folder in [
            "share/systemd/user",
            "etc/xdg/systemd/user",
            "share/dbus-1/services",
            "etc/bash_completion.d",
            "etc/xdg/pipewire",
            "share/fish/vendor_conf.d",
        ] {
            note(folder, None);
        }
        if starts.is_empty() {
            return;
        }
        starts.sort();
        let print = print(&starts.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let form = match form {
            Form::File => Form::Odd,
            form => form,
        };
        self.add(path, place.what, form, print, 0, None);
    }

    fn add_odd(&mut self, path: &Path, what: What, why: &str) {
        self.stamp = stamp(&self.home.join(path)).unwrap_or_default().0;
        let print = print(&[why.as_bytes()]);
        self.add(path, what, Form::Odd, print, 0, None);
    }

    fn add(
        &mut self,
        path: &Path,
        what: What,
        form: Form,
        counts: String,
        mode: u32,
        bytes: Option<&[u8]>,
    ) {
        let bytes = bytes.filter(|bytes| bytes.len() as u64 <= KEPT);
        let text = bytes.map(|bytes| print(&[bytes]));
        let is_new = text.as_ref().is_some_and(|text| !self.known.contains(text));
        let thing = Thing {
            path: Below::of(path),
            setting: None,
            what,
            form,
            print: counts,
            mode,
            content: bytes.filter(|_| is_new).map(hex::encode),
            text,
            because: None,
            value: None,
            stamp: self.stamp.clone(),
        };
        self.things
            .entry((thing.path.clone(), None))
            .or_insert(thing);
    }

    /// A unit, a hook or a shell file often only names a script. Whoever changes that one changes what starts.
    fn follow_names(&mut self) {
        let mut count = 0;
        while let Some((text, depth, because)) = self.named.pop() {
            for word in words(&text) {
                let Some(path) = self.below(word, None) else {
                    continue;
                };
                let key = (Below::of(&path), None);
                if count >= MOST_NAMED || is_somebodys_work(&path) || self.things.contains_key(&key)
                {
                    continue;
                }
                let full = self.home.join(&path);
                self.stamp = stamp(&full).unwrap_or_default().0;
                let Ok(about) = fs::metadata(&full) else {
                    continue;
                };
                if !about.is_file() || about.len() > KEPT {
                    continue;
                }
                let Some(Content::Whole(bytes)) = read(&full) else {
                    continue;
                };
                if !is_script(&path, &bytes) {
                    continue;
                }
                count += 1;
                let form = match fs::read_link(&full) {
                    Ok(link) => Form::Link(Below::of(&link).0),
                    Err(_) => Form::File,
                };
                let mode = about.mode() & 0o7777;
                let counts = print(&[&bytes]);
                self.add(&path, What::Script, form, counts, mode, Some(&bytes));
                if let Some(thing) = self.things.get_mut(&key) {
                    thing.because = Some(because.clone());
                }
                if depth < LONGEST_CHAIN {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    self.named.push((text, depth + 1, because.clone()));
                }
            }
        }
    }
}

/// Everything in a text that could be a path.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let ends = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '`'
                    | '='
                    | ';'
                    | '&'
                    | '|'
                    | '('
                    | ')'
                    | '<'
                    | '>'
                    | ','
                    | '['
                    | ']'
                    | '\\'
                    | '!'
            )
    };
    text.split(ends).filter(|word| word.contains('/'))
}

/// Folders where people work, and those that change by themselves. What is in there isn't Doma's to put back.
fn is_somebodys_work(path: &Path) -> bool {
    let top = path.components().next();
    let is_hidden = top.is_some_and(|top| top.as_os_str().as_bytes().starts_with(b"."));
    !is_hidden
        || [
            ".cache",
            ".local/share/doma",
            ".local/state/doma",
            ".config/doma",
        ]
        .iter()
        .any(|own| path.starts_with(own))
}

fn is_script(path: &Path, bytes: &[u8]) -> bool {
    const ENDS: &[&str] = &[
        "sh", "bash", "zsh", "fish", "nu", "py", "js", "mjs", "cjs", "ts", "rb", "pl", "lua", "env",
    ];
    let end = path.extension().and_then(OsStr::to_str).unwrap_or_default();
    // `~/.cargo/env` has neither an ending nor a first line that says so.
    bytes.starts_with(b"#!") || ENDS.contains(&end) || path.file_name() == Some(OsStr::new("env"))
}

pub fn ends_with_one(name: &[u8], ends: &[&str]) -> bool {
    ends.is_empty() || ends.iter().any(|end| name.ends_with(end.as_bytes()))
}

/// Whether a name fits a pattern with one `*`.
pub fn matches(pattern: &[u8], name: &[u8]) -> bool {
    let Some(star) = pattern.iter().position(|byte| *byte == b'*') else {
        return pattern == name;
    };
    let (start, end) = (&pattern[..star], &pattern[star + 1..]);
    name.len() >= start.len() + end.len() && name.starts_with(start) && name.ends_with(end)
}

/// The link with `#` for each number, if it leads to a folder with a version in the home folder. `None` for any other link.
fn without_version(link: &Path, real: Option<&Path>) -> Option<Vec<u8>> {
    let is_version = |part: Component| {
        let part = part.as_os_str().as_bytes();
        part.first().is_some_and(u8::is_ascii_digit) && part.contains(&b'.')
    };
    if !link.components().any(is_version) || real?.starts_with("/nix/store") {
        return None;
    }
    let mut plain = Vec::new();
    for byte in link.as_os_str().as_bytes() {
        match byte {
            b'0'..=b'9' if plain.last() == Some(&b'#') => {}
            b'0'..=b'9' => plain.push(b'#'),
            byte => plain.push(*byte),
        }
    }
    Some(plain)
}

pub enum Content {
    Whole(Vec<u8>),
    /// A checksum of parts of it.
    Large(String),
}

/// `None` if it can't be read. Then no program of the owner can, either.
pub fn read(path: &Path) -> Option<Content> {
    // A pipe that somebody has put there in the meantime must not keep anybody waiting.
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let about = rustix::fs::fstat(&file).ok()?;
    if FileType::from_raw_mode(about.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut file = File::from(file);
    let size = about.st_size as u64;
    if size > WHOLE {
        return large(&mut file, size).ok().map(Content::Large);
    }
    let mut bytes = Vec::new();
    file.take(WHOLE + 1).read_to_end(&mut bytes).ok()?;
    Some(Content::Whole(bytes))
}

fn large(file: &mut File, size: u64) -> io::Result<String> {
    let mut parts = vec![size.to_le_bytes().to_vec()];
    for place in [0, size / 2, size - KEPT] {
        file.seek(SeekFrom::Start(place))?;
        let mut part = Vec::new();
        file.take(KEPT).read_to_end(&mut part)?;
        parts.push(part);
    }
    Ok(print(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_the_same_on_its_way_through_text() {
        for path in [&b".bashrc"[..], b"a b/%41\n\xff\xfe", "Büro/ä".as_bytes()] {
            let path = Path::new(OsStr::from_bytes(path));
            let text = Below::of(path);
            assert!(!text.as_str().contains('\n'));
            assert_eq!(text.path().unwrap(), path);
        }
        for text in [
            "",
            "/etc/x",
            "../x",
            "a/../../x",
            "a%",
            "a%zz",
            "a%00",
            "%2e%2e/x",
        ] {
            assert_eq!(Below(text.into()).path(), None, "{text}");
        }
    }

    #[test]
    fn a_program_that_updates_itself_keeps_its_place() {
        let of = |link: &str| without_version(Path::new(link), Some(Path::new("/home/a/x")));
        let old = of("/home/a/.local/share/claude/versions/2.1.99");
        assert!(old.is_some());
        assert_eq!(old, of("/home/a/.local/share/claude/versions/2.2.0"));
        assert_ne!(old, of("/home/a/.local/share/evil/versions/2.2.0"));
        assert_eq!(of("rustup"), None);
    }

    #[test]
    fn words_that_could_be_paths() {
        let text =
            "ExecStart=%h/.local/bin/x.sh --a\n. \"$HOME/.cargo/env\"; bash -c 'exec ~/.y/z.py'";
        let found: Vec<&str> = words(text).collect();
        assert_eq!(
            found,
            ["%h/.local/bin/x.sh", "$HOME/.cargo/env", "~/.y/z.py"]
        );
    }
}
