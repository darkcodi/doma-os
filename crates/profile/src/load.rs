//! Reading, checking and putting together profiles (docs/PROFILES.md).
//!
//! Loading happens in three steps. First every file is found and parsed, from the entry point through its imports to the
//! folders of single computers. Then each file is checked against the [`Schema`], which also brings its values into
//! their canonical form. Then the values are put together, for all computers or for one. Each step reports everything
//! that is wrong, and nothing is ever written.

// `lib.rs` belongs to the whole crate, so the schema hangs here.
#[path = "schema.rs"]
mod schema;

pub use schema::*;

use crate::{FileRule, Hardware, Problem, Problems, Scope, Setup};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Read as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use toml_edit::{ArrayOfTables, Document, Item, Table, TableLike, Value};

/// What a profile is read from, unless another entry point is named.
const ENTRY: &str = "doma.toml";
/// The folder with a folder for every computer.
const HOSTS: &str = "hosts";
const HARDWARE: &str = "hardware.toml";
/// Far more than anybody writes, and little enough to read at once. A profile can come from anyone.
const LARGEST_FILE: u64 = 1024 * 1024;
const MOST_FILES: usize = 256;
/// As in Linux itself.
const MOST_LINKS: usize = 40;
/// Mistakes in the syntax of one file that are worth reading. Later ones usually follow from the first.
const MOST_SYNTAX_ERRORS: usize = 10;
/// Nobody reads more than this, and a profile made to annoy could have millions.
const MOST_PROBLEMS: usize = 1000;
/// Looking for a similar name takes time, so only the first problems get a guess about a missing file.
const MOST_GUESSES: usize = 100;
/// Doma's own apps, which every computer has.
const OWN_APPS: &[&str] = &[
    "explorer",
    "settings",
    "software",
    "updates",
    "changes",
    "history",
    "search",
    "share",
    "about",
    "calculator",
    "notepad",
    "paint",
    "terminal",
    "devices",
    "minesweeper",
    "events",
    "printers",
    "services",
    "solitaire",
    "viewer",
    "tasks",
];

/// All files of a profile, checked, with their comments and spacing.
#[derive(Debug, Clone)]
pub struct Profile {
    pub(crate) root: PathBuf,
    pub(crate) entry: String,
    /// Every TOML file: the entry, its imports depth first, then each computer's own files by name.
    pub(crate) files: Vec<TomlFile>,
}

#[derive(Debug, Clone)]
pub(crate) struct TomlFile {
    /// Relative to the root, with forward slashes.
    pub path: String,
    /// The computer it belongs to, for files under `hosts/` and what they import.
    pub computer: Option<String>,
    /// `hardware.toml`, which has a schema of its own.
    pub hardware: bool,
    pub document: toml_edit::DocumentMut,
    /// The text as it was last read, to notice edits by hand. `None` if the file is new.
    pub on_disk: Option<String>,
    pub dirty: bool,
}

/// An entry under `[files]`, and whose it is. That decides where the copy in the repository is: in `home/` or in
/// `hosts/<name>/home/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct FileEntry {
    /// Starts with `~/`.
    pub path: String,
    pub rule: FileRule,
    /// `None` if the entry is for all computers.
    pub computer: Option<String>,
}

impl Profile {
    /// Reads `entry` (`doma.toml` unless named) and everything it imports, all computers included.
    /// Refuses missing inputs, cycles and paths that leave the root, also through a symbolic link.
    ///
    /// The folders of computers are always in `hosts/` at the root, whatever the entry point is.
    pub fn load(root: &Path, entry: Option<&str>) -> Result<Profile, Problems> {
        Profile::load_with(root, entry, Schema::current())
    }

    /// Like [`load`](Profile::load), for a profile that was made with another build. Its schema comes from
    /// [`Schema::from_json`]. Read the result with [`merged`](Profile::merged), because [`setup`](Profile::setup)
    /// knows only what this build knows.
    pub fn load_with(
        root: &Path,
        entry: Option<&str>,
        schema: &Schema,
    ) -> Result<Profile, Problems> {
        let mut reader = Reader::new(root);
        let entry = reader.entry(entry.unwrap_or(ENTRY))?;
        // A newer Doma may have changed anything, so every other message would be a guess.
        if let Some(source) = reader.sources.first()
            && let Some(p) = wrong_version(source, schema)
        {
            return Err(p.into());
        }
        // Without the entry point, nobody knows what belongs together.
        if reader.sources.is_empty() {
            return Err(Problems(reader.report.problems));
        }
        reader.follow_all();
        reader.computers();

        let sources = reader.sources;
        let mut checker = Checker::new(root, &entry, schema);
        checker.report = reader.report;
        checker.incomplete = reader.incomplete;
        let shared = checker.layer(sources.iter().filter(|s| s.is_part_of(None)));
        let computers: BTreeSet<&str> = sources
            .iter()
            .filter_map(|s| s.computer.as_deref())
            .collect();
        if computers.is_empty() {
            checker.require(&schema.profile, &[&shared]);
        }
        // What all have in common doesn't have to be complete, but every computer has to be.
        let mut missing: Vec<(Problem, Vec<&str>)> = Vec::new();
        for computer in &computers {
            let own = checker.layer(sources.iter().filter(|s| s.is_part_of(Some(computer))));
            for p in checker.missing(&schema.profile, &[&shared, &own]) {
                match missing.iter_mut().find(|(other, _)| *other == p) {
                    Some((_, on)) => on.push(computer),
                    None => missing.push((p, vec![computer])),
                }
            }
        }
        for (mut p, on) in missing {
            if on.len() < computers.len() {
                p.message += &format!(". It is missing on {}.", one_of_these(&on, "and"));
            }
            checker.report.add(p);
        }
        for source in sources.iter().filter(|s| s.hardware) {
            let hardware = checker.layer([source]);
            checker.require(&schema.hardware, &[&hardware]);
        }
        checker.report.finish(&reader.order)?;
        Ok(Profile {
            root: root.to_owned(),
            entry,
            files: sources.into_iter().map(TomlFile::from).collect(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The names of all computers that have files of their own, sorted.
    pub fn computers(&self) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .files
            .iter()
            .filter_map(|f| f.computer.as_ref())
            .collect();
        names.into_iter().cloned().collect()
    }

    /// Everything put together for one computer. `None`: only what they have in common. A section that needs something
    /// each computer has for itself isn't in there, such as a full name without the login name.
    ///
    /// Paths of assets are relative to the root, shortcuts and folders are in their canonical form, and every switch
    /// under `services` is there. Lists whose order means nothing are sorted, so that it doesn't matter which file
    /// something is in. Works on the files in memory, so it also checks edits that aren't saved yet.
    pub fn setup(&self, computer: Option<&str>) -> Result<Setup, Problems> {
        let schema = Schema::current();
        let mut merged = self.merged(computer, schema)?;
        if self.is_common_part(computer) {
            leave_out_unfinished(&schema.profile, &mut merged);
        }
        serde_json::from_value(merged).map_err(|e| disagreement(&self.entry, &e))
    }

    /// Whether this is only a part of what each computer has.
    fn is_common_part(&self, computer: Option<&str>) -> bool {
        computer.is_none() && self.files.iter().any(|f| f.computer.is_some())
    }

    /// Everything put together for one computer, as data in the form of the given schema, with its defaults.
    pub fn merged(&self, computer: Option<&str>, schema: &Schema) -> Result<Json, Problems> {
        let mut merged = self.written(computer, schema)?;
        for entry in &schema.profile {
            fill_in(entry, &mut merged);
        }
        Ok(merged)
    }

    /// Like [`merged`](Profile::merged), but only what somebody wrote down.
    fn written(&self, computer: Option<&str>, schema: &Schema) -> Result<Json, Problems> {
        self.known(computer)?;
        let sources = self.sources(|f| !f.hardware && belongs_to(f, computer))?;
        let mut checker = Checker::new(&self.root, &self.entry, schema);
        let [shared, own] = checker.layers(&sources, self.is_common_part(computer));
        let order: Vec<String> = sources.iter().map(|s| s.path.clone()).collect();
        checker.report.finish(&order)?;
        Ok(merge(&schema.profile, &shared, &own))
    }

    /// The disks, displays and drivers of one computer. An error with the code `missing-input` if there is no
    /// `hardware.toml` for it.
    pub fn hardware(&self, computer: &str) -> Result<Hardware, Problems> {
        self.known(Some(computer))?;
        let schema = Schema::current();
        let sources = self.sources(|f| f.hardware && f.computer.as_deref() == Some(computer))?;
        let Some(source) = sources.first() else {
            let path = format!("{HOSTS}/{computer}/{HARDWARE}");
            let message = format!(
                "this file doesn't exist, so nobody knows the disks and drivers of {computer}. Doma writes it when you install it there."
            );
            return Err(problem("missing-input", Some(&path), None, message).into());
        };
        let mut checker = Checker::new(&self.root, &self.entry, schema);
        let layer = checker.layer([source]);
        checker.require(&schema.hardware, &[&layer]);
        checker.report.finish(&[])?;
        let merged = merge(&schema.hardware, &layer, &Layer::new(schema));
        serde_json::from_value(merged).map_err(|e| disagreement(&source.path, &e))
    }

    /// Files the profile needs besides TOML, relative to the root and without symbolic links: what
    /// [`setup`](Profile::setup) names for the same computer. Included files aren't assets, and neither are secrets.
    pub fn assets(&self, computer: Option<&str>) -> Vec<String> {
        let schema = Schema::current();
        let Ok(sources) = self.sources(|f| !f.hardware && belongs_to(f, computer)) else {
            return Vec::new();
        };
        // Whatever else is wrong in the profile, these files are there.
        let [shared, own] = Checker::new(&self.root, &self.entry, schema)
            .layers(&sources, self.is_common_part(computer));
        let merged = merge(&schema.profile, &shared, &own);
        let mut assets = BTreeSet::new();
        for entry in &schema.profile {
            if let Some(value) = at(&merged, &entry.key) {
                collect_assets(&entry.value, value, &mut assets);
            }
        }
        assets.into_iter().collect()
    }

    /// Every entry under `[files]` that counts for one computer, sorted by path. A computer's own entry replaces the
    /// shared one for the same path.
    pub fn file_entries(&self, computer: Option<&str>) -> Result<Vec<FileEntry>, Problems> {
        self.known(computer)?;
        let schema = Schema::current();
        let sources = self.sources(|f| !f.hardware && belongs_to(f, computer))?;
        let mut checker = Checker::new(&self.root, &self.entry, schema);
        let [shared, own] = checker.layers(&sources, self.is_common_part(computer));
        let order: Vec<String> = sources.iter().map(|s| s.path.clone()).collect();
        checker.report.finish(&order)?;
        let Some(files) = schema.profile.iter().position(|e| e.key == "files") else {
            return Ok(Vec::new());
        };
        let mut entries: Vec<FileEntry> = Vec::new();
        for (layer, computer) in [(&own, computer), (&shared, None)] {
            for found in &layer.found[files] {
                if computer.is_none() && own.seen[files].contains_key(&found.identity) {
                    continue;
                }
                entries.push(FileEntry {
                    path: found.identity.clone(),
                    rule: serde_json::from_value(found.value.clone())
                        .map_err(|e| disagreement(&found.file, &e))?,
                    computer: computer.map(String::from),
                });
            }
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }

    /// The profile in a single TOML file: every import merged in, for one computer, nothing private.
    ///
    /// Left out are private settings, those that need a file, and folders to keep whose names could give something away
    /// (docs/PROFILES.md, "Files in your repository"). Comments stay behind as well, because they are notes to oneself.
    pub fn to_single_file(&self, computer: Option<&str>) -> Result<String, Problems> {
        let schema = Schema::current();
        let mut merged = self.written(computer, schema)?;
        for entry in &schema.profile {
            // Without these three, nobody could say what the file is.
            if ["schema", "name", "build"].contains(&entry.key.as_str()) {
                fill_in(entry, &mut merged);
            }
        }
        if let Some(Json::Array(folders)) = merged.pointer_mut("/keep/folders") {
            folders.retain(|f| f.as_str().is_some_and(is_a_usual_name));
        }
        leave_out_passwords(&mut merged);
        // A file on its own can't carry others.
        let goes_along = |e: &&Entry| e.scope == Scope::System && !needs_files(&e.value);
        Ok(write_toml(
            schema.profile.iter().filter(goes_along),
            &merged,
        ))
    }

    /// What somebody may want to know about a profile that is fine. Nothing here stops anything.
    pub fn notices(&self, computer: Option<&str>) -> Vec<Problem> {
        let notice = |code: &str, message: String| problem(code, None, None, message);
        let mut notices = Vec::new();
        for path in self.unused_files() {
            notices.push(notice(
                "unused-file",
                format!("{} isn't imported by any file.", shown(&path)),
            ));
        }
        let Ok(setup) = self.setup(computer) else {
            return notices;
        };
        // What isn't in the common part may still be on every computer.
        let complete = !self.is_common_part(computer);
        let zone = &setup.system.time_zone;
        if let Err(near) = known_time_zone(zone) {
            let hint = near.map(|near| format!(" Did you mean \"{near}\"?"));
            notices.push(notice(
                "unknown-time-zone",
                format!(
                    "Doma doesn't know the time zone \"{}\".{}",
                    shown(zone),
                    hint.unwrap_or_default()
                ),
            ));
        }
        for wifi in &setup.wifi {
            if let Some(password) = &wifi.password
                && complete
                && !self.has_secret(password, computer)
            {
                notices.push(notice(
                    "secret-missing",
                    format!(
                        "The password for the network \"{}\" isn't in this profile. There is no secrets/{}.age.",
                        shown(&wifi.name),
                        shown(password)
                    ),
                ));
            }
        }
        for shortcut in &setup.shortcuts {
            let keys = shown(&shortcut.keys);
            if let Some(app) = &shortcut.open
                && complete
                && !OWN_APPS.contains(&app.as_str())
                && !setup.software.apps.contains(app)
            {
                notices.push(notice(
                    "app-not-here",
                    format!(
                        "{} opens {}, which isn't on this computer.",
                        keys.replace('+', " + "),
                        shown(app)
                    ),
                ));
            }
            if takes_a_typing_key(&shortcut.keys) {
                notices.push(notice(
                    "bare-key",
                    format!(
                        "\"{keys}\" works without Ctrl, Alt or Super, so you can't type it any more."
                    ),
                ));
            }
        }
        notices
    }

    /// TOML files next to those of the profile that nobody imports, which may be a typo. `origin.toml` says where a copy
    /// of somebody else's profile came from.
    fn unused_files(&self) -> BTreeSet<String> {
        let real = |path: &str| match resolve(&self.root, "", path) {
            Ok(Target::File(real)) => real,
            _ => path.to_owned(),
        };
        // An import can name a link. Then the profile needs the link as well as the file it leads to.
        let used: HashSet<String> = self.files.iter().map(|f| real(&f.path)).collect();
        let folders: BTreeSet<&str> = self.files.iter().map(|f| folder_of(&f.path)).collect();
        let mut unused = BTreeSet::new();
        for folder in folders {
            for name in names_in(&self.root.join(folder)) {
                let path = if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                };
                let is_file = || fs::metadata(self.root.join(&path)).is_ok_and(|m| m.is_file());
                let is_ours = || path == "origin.toml" || used.contains(&real(&path));
                if path.ends_with(".toml") && is_file() && !is_ours() {
                    unused.insert(path);
                }
            }
        }
        unused
    }

    /// Whether there is an encrypted password with this name, for all computers or for this one.
    fn has_secret(&self, name: &str, computer: Option<&str>) -> bool {
        let there = |folder: &Path| folder.join("secrets").join(format!("{name}.age")).is_file();
        there(&self.root)
            || computer.is_some_and(|computer| there(&self.root.join(HOSTS).join(computer)))
    }

    /// Whether the profile has this computer.
    fn known(&self, computer: Option<&str>) -> Result<(), Problem> {
        let Some(computer) = computer else {
            return Ok(());
        };
        let computers = self.computers();
        if computers.iter().any(|c| c == computer) {
            return Ok(());
        }
        let mut message = format!(
            "There is no computer \"{}\" in this profile.",
            shown(computer)
        );
        if let Some(name) = closest(computer, computers.iter().map(String::as_str)) {
            message += &format!(" Did you mean \"{name}\"?");
        } else if !computers.is_empty() {
            message += &format!(" It has {}.", one_of_these(&computers, "and"));
        }
        Err(problem("unknown-computer", None, None, message))
    }

    /// The files as they are in memory, with the lines they would have on the disk.
    fn sources(&self, wanted: impl Fn(&TomlFile) -> bool) -> Result<Vec<Source>, Problems> {
        let mut problems = Vec::new();
        let mut sources = Vec::new();
        for file in self.files.iter().filter(|f| wanted(f)) {
            let text = file.document.to_string();
            match Source::parse(&file.path, file.computer.as_deref(), file.hardware, text) {
                Ok(source) => sources.push(source),
                Err(mut found) => problems.append(&mut found),
            }
        }
        if problems.is_empty() {
            Ok(sources)
        } else {
            Err(Problems(problems))
        }
    }
}

/// Whether a file counts for this computer: what all have in common, and its own files.
fn belongs_to(file: &TomlFile, computer: Option<&str>) -> bool {
    file.computer.is_none() || file.computer.as_deref() == computer
}

/// Whether a name can be the name of a computer, which is also its hostname. Capitals are left out, because two folders
/// that differ only in those would be a trap.
pub fn check_computer_name(name: &str) -> Result<(), Problem> {
    let good = (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name != "localhost";
    if good {
        return Ok(());
    }
    Err(problem(
        "bad-computer-name",
        None,
        None,
        format!(
            "\"{}\" can't be the name of a computer. Use small letters, digits and \"-\".",
            shown(name)
        ),
    ))
}

/// The name of a file can come from anyone, like everything else in a profile, and it is printed with the message.
fn problem(code: &str, file: Option<&str>, line: Option<usize>, message: String) -> Problem {
    Problem {
        code: code.into(),
        file: file.map(printable),
        line,
        message,
    }
}

/// Everything that is wrong, up to a point.
#[derive(Default)]
struct Report {
    problems: Vec<Problem>,
    more: bool,
}

impl Report {
    fn add(&mut self, problem: Problem) {
        if !self.is_full() {
            self.problems.push(problem);
        }
    }

    /// Whether to stop looking. Then there may be more.
    fn is_full(&mut self) -> bool {
        self.more |= self.problems.len() >= MOST_PROBLEMS;
        self.more
    }

    fn may_guess(&self) -> bool {
        self.problems.len() < MOST_GUESSES
    }

    /// All problems, in the order somebody would fix them: file by file, from top to bottom.
    fn finish(mut self, order: &[String]) -> Result<(), Problems> {
        if self.problems.is_empty() {
            return Ok(());
        }
        let position: HashMap<String, usize> = order
            .iter()
            .enumerate()
            .map(|(i, path)| (printable(path), i))
            .collect();
        self.problems.sort_by_key(|p| {
            let file = p.file.as_deref().unwrap_or_default();
            (position.get(file).copied().unwrap_or(order.len()), p.line)
        });
        // What all computers have in common is looked at once for each of them.
        let mut seen = HashSet::new();
        self.problems
            .retain(|p| seen.insert((p.file.clone(), p.line, p.message.clone())));
        if self.more {
            let message = "There may be more problems. Fix these first.".to_owned();
            self.problems
                .push(problem("more-problems", None, None, message));
        }
        Err(Problems(self.problems))
    }
}

/// The schema let something through that [`Setup`] can't hold. Tests make sure that this can't happen.
fn disagreement(file: &str, e: &serde_json::Error) -> Problems {
    let message = format!(
        "Doma checked this profile and still can't read it: {}. Please report this.",
        shown(&e.to_string())
    );
    problem("internal", Some(file), None, message).into()
}

/// Whether there is nothing with this name. Any other error means that there may be something.
fn is_absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory | io::ErrorKind::InvalidFilename
    )
}

fn in_words(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "you aren't allowed to read it".into(),
        io::ErrorKind::NotFound => "it isn't there any more".into(),
        _ => shown(&e.to_string()),
    }
}

/// `thinkpad` for `hosts/thinkpad/doma.toml`.
fn computer_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(HOSTS)?.strip_prefix('/')?;
    rest.split_once('/').map(|(computer, _)| computer)
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The names in a folder, sorted. Nothing if it can't be read, and never endless.
fn names_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .take(10_000)
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

// Step 1: finding and parsing every file.

/// A parsed file that still knows where everything was.
struct Source {
    path: String,
    computer: Option<String>,
    hardware: bool,
    document: Document<String>,
    /// Where each line starts.
    lines: Vec<usize>,
}

impl Source {
    fn parse(
        path: &str,
        computer: Option<&str>,
        hardware: bool,
        text: String,
    ) -> Result<Source, Vec<Problem>> {
        let lines: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let first = match Document::parse(text.clone()) {
            Ok(document) => {
                return Ok(Source {
                    path: path.into(),
                    computer: computer.map(String::from),
                    hardware,
                    document,
                    lines,
                });
            }
            Err(e) => e,
        };
        // This parser stops at the first mistake. The other one goes on.
        let (_, all) = toml::de::DeTable::parse_recoverable(&text);
        let mut found: Vec<(Option<usize>, &str)> = all
            .iter()
            .map(|e| (e.span().map(|s| line_at(&lines, s.start)), e.message()))
            .collect();
        if found.is_empty() {
            let line = first.span().map(|s| line_at(&lines, s.start));
            found.push((line, first.message()));
        }
        found.sort_by_key(|(line, _)| *line);
        // One mistake often makes several messages about the same line.
        found.dedup_by_key(|(line, _)| *line);
        found.truncate(MOST_SYNTAX_ERRORS);
        Err(found
            .into_iter()
            .map(|(line, message)| {
                let message = format!("not valid TOML: {}", printable(message));
                problem("syntax", Some(path), line, message)
            })
            .collect())
    }

    fn line(&self, span: Option<Range<usize>>) -> Option<usize> {
        span.map(|s| line_at(&self.lines, s.start))
    }

    /// Where a key in one of this file's tables is.
    fn line_of(&self, table: &dyn TableLike, key: &str) -> Option<usize> {
        self.line(table.key(key).and_then(|k| k.span()))
    }

    /// Whether it is one of a computer's own files, or with `None`, of those that all have in common.
    fn is_part_of(&self, computer: Option<&str>) -> bool {
        !self.hardware && self.computer.as_deref() == computer
    }
}

fn line_at(lines: &[usize], offset: usize) -> usize {
    lines.partition_point(|start| *start <= offset)
}

impl From<Source> for TomlFile {
    fn from(source: Source) -> Self {
        let on_disk = source.document.raw().to_owned();
        TomlFile {
            path: source.path,
            computer: source.computer,
            hardware: source.hardware,
            document: source.document.into_mut(),
            on_disk: Some(on_disk),
            dirty: false,
        }
    }
}

struct Import {
    /// Relative to the root, without links. Two names for one file lead to the same path.
    path: String,
    line: Option<usize>,
}

/// Who read a file first.
struct Reading {
    computer: Option<String>,
    /// The file that imports it. `None` for `doma.toml` and the files of computers, which are read without an import.
    importer: Option<String>,
}

/// A file whose imports are being read.
struct Open {
    path: String,
    /// The same without links.
    real: String,
    imports: std::vec::IntoIter<Import>,
}

struct Reader<'a> {
    root: &'a Path,
    sources: Vec<Source>,
    /// Every file that was read or tried, in the order it was found.
    order: Vec<String>,
    /// The same by their paths without links.
    readings: HashMap<String, Reading>,
    open: Vec<Open>,
    report: Report,
    /// A file is missing or can't be read, so nobody can say that a setting is missing.
    incomplete: bool,
}

impl<'a> Reader<'a> {
    fn new(root: &'a Path) -> Self {
        Reader {
            root,
            sources: Vec::new(),
            order: Vec::new(),
            readings: HashMap::new(),
            open: Vec::new(),
            report: Report::default(),
            incomplete: false,
        }
    }

    fn guess(&self) -> Option<&'a Path> {
        self.report.may_guess().then_some(self.root)
    }

    /// Finds and reads the entry point. Returns its path. If the file is there but can't be understood, there are
    /// problems and no source.
    fn entry(&mut self, named: &str) -> Result<String, Problem> {
        let source = printable(&self.root.to_string_lossy());
        match fs::metadata(self.root) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                let message =
                    format!("{source} isn't a folder. A profile is a folder with a {ENTRY} in it.");
                return Err(problem("missing-entry", None, None, message));
            }
            Err(e) => {
                let message = match e.kind() {
                    io::ErrorKind::NotFound => format!("{source} doesn't exist."),
                    _ => format!("{source} can't be opened: {}.", in_words(&e)),
                };
                return Err(problem("missing-entry", None, None, message));
            }
        }
        if !named.is_empty() && Format::Asset.check(named).is_err() {
            let message = format!("\"{}\" can't be the name of a file", shown(named));
            return Err(problem("missing-entry", None, None, message));
        }
        let (path, real) = match resolve(self.root, "", named) {
            Ok(Target::File(real)) => (tidy(named).unwrap_or_else(|| real.clone()), real),
            Ok(Target::Folder(_)) => {
                let (code, message) = Unreachable::Folder.explain(self.guess(), named);
                return Err(problem(code, None, None, message));
            }
            Err(why @ Unreachable::Missing { .. }) => {
                let hint = match why.near(self.root, named) {
                    Some(name) => format!("Did you mean \"{name}\"?"),
                    None => "Name another file if the profile starts elsewhere.".into(),
                };
                let message = format!("not found in {source}. {hint}");
                return Err(problem("missing-entry", Some(named), None, message));
            }
            Err(why) => {
                let (code, message) = why.explain(self.guess(), named);
                return Err(problem(code, None, None, message));
            }
        };
        if let Some(computer) = computer_of(&path) {
            let message = format!(
                "this file says only what is different on {}. Open {ENTRY} instead.",
                shown(computer)
            );
            return Err(problem("wrong-place", Some(&path), None, message));
        }
        self.read(path.clone(), real, None, false, None);
        Ok(path)
    }

    /// Reads one file. If it could be read, it is open afterwards, and its imports are next.
    fn read(
        &mut self,
        path: String,
        real: String,
        computer: Option<&str>,
        hardware: bool,
        importer: Option<(&str, Option<usize>)>,
    ) {
        if self.order.len() >= MOST_FILES {
            // Once is enough.
            let said = |p: &Problem| p.code == "too-many-files";
            if !self.report.problems.iter().any(said) {
                let (file, line) = importer.unwrap_or((&path, None));
                let message = format!("a profile can have up to {MOST_FILES} TOML files");
                self.report
                    .add(problem("too-many-files", Some(file), line, message));
            }
            self.incomplete = true;
            return;
        }
        self.order.push(path.clone());
        let reading = Reading {
            computer: computer.map(String::from),
            importer: importer.map(|(file, _)| file.to_owned()),
        };
        self.readings.insert(real.clone(), reading);
        let source = read_text(&self.root.join(&real), &path)
            .map_err(|p| vec![p])
            .and_then(|text| Source::parse(&path, computer, hardware, text));
        match source {
            Ok(source) => {
                let imports = if hardware {
                    Vec::new()
                } else {
                    self.imports(&source)
                };
                self.sources.push(source);
                self.open.push(Open {
                    path,
                    real,
                    imports: imports.into_iter(),
                });
            }
            Err(problems) => {
                for p in problems {
                    self.report.add(p);
                }
                self.incomplete = true;
            }
        }
    }

    /// The files that a file imports, as far as they are there.
    fn imports(&mut self, source: &Source) -> Vec<Import> {
        const EXPECTED: &str = "a list of files such as [\"shortcuts.toml\"]";
        let table = source.document.as_table();
        let Some((key, item)) = table.get_key_value("imports") else {
            return Vec::new();
        };
        let Some(list) = item.as_array() else {
            let found = Node::of(item).map_or_else(String::new, Node::found);
            let message = format!("\"imports\" has to be {EXPECTED}, not {found}");
            let line = source.line(key.span());
            self.report
                .add(problem("wrong-type", Some(&source.path), line, message));
            self.incomplete = true;
            return Vec::new();
        };
        let mut imports = Vec::new();
        for value in list {
            let line = source.line(value.span());
            match self.import(source, Node::Value(value)) {
                Ok(path) => imports.push(Import { path, line }),
                Err((code, message)) => {
                    self.report
                        .add(problem(code, Some(&source.path), line, message));
                    self.incomplete = true;
                }
            }
        }
        imports
    }

    fn import(&self, source: &Source, node: Node<'_>) -> Result<String, (&'static str, String)> {
        let Node::Value(Value::String(text)) = node else {
            let message = format!(
                "a file to import has to be text in quotes, not {}",
                node.found()
            );
            return Err(("wrong-type", message));
        };
        let text = text.value();
        if Format::Asset.check(text).is_err() {
            let message = format!("\"{}\" can't be the name of a file", shown(text));
            return Err(("missing-input", message));
        }
        let path = match resolve(self.root, folder_of(&source.path), text) {
            Ok(Target::File(path)) => path,
            Ok(Target::Folder(_)) => return Err(Unreachable::Folder.explain(self.guess(), text)),
            Err(why) => return Err(why.explain(self.guess(), text)),
        };
        // Files in the folder of a computer.
        let Some(computer) = computer_of(&path) else {
            return Ok(path);
        };
        if path == format!("{HOSTS}/{computer}/{HARDWARE}") {
            let message = format!(
                "\"{}\" is read without an import. Remove it from this list.",
                shown(text)
            );
            return Err(("wrong-place", message));
        }
        if source.computer.as_deref() != Some(computer) {
            let message = format!(
                "\"{}\" belongs to {}. Only the files of that computer can import it.",
                shown(text),
                shown(computer)
            );
            return Err(("wrong-place", message));
        }
        Ok(path)
    }

    /// Reads everything that the open files import, depth first.
    fn follow_all(&mut self) {
        while let Some(open) = self.open.last_mut() {
            let Some(import) = open.imports.next() else {
                self.open.pop();
                continue;
            };
            let importer = open.path.clone();
            let computer = self
                .readings
                .get(&open.real)
                .and_then(|r| r.computer.clone());
            let mut refuse = |code: &str, message: String| {
                self.report
                    .add(problem(code, Some(&importer), import.line, message));
            };
            if let Some(start) = self.open.iter().position(|o| o.real == import.path) {
                let circle: Vec<String> = self.open[start..]
                    .iter()
                    .chain([&self.open[start]])
                    .map(|o| shown(&o.path))
                    .collect();
                refuse(
                    "import-cycle",
                    format!("these files import each other: {}", circle.join(", ")),
                );
                continue;
            }
            match self.readings.get(&import.path) {
                // Two files may import the same third one. It counts once.
                Some(first) if first.computer == computer => {}
                Some(first) => {
                    let already = match (&first.importer, &first.computer) {
                        (Some(importer), _) => format!("already imported by {}", shown(importer)),
                        (None, _) => "already read without an import".into(),
                    };
                    refuse(
                        "import-in-two-layers",
                        format!(
                            "\"{}\" is {already}. A file is for all computers or for one of them.",
                            shown(&import.path)
                        ),
                    );
                }
                None => self.read(
                    import.path.clone(),
                    import.path,
                    computer.as_deref(),
                    false,
                    Some((&importer, import.line)),
                ),
            }
        }
    }

    /// Reads the files in `hosts/`, in the order of the computers' names.
    fn computers(&mut self) {
        let Some(hosts) = self.folder(HOSTS) else {
            return;
        };
        if let Err(e) = fs::read_dir(self.root.join(&hosts)) {
            let message = format!("this folder can't be read: {}", in_words(&e));
            self.report
                .add(problem("unreadable", Some(HOSTS), None, message));
            self.incomplete = true;
            return;
        }
        for name in names_in(&self.root.join(&hosts)) {
            let folder = format!("{HOSTS}/{name}");
            if name.starts_with('.') || self.folder(&folder).is_none() {
                continue;
            }
            let mut own = Vec::new();
            let mut closed = None;
            for file in [ENTRY, HARDWARE] {
                let path = format!("{folder}/{file}");
                // A link that leads nowhere is there, too.
                match fs::symlink_metadata(self.root.join(&path)) {
                    Ok(_) => own.push(path),
                    Err(e) if is_absent(&e) => {}
                    Err(e) => closed = Some(e),
                }
            }
            if let Some(e) = closed {
                let message = format!("this folder can't be read: {}", in_words(&e));
                self.report
                    .add(problem("unreadable", Some(&folder), None, message));
                self.incomplete = true;
                continue;
            }
            if own.is_empty() {
                continue;
            }
            if check_computer_name(&name).is_err() {
                let message =
                    "this can't be the name of a computer. Use small letters, digits and \"-\"."
                        .to_owned();
                self.report
                    .add(problem("bad-computer-name", Some(&folder), None, message));
                continue;
            }
            for path in own {
                self.own_file(path, &name);
            }
        }
    }

    /// The path without links of a folder in the profile, if there is one. A link that leads out is a problem.
    fn folder(&mut self, path: &str) -> Option<String> {
        if fs::symlink_metadata(self.root.join(path)).is_err_and(|e| is_absent(&e)) {
            return None;
        }
        match resolve(self.root, "", path) {
            Ok(Target::Folder(real)) => Some(real),
            Ok(Target::File(_)) | Err(Unreachable::Special) => None,
            Err(why) => {
                let (code, message) = why.explain(self.guess(), path);
                self.report.add(problem(code, Some(path), None, message));
                self.incomplete = true;
                None
            }
        }
    }

    /// Reads `hosts/<name>/doma.toml` with its imports, or `hosts/<name>/hardware.toml`.
    fn own_file(&mut self, path: String, computer: &str) {
        let refused = match resolve(self.root, "", &path) {
            Ok(Target::File(real)) => match self.readings.get(&real) {
                None => {
                    let hardware = path.ends_with(HARDWARE);
                    self.read(path, real, Some(computer), hardware, None);
                    self.follow_all();
                    return;
                }
                // Only a link can lead to a file that somebody else has.
                Some(_) => (
                    "import-in-two-layers",
                    format!(
                        "this is a link to \"{}\", which is already read. A file is for all computers or for one of them.",
                        shown(&real)
                    ),
                ),
            },
            Ok(Target::Folder(_)) => Unreachable::Folder.explain(self.guess(), &path),
            Err(why) => why.explain(self.guess(), &path),
        };
        let (code, message) = refused;
        self.report.add(problem(code, Some(&path), None, message));
        self.incomplete = true;
    }
}

fn read_text(file: &Path, path: &str) -> Result<String, Problem> {
    let mut bytes = Vec::new();
    fs::File::open(file)
        .and_then(|file| file.take(LARGEST_FILE + 1).read_to_end(&mut bytes))
        .map_err(|e| {
            let message = format!("this file can't be read: {}", in_words(&e));
            problem("unreadable", Some(path), None, message)
        })?;
    if bytes.len() as u64 > LARGEST_FILE {
        let message = "larger than 1 MiB".to_owned();
        return Err(problem("too-large", Some(path), None, message));
    }
    String::from_utf8(bytes).map_err(|e| {
        let good = &e.as_bytes()[..e.utf8_error().valid_up_to()];
        let line = 1 + good.iter().filter(|b| **b == b'\n').count();
        let message = "this isn't text in UTF-8".to_owned();
        problem("not-text", Some(path), Some(line), message)
    })
}

/// Whether the entry point needs another Doma than the one that the schema belongs to.
fn wrong_version(source: &Source, schema: &Schema) -> Option<Problem> {
    let (key, item) = source.document.as_table().get_key_value("schema")?;
    let version = item.as_integer()?;
    let newest = schema.version;
    let (code, message) = match version.cmp(&newest.into()) {
        Ordering::Greater => (
            "newer-schema",
            format!(
                "made for a newer Doma. It has schema {version}, and this version reads up to {newest}. Nothing was changed."
            ),
        ),
        Ordering::Less if version >= 1 => (
            "older-schema",
            format!(
                "made for an older Doma. It has schema {version}, and this version writes schema {newest}. Upgrade the profile first."
            ),
        ),
        _ => return None,
    };
    let line = source.line(key.span());
    Some(problem(code, Some(&source.path), line, message))
}

// Paths inside the profile.

#[derive(Debug, PartialEq)]
enum Target {
    /// Relative to the root, without `..` and without links.
    File(String),
    Folder(String),
}

#[derive(Debug, PartialEq)]
enum Unreachable {
    /// Absolute, or in the home folder.
    Absolute,
    /// More `..` than there are folders.
    Outside,
    /// This symbolic link leads out of the profile.
    LinkOutside(String),
    /// This symbolic link leads to nothing, or round in a circle.
    LinkNowhere(String),
    /// This symbolic link leads to a name with characters that a terminal would act on. Nobody can write such a name in a
    /// profile, so none gets in through a link either.
    LinkToOddName(String),
    /// An address such as `https://…`.
    Address,
    /// Nothing with this name in this folder.
    Missing {
        folder: String,
        name: String,
    },
    Folder,
    /// Neither a file nor a folder, such as a pipe.
    Special,
    Unreadable(String),
}

/// A path without `.` and doubled slashes, or `None` if it has a `..`, whose meaning depends on links.
fn tidy(path: &str) -> Option<String> {
    let names: Vec<&str> = path
        .split('/')
        .filter(|n| !matches!(*n, "" | "."))
        .collect();
    (!names.contains(&"..")).then(|| names.join("/"))
}

/// Finds what a path means in a file in `folder`, which is relative to the root.
///
/// Every symbolic link on the way is followed by hand, name by name. A link may point anywhere, and even looking at files
/// outside the profile would be too much.
fn resolve(root: &Path, folder: &str, path: &str) -> Result<Target, Unreachable> {
    if path.starts_with('/') || path == "~" || path.starts_with("~/") {
        return Err(Unreachable::Absolute);
    }
    if path.contains("://") {
        return Err(Unreachable::Address);
    }
    // First on paper, whether the names in it exist or not.
    let mut depth = 0usize;
    for name in folder.split('/').chain(path.split('/')) {
        match name {
            "" | "." => {}
            ".." => depth = depth.checked_sub(1).ok_or(Unreachable::Outside)?,
            _ => depth += 1,
        }
    }
    let start = match walk(root, Vec::new(), folder) {
        Ok(Target::Folder(real)) => real,
        // Nobody has saved a file there yet.
        _ => folder.to_owned(),
    };
    let start = start
        .split('/')
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect();
    walk(root, start, path)
}

fn walk(root: &Path, mut reached: Vec<String>, path: &str) -> Result<Target, Unreachable> {
    let mut ahead: VecDeque<(String, Option<String>)> =
        path.split('/').map(|name| (name.into(), None)).collect();
    let mut links = 0;
    let mut is_folder = true;
    while let Some((name, link)) = ahead.pop_front() {
        match name.as_str() {
            "" | "." => continue,
            ".." => {
                if reached.pop().is_none() {
                    return Err(link.map_or(Unreachable::Outside, Unreachable::LinkOutside));
                }
                is_folder = true;
                continue;
            }
            _ => {}
        }
        let folder = reached.join("/");
        reached.push(name.clone());
        let here = reached.join("/");
        let found = match fs::symlink_metadata(root.join(&here)) {
            Ok(found) => found,
            Err(e) => {
                return Err(match link {
                    _ if !is_absent(&e) => Unreachable::Unreadable(in_words(&e)),
                    Some(link) => Unreachable::LinkNowhere(link),
                    None => Unreachable::Missing { folder, name },
                });
            }
        };
        if found.is_symlink() {
            // The first link is the one that somebody can find by the path they wrote.
            let link = link.unwrap_or_else(|| here.clone());
            links += 1;
            if links > MOST_LINKS {
                return Err(Unreachable::LinkNowhere(link));
            }
            let to = fs::read_link(root.join(&here))
                .map_err(|e| Unreachable::Unreadable(in_words(&e)))?;
            // An absolute link means something else on every computer, even if it leads back here on this one.
            let Some(to) = to.to_str().filter(|to| !to.starts_with('/')) else {
                return Err(Unreachable::LinkOutside(link));
            };
            if printable(to) != to {
                return Err(Unreachable::LinkToOddName(link));
            }
            reached.pop();
            for name in to.split('/').rev() {
                ahead.push_front((name.into(), Some(link.clone())));
            }
        } else if found.is_dir() || found.is_file() {
            is_folder = found.is_dir();
        } else {
            return Err(Unreachable::Special);
        }
    }
    let reached = reached.join("/");
    Ok(if is_folder {
        Target::Folder(reached)
    } else {
        Target::File(reached)
    })
}

impl Unreachable {
    /// The code of the problem, and a sentence about the path as somebody wrote it. With a root to look for files, it
    /// may have a guess about what was meant.
    fn explain(&self, root: Option<&Path>, path: &str) -> (&'static str, String) {
        let path_shown = shown(path);
        match self {
            Unreachable::Absolute => (
                "escapes-root",
                format!(
                    "\"{path_shown}\" has to be a path inside the profile, such as \"assets/harbor.jpg\""
                ),
            ),
            Unreachable::Outside => (
                "escapes-root",
                format!(
                    "\"{path_shown}\" leads outside the profile. Copy the file into the profile instead."
                ),
            ),
            Unreachable::LinkOutside(link) => (
                "escapes-root",
                format!(
                    "\"{}\" is a link that leads outside the profile",
                    shown(link)
                ),
            ),
            Unreachable::LinkNowhere(link) => (
                "missing-input",
                format!("\"{}\" is a link that leads nowhere", shown(link)),
            ),
            Unreachable::LinkToOddName(link) => (
                "missing-input",
                format!(
                    "\"{}\" is a link to a name with characters that can't be shown. Give the file another name.",
                    shown(link)
                ),
            ),
            Unreachable::Address => (
                "missing-input",
                format!(
                    "\"{path_shown}\" is an address. Download the file into the profile instead."
                ),
            ),
            Unreachable::Missing { .. } => {
                let hint = root
                    .and_then(|root| self.near(root, path))
                    .map(|near| format!(". Did you mean \"{near}\"?"))
                    .unwrap_or_default();
                (
                    "missing-input",
                    format!("\"{path_shown}\" doesn't exist{hint}"),
                )
            }
            Unreachable::Folder => (
                "not-a-file",
                format!("\"{path_shown}\" is a folder, not a file"),
            ),
            Unreachable::Special => (
                "not-a-file",
                format!("\"{path_shown}\" isn't an ordinary file"),
            ),
            Unreachable::Unreadable(why) => (
                "unreadable",
                format!("\"{path_shown}\" can't be read: {why}"),
            ),
        }
    }

    /// The path as it was probably meant, with a name from the same folder. Safe to print.
    fn near(&self, root: &Path, path: &str) -> Option<String> {
        let Unreachable::Missing { folder, name } = self else {
            return None;
        };
        let names = names_in(&root.join(folder));
        let near = closest(name, names.iter().map(String::as_str))?;
        // Only the last name is worth correcting. Behind a wrong folder, everything else is a guess.
        let (before, last) = path.rsplit_once('/').map_or(("", path), |(b, l)| (b, l));
        (last == name).then(|| {
            shown(&if before.is_empty() {
                near.to_owned()
            } else {
                format!("{before}/{near}")
            })
        })
    }
}

// Step 2: checking every file against the schema.

/// A value, whichever way it was written in TOML.
#[derive(Clone, Copy)]
enum Node<'a> {
    Value(&'a Value),
    Table(&'a Table),
    Tables(&'a ArrayOfTables),
}

impl<'a> Node<'a> {
    fn of(item: &'a Item) -> Option<Node<'a>> {
        match item {
            Item::None => None,
            Item::Value(v) => Some(Node::Value(v)),
            Item::Table(t) => Some(Node::Table(t)),
            Item::ArrayOfTables(a) => Some(Node::Tables(a)),
        }
    }

    fn table(self) -> Option<&'a dyn TableLike> {
        match self {
            Node::Table(t) => Some(t),
            Node::Value(Value::InlineTable(t)) => Some(t),
            _ => None,
        }
    }

    fn list(self) -> Option<Vec<Node<'a>>> {
        match self {
            Node::Value(Value::Array(a)) => Some(a.iter().map(Node::Value).collect()),
            Node::Tables(a) => Some(a.iter().map(Node::Table).collect()),
            _ => None,
        }
    }

    /// Whether it was written with a header in brackets.
    fn is_section(self) -> bool {
        matches!(self, Node::Table(_) | Node::Tables(_))
    }

    fn span(self) -> Option<Range<usize>> {
        match self {
            Node::Value(v) => v.span(),
            Node::Table(t) => t.span(),
            Node::Tables(a) => a.span(),
        }
    }

    /// Fits after "has to be …, not".
    fn found(self) -> String {
        match self {
            Node::Value(Value::String(s)) => format!("\"{}\"", shown(s.value())),
            Node::Value(Value::Integer(n)) => n.value().to_string(),
            Node::Value(Value::Float(n)) => n.value().to_string(),
            Node::Value(Value::Boolean(b)) => b.value().to_string(),
            Node::Value(Value::Datetime(d)) => format!("{} without quotes", d.value()),
            Node::Value(Value::Array(_)) => "a list".into(),
            Node::Value(Value::InlineTable(_)) => "a table".into(),
            Node::Table(_) | Node::Tables(_) => "a section".into(),
        }
    }

    /// The value in JSON, unchecked. For kinds that only a newer build understands.
    fn json(self) -> Json {
        if let Some(table) = self.table() {
            return table
                .iter()
                .filter_map(|(key, item)| Some((key.to_owned(), Node::of(item)?.json())))
                .collect::<Map<_, _>>()
                .into();
        }
        if let Some(list) = self.list() {
            return list.into_iter().map(Node::json).collect();
        }
        match self {
            Node::Value(Value::String(s)) => s.value().as_str().into(),
            Node::Value(Value::Integer(n)) => (*n.value()).into(),
            Node::Value(Value::Float(n)) => (*n.value()).into(),
            Node::Value(Value::Boolean(b)) => (*b.value()).into(),
            Node::Value(Value::Datetime(d)) => d.value().to_string().into(),
            _ => Json::Null,
        }
    }
}

/// How messages call a value: by its key, and by where it is.
struct Name {
    /// `"warmth"`, or `the shortcut "Super+B"`.
    short: String,
    /// `[night-light]`, or empty at the top of a file.
    within: String,
}

impl Name {
    fn of(key: &str) -> Name {
        match key.rsplit_once('.') {
            Some((section, key)) => Name {
                short: format!("\"{key}\""),
                within: format!("[{section}]"),
            },
            None => Name {
                short: format!("\"{key}\""),
                within: String::new(),
            },
        }
    }

    /// An item of a list, by what tells it apart from the others.
    fn of_item(key: &str, identity: &str) -> Name {
        let last = key.rsplit_once('.').map_or(key, |(_, last)| last);
        let noun = match last {
            "shortcut" | "disk" | "display" => last,
            "caches" => "cache",
            "wifi" => "network",
            _ => {
                return Name {
                    short: format!("\"{}\"", shown(identity)),
                    within: format!("[{key}]"),
                };
            }
        };
        Name {
            short: format!("the {noun} \"{}\"", shown(identity)),
            within: String::new(),
        }
    }

    fn field(&self, key: &str) -> Name {
        Name {
            short: format!("\"{}\"", shown(key)),
            within: self.short.clone(),
        }
    }

    /// `"warmth" in [night-light]`.
    fn long(&self) -> String {
        if self.within.is_empty() {
            self.short.clone()
        } else {
            format!("{} in {}", self.short, self.within)
        }
    }
}

/// One value, or one item of a list, with its place.
struct Found {
    file: String,
    line: Option<usize>,
    /// What makes two items the same. Empty for a setting with a single value.
    identity: String,
    value: Json,
}

/// What some of the files say together, for each entry of the schema.
struct Layer {
    found: Vec<Vec<Found>>,
    /// The identities in `found`, to look them up quickly.
    seen: Vec<HashMap<String, usize>>,
    /// Settings that somebody tried to write: with a typo in the key, a wrong value or in the wrong file. They have a
    /// problem already, so they aren't missing as well.
    meant: HashSet<String>,
}

impl Layer {
    fn new(schema: &Schema) -> Layer {
        let entries = schema.profile.len().max(schema.hardware.len());
        Layer {
            found: (0..entries).map(|_| Vec::new()).collect(),
            seen: (0..entries).map(|_| HashMap::new()).collect(),
            meant: HashSet::new(),
        }
    }
}

struct Checker<'a> {
    root: &'a Path,
    entry: &'a str,
    schema: &'a Schema,
    report: Report,
    incomplete: bool,
}

impl<'a> Checker<'a> {
    fn new(root: &'a Path, entry: &'a str, schema: &'a Schema) -> Self {
        Checker {
            root,
            entry,
            schema,
            report: Report::default(),
            incomplete: false,
        }
    }

    fn guess(&self) -> Option<&'a Path> {
        self.report.may_guess().then_some(self.root)
    }

    /// What all computers have in common, and what the files of a single one say. If it is only the common part, each
    /// computer may have the rest in its own files.
    fn layers(&mut self, sources: &[Source], common_part: bool) -> [Layer; 2] {
        let schema = self.schema;
        let shared = self.layer(sources.iter().filter(|s| s.computer.is_none()));
        let own = self.layer(sources.iter().filter(|s| s.computer.is_some()));
        for p in self.missing(&schema.profile, &[&shared, &own]) {
            if !common_part || p.code == "missing-schema" {
                self.report.add(p);
            }
        }
        [shared, own]
    }

    /// Checks files that have equal rights: none of them may repeat a setting of another.
    fn layer<'s>(&mut self, sources: impl IntoIterator<Item = &'s Source>) -> Layer {
        let schema = self.schema;
        let mut layer = Layer::new(schema);
        for source in sources {
            let entries = if source.hardware {
                &schema.hardware
            } else {
                &schema.profile
            };
            let table = source.document.as_table();
            self.section(source, entries, table, &mut Vec::new(), &mut layer);
        }
        layer
    }

    fn refuse(&mut self, code: &str, source: &Source, line: Option<usize>, message: String) {
        self.report
            .add(problem(code, Some(&source.path), line, message));
    }

    fn section(
        &mut self,
        source: &Source,
        entries: &'a [Entry],
        table: &dyn TableLike,
        path: &mut Vec<String>,
        layer: &mut Layer,
    ) {
        for (key, item) in table.iter() {
            let Some(node) = Node::of(item) else { continue };
            if path.is_empty() && key == "imports" && !source.hardware {
                continue;
            }
            if self.report.is_full() {
                return;
            }
            let line = source.line_of(table, key).or(source.line(node.span()));
            path.push(key.into());
            match find(entries, path) {
                Spot::Setting(i) => self.setting(source, &entries[i], i, node, line, layer),
                Spot::Section => match node.table() {
                    Some(table) => self.section(source, entries, table, path, layer),
                    None => {
                        let name = dotted(path);
                        let message = match node {
                            Node::Tables(_) => format!(
                                "there is only one [{name}]. Write it with single brackets."
                            ),
                            _ => format!("\"{name}\" has to be a section, not {}", node.found()),
                        };
                        self.refuse("wrong-type", source, line, message);
                    }
                },
                Spot::Nowhere => self.unknown(source, entries, path, node, line, layer),
            }
            path.pop();
        }
    }

    /// A key that the schema doesn't have here.
    fn unknown(
        &mut self,
        source: &Source,
        entries: &'a [Entry],
        path: &[String],
        node: Node<'_>,
        line: Option<usize>,
        layer: &mut Layer,
    ) {
        if !source.hardware && gone(&path.join(".")) {
            return;
        }
        let Some((key, section)) = path.split_last() else {
            return;
        };
        if section.is_empty()
            && let Some(message) = self.other_file(source, key, node)
        {
            return self.refuse("wrong-place", source, line, message);
        }

        // What else could be in this section. A schema has its settings in a useful order.
        let mut names: Vec<&str> = Vec::new();
        for entry in entries {
            let mut parts = entry.key.split('.');
            if section.iter().all(|s| parts.next() == Some(s))
                && let Some(name) = parts.next()
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        if section.is_empty() && !source.hardware {
            names.push("imports");
        }
        let written = |name: &str| {
            let mut whole = section.to_vec();
            whole.push(name.into());
            let dotted = dotted(&whole);
            match find(entries, &whole) {
                Spot::Section => format!("[{dotted}]"),
                Spot::Setting(i) => match &entries[i].value {
                    Kind::List { of, .. } if matches!(**of, Kind::Table { .. }) => {
                        format!("[[{dotted}]]")
                    }
                    Kind::Table { .. } | Kind::Map { .. } => format!("[{dotted}]"),
                    _ => format!("\"{name}\""),
                },
                Spot::Nowhere => format!("\"{name}\""),
            }
        };
        let hint = if let Some(name) = closest(key, names.iter().copied()) {
            let whole: Vec<&str> = section.iter().map(String::as_str).chain([name]).collect();
            layer.meant.insert(whole.join("."));
            if node.is_section() {
                format!(". Did you mean {}?", written(name))
            } else {
                format!(". Did you mean \"{name}\"?")
            }
        } else if let Some(place) = other_section(entries, key) {
            format!(". It belongs {place}.")
        } else if (1..=8).contains(&names.len()) {
            let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
            format!(". Known here: {}.", quoted.join(", "))
        } else {
            String::new()
        };
        if node.is_section() {
            let name = dotted(path);
            self.refuse(
                "unknown-section",
                source,
                line,
                format!("unknown section [{name}]{hint}"),
            );
        } else {
            let place = if section.is_empty() {
                "at the top".into()
            } else {
                format!("in [{}]", dotted(section))
            };
            self.refuse(
                "unknown-key",
                source,
                line,
                format!("unknown key \"{}\" {place}{hint}", shown(key)),
            );
        }
    }

    /// A key at the top that is good in the other kind of file: hardware in a profile, or the other way round.
    fn other_file(&self, source: &Source, key: &str, node: Node<'_>) -> Option<String> {
        if source.hardware && key == "imports" {
            return Some(format!("{HARDWARE} can't import other files"));
        }
        let others = if source.hardware {
            &self.schema.profile
        } else {
            &self.schema.hardware
        };
        if matches!(find(others, &[key.to_owned()]), Spot::Nowhere) {
            return None;
        }
        let name = match node {
            Node::Tables(_) => format!("[[{key}]]"),
            Node::Table(_) => format!("[{key}]"),
            Node::Value(_) => format!("\"{key}\""),
        };
        Some(if source.hardware {
            format!("{name} isn't about hardware. Put it in {ENTRY}.")
        } else {
            let computer = source.computer.as_deref().unwrap_or("<name>");
            format!("{name} belongs to one computer. Put it in {HOSTS}/{computer}/{HARDWARE}.")
        })
    }

    fn setting(
        &mut self,
        source: &Source,
        entry: &'a Entry,
        index: usize,
        node: Node<'_>,
        line: Option<usize>,
        layer: &mut Layer,
    ) {
        let key = entry.key.as_str();
        if entry.place == Place::Entry && source.path != self.entry {
            return self.only_in_the_entry(source, key, node, line, layer);
        }
        let name = Name::of(key);
        let found = |line, identity, value| Found {
            file: source.path.clone(),
            line,
            identity,
            value,
        };
        match &entry.value {
            Kind::List { of, identity, .. } => {
                let Some(items) = node.list() else {
                    let message = if matches!(**of, Kind::Table { .. }) && node.table().is_some() {
                        format!(
                            "there can be several of these. Write [[{key}]] with double brackets."
                        )
                    } else {
                        let expected = entry.value.expected();
                        format!("{} has to be {expected}, not {}", name.long(), node.found())
                    };
                    return self.refuse("wrong-type", source, line, message);
                };
                for item in items {
                    if self.report.is_full() {
                        return;
                    }
                    let line = source.line(item.span()).or(line);
                    let name = self.item_name(entry, identity.as_deref(), item);
                    let Some(value) = self.value(source, &name, of, item, line) else {
                        continue;
                    };
                    let named = identity.as_ref().and_then(|field| value.get(field));
                    let unique = named.is_some();
                    let identity = match named {
                        Some(Json::String(text)) => text.clone(),
                        Some(other) => other.to_string(),
                        None => value.to_string(),
                    };
                    self.add(layer, index, key, found(line, identity, value), unique);
                }
            }
            Kind::Map { keys, of } => {
                let Some(table) = node.table() else {
                    let message = match node {
                        Node::Tables(_) => {
                            format!("there is only one [{key}]. Write it with single brackets.")
                        }
                        _ => format!("{} has to be a section, not {}", name.long(), node.found()),
                    };
                    return self.refuse("wrong-type", source, line, message);
                };
                for (key_in, item) in table.iter() {
                    if self.report.is_full() {
                        return;
                    }
                    let Some(node) = Node::of(item) else { continue };
                    let line = source.line_of(table, key_in).or(line);
                    let name = Name::of_item(key, key_in);
                    // Both, so that a wrong path doesn't hide a wrong switch.
                    let identity = self.text(source, &name, *keys, key_in, line);
                    let value = self.value(source, &name, of, node, line);
                    if let (Some(Json::String(identity)), Some(value)) = (identity, value) {
                        self.add(layer, index, key, found(line, identity, value), true);
                    }
                }
            }
            kind => match self.value(source, &name, kind, node, line) {
                Some(value) => {
                    self.add(layer, index, key, found(line, String::new(), value), true);
                }
                None => {
                    layer.meant.insert(key.into());
                }
            },
        }
    }

    /// Settings about the whole profile in one of the other files.
    fn only_in_the_entry(
        &mut self,
        source: &Source,
        key: &str,
        node: Node<'_>,
        line: Option<usize>,
        layer: &mut Layer,
    ) {
        let entry = shown(self.entry);
        // A part that is a profile of its own names its schema. That does no harm.
        if key == "schema" {
            let version = i64::from(self.schema.version);
            let same = matches!(node, Node::Value(Value::Integer(n)) if *n.value() == version);
            if !same {
                let message = format!(
                    "\"schema\" is {} here and {version} in {entry}. They have to match.",
                    node.found()
                );
                self.refuse("schema-differs", source, line, message);
            }
            return;
        }
        layer.meant.insert(key.into());
        let mut message = format!("\"{key}\" can only be in {entry}");
        if key == "build" {
            message += ", because all your computers use the same versions";
        }
        self.refuse("wrong-place", source, line, message);
    }

    /// What messages call an item of a list. A shortcut is known by its keys.
    fn item_name(&self, entry: &Entry, identity: Option<&str>, item: Node<'_>) -> Name {
        let identity = identity
            .and_then(|field| item.table()?.get(field)?.as_str())
            .map(|text| match canonical_keys(text) {
                Ok(keys) if entry.key == "shortcut" => keys,
                _ => text.to_owned(),
            });
        match identity {
            Some(identity) => Name::of_item(&entry.key, &identity),
            None if item.table().is_some() => Name {
                short: format!("[[{}]]", entry.key),
                within: String::new(),
            },
            None => Name::of(&entry.key),
        }
    }

    /// Takes a value into a layer. With `unique`, it may be there only once. Otherwise, a second one changes nothing.
    fn add(&mut self, layer: &mut Layer, index: usize, key: &str, found: Found, unique: bool) {
        let Some(&first) = layer.seen[index].get(&found.identity) else {
            layer.seen[index].insert(found.identity.clone(), layer.found[index].len());
            layer.found[index].push(found);
            return;
        };
        if !unique {
            return;
        }
        let first = &layer.found[index][first];
        let place = match first.line {
            Some(line) => format!("{}:{line}", shown(&first.file)),
            None => shown(&first.file),
        };
        let message = if found.identity.is_empty() {
            let name = Name::of(key).long();
            format!("{name} is already set in {place}. Keep one of them.")
        } else {
            let name = Name::of_item(key, &found.identity).long();
            format!("{name} is already in {place}. Keep one of them.")
        };
        self.report
            .add(problem("set-twice", Some(&found.file), found.line, message));
    }

    /// A value in its canonical form, or `None` if something is wrong with it.
    fn value(
        &mut self,
        source: &Source,
        name: &Name,
        kind: &Kind,
        node: Node<'_>,
        line: Option<usize>,
    ) -> Option<Json> {
        let mut out_of_range = |message: String| {
            self.report
                .add(problem("out-of-range", Some(&source.path), line, message));
            None
        };
        match (kind, node) {
            (Kind::Text { format }, Node::Value(Value::String(text))) => {
                return self.text(source, name, *format, text.value(), line);
            }
            (Kind::Choice { of }, Node::Value(Value::String(text))) => {
                let text = text.value().as_str();
                if of.iter().any(|c| c == text) {
                    return Some(text.into());
                }
                let hint = match closest(text, of.iter().map(String::as_str)) {
                    Some(near) => format!("Did you mean \"{}\"?", shown(near)),
                    None => format!("Use {}.", one_of_these(of, "or")),
                };
                let message = format!("{} can't be \"{}\". {hint}", name.long(), shown(text));
                self.refuse("not-a-choice", source, line, message);
                return None;
            }
            (Kind::Switch, Node::Value(Value::Boolean(b))) => return Some((*b.value()).into()),
            (Kind::Integer { min, max, step }, Node::Value(Value::Integer(n))) => {
                let n = *n.value();
                if !(*min..=*max).contains(&n) {
                    return out_of_range(format!(
                        "{} has to be between {min} and {max}, not {n}",
                        name.long()
                    ));
                }
                if *step > 1 && (i128::from(n) - i128::from(*min)) % i128::from(*step) != 0 {
                    return out_of_range(format!(
                        "{} has to be a multiple of {step} between {min} and {max}, not {n}",
                        name.long()
                    ));
                }
                return Some(n.into());
            }
            (Kind::Minutes { .. }, Node::Value(Value::String(text))) if text.value() == "never" => {
                return Some("never".into());
            }
            (Kind::Minutes { max }, Node::Value(Value::Integer(n))) => {
                let n = *n.value();
                if !(1..=*max).contains(&n) {
                    return out_of_range(format!(
                        "{} has to be between 1 and {max} minutes, or \"never\", not {n}",
                        name.long()
                    ));
                }
                return Some(n.into());
            }
            (Kind::Percent { .. }, Node::Value(Value::String(text))) if text.value() == "never" => {
                return Some("never".into());
            }
            (Kind::Percent { max }, Node::Value(Value::Integer(n))) => {
                let n = *n.value();
                if !(1..=*max).contains(&n) {
                    return out_of_range(format!(
                        "{} has to be between 1 and {max} percent, or \"never\", not {n}",
                        name.long()
                    ));
                }
                return Some(n.into());
            }
            (
                Kind::Number { min, max },
                Node::Value(value @ (Value::Integer(_) | Value::Float(_))),
            ) => {
                // Whole numbers that fit the range are small enough to be exact.
                let n = value
                    .as_float()
                    .or(value.as_integer().map(|n| n as f64))
                    .unwrap_or(f64::NAN);
                if !(*min..=*max).contains(&n) {
                    return out_of_range(format!(
                        "{} has to be between {min} and {max}, not {n}",
                        name.long()
                    ));
                }
                return Some(n.into());
            }
            // Lists that add up are taken apart before. This is for a list inside of an item.
            (Kind::List { of, .. }, node) if node.list().is_some() => {
                let mut all = Some(Vec::new());
                for item in node.list().into_iter().flatten() {
                    let line = source.line(item.span()).or(line);
                    let value = self.value(source, name, of, item, line);
                    all = all.zip(value).map(|(mut all, value)| {
                        all.push(value);
                        all
                    });
                }
                return all.map(Json::from);
            }
            (Kind::Table { .. }, node) => {
                if let Some(table) = node.table() {
                    return self.fields(source, name, kind, table, line);
                }
            }
            (Kind::Map { keys, of }, node) => {
                if let Some(table) = node.table() {
                    let mut all = Some(Map::new());
                    for (key, item) in table.iter() {
                        let Some(node) = Node::of(item) else { continue };
                        let line = source.line_of(table, key).or(line);
                        let name = name.field(key);
                        let key = self.text(source, &name, *keys, key, line);
                        let value = self.value(source, &name, of, node, line);
                        all = all.and_then(|mut all| {
                            all.insert(key?.as_str()?.into(), value?);
                            Some(all)
                        });
                    }
                    return all.map(Json::from);
                }
            }
            (Kind::Anything, node) => return Some(node.json()),
            _ => {}
        }
        let expected = kind.expected();
        let mut message = format!("{} has to be {expected}, not {}", name.long(), node.found());
        if let Node::Value(Value::String(text)) = node {
            let text = text.value();
            if text.parse::<bool>().is_ok() || text.parse::<f64>().is_ok() {
                message += ". Remove the quotes.";
            }
        }
        self.refuse("wrong-type", source, line, message);
        None
    }

    fn text(
        &mut self,
        source: &Source,
        name: &Name,
        format: Format,
        text: &str,
        line: Option<usize>,
    ) -> Option<Json> {
        let (code, message) = match format.check(text) {
            Ok(_) if format.names_file(text) => {
                match resolve(self.root, folder_of(&source.path), text) {
                    Ok(Target::File(path)) => return Some(path.into()),
                    Ok(Target::Folder(_)) => Unreachable::Folder.explain(self.guess(), text),
                    Err(why) => why.explain(self.guess(), text),
                }
            }
            Ok(canonical) => return Some(canonical.into()),
            Err(Misfit::Sentence(code, message)) => {
                self.refuse(&code, source, line, message);
                return None;
            }
            Err(Misfit::Expected(code)) => {
                let expected = Kind::Text { format }.expected();
                let name = name.long();
                (
                    code,
                    format!("{name} has to be {expected}, not \"{}\"", shown(text)),
                )
            }
        };
        self.refuse(code, source, line, message);
        None
    }

    fn fields(
        &mut self,
        source: &Source,
        name: &Name,
        kind: &Kind,
        table: &dyn TableLike,
        line: Option<usize>,
    ) -> Option<Json> {
        let Kind::Table {
            fields,
            exactly_one_of,
        } = kind
        else {
            return None;
        };
        let mut good = true;
        let mut out = Map::new();
        // Keys that are there, or were meant to be.
        let mut there: HashSet<&str> = HashSet::new();
        for (key, item) in table.iter() {
            let Some(node) = Node::of(item) else { continue };
            let line = source.line_of(table, key).or(line);
            let Some(field) = fields.iter().find(|f| f.key == key) else {
                let hint = match closest(key, fields.iter().map(|f| f.key.as_str())) {
                    Some(near) => {
                        there.insert(near);
                        format!("Did you mean \"{near}\"?")
                    }
                    None => {
                        let known: Vec<String> =
                            fields.iter().map(|f| format!("\"{}\"", f.key)).collect();
                        format!("Known here: {}.", known.join(", "))
                    }
                };
                good = false;
                let message = format!("unknown key \"{}\" in {}. {hint}", shown(key), name.short);
                self.refuse("unknown-key", source, line, message);
                continue;
            };
            there.insert(&field.key);
            let old = match node {
                Node::Value(Value::String(text)) => renamed(key, text.value()),
                _ => None,
            };
            let value = match old {
                Some(name) => Some(name.into()),
                None => self.value(source, &name.field(key), &field.value, node, line),
            };
            match value {
                Some(value) => {
                    out.insert(key.into(), value);
                }
                None => good = false,
            }
        }
        for field in fields {
            if field.required && !there.contains(field.key.as_str()) {
                good = false;
                let message = format!("{} needs \"{}\"", name.short, field.key);
                self.refuse("missing-key", source, line, message);
            }
            let on = |key: &str| out.get(key).and_then(Json::as_bool);
            if let Some(other) = &field.only_with
                && on(&field.key) == Some(true)
                && on(other) == Some(false)
            {
                good = false;
                // There is one such pair, a file that is encrypted but not included.
                let message = format!(
                    "{} is encrypted but not included. Set {other} = true, or remove \"{}\".",
                    name.short, field.key
                );
                self.refuse("encrypted-not-included", source, line, message);
            }
        }
        let set = exactly_one_of
            .iter()
            .filter(|key| there.contains(key.as_str()))
            .count();
        if !exactly_one_of.is_empty() && set != 1 {
            good = false;
            let message = if set == 0 {
                format!(
                    "{} needs {}",
                    name.short,
                    one_of_these(exactly_one_of, "or")
                )
            } else {
                let these = one_of_these(exactly_one_of, "and");
                format!("{} can only have one of {these}", name.short)
            };
            self.refuse("shortcut-action", source, line, message);
        }
        good.then(|| out.into())
    }

    /// Reports settings that have to be there. The layers count together.
    fn require(&mut self, entries: &[Entry], layers: &[&Layer]) {
        for p in self.missing(entries, layers) {
            self.report.add(p);
        }
    }

    /// The settings that have to be there and aren't in any of the layers.
    fn missing(&self, entries: &[Entry], layers: &[&Layer]) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.incomplete {
            return problems;
        }
        let first = |i: usize| layers.iter().find_map(|l| l.found[i].first());
        let meant = |key: &str| layers.iter().any(|l| l.meant.contains(key));
        for (i, entry) in entries.iter().enumerate() {
            if !entry.required || first(i).is_some() || meant(&entry.key) {
                continue;
            }
            let missing = match entry.key.rsplit_once('.') {
                None if entry.key == "schema" => problem(
                    "missing-schema",
                    Some(self.entry),
                    None,
                    format!(
                        "\"schema\" is missing. Add this line at the top: schema = {}",
                        self.schema.version
                    ),
                ),
                None => problem(
                    "missing-key",
                    Some(self.entry),
                    None,
                    format!("\"{}\" is missing. Add it at the top.", entry.key),
                ),
                Some((section, key)) => {
                    // Only if somebody wrote something into the section.
                    let beside = |e: &Entry| e.key.rsplit_once('.').is_some_and(|k| k.0 == section);
                    let Some(other) = entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| beside(e))
                        .find_map(|(i, _)| first(i))
                    else {
                        continue;
                    };
                    let message = format!("[{section}] needs \"{key}\"");
                    problem("missing-key", Some(&other.file), other.line, message)
                }
            };
            problems.push(missing);
        }
        problems
    }
}

/// Where in the same file a key would be right.
fn other_section(entries: &[Entry], key: &str) -> Option<String> {
    let top = || Some("at the top, before the first section".into());
    if key == "imports" {
        return top();
    }
    entries.iter().find_map(|e| match e.key.rsplit_once('.') {
        Some((section, last)) if last == key => Some(format!("in [{section}]")),
        None if e.key == key => match &e.value {
            Kind::List { of, .. } if matches!(**of, Kind::Table { .. }) => {
                Some(format!("in a section of its own, [[{key}]]"))
            }
            Kind::Map { .. } => Some(format!("in a section of its own, [{key}]")),
            _ => top(),
        },
        _ => None,
    })
}

enum Spot {
    Setting(usize),
    /// Some settings are further inside.
    Section,
    Nowhere,
}

fn find(entries: &[Entry], path: &[String]) -> Spot {
    let mut spot = Spot::Nowhere;
    for (i, entry) in entries.iter().enumerate() {
        let mut parts = entry.key.split('.');
        if path.iter().all(|p| parts.next() == Some(p)) {
            if parts.next().is_none() {
                return Spot::Setting(i);
            }
            spot = Spot::Section;
        }
    }
    spot
}

fn dotted(path: &[String]) -> String {
    let parts: Vec<String> = path.iter().map(|p| shown(p)).collect();
    parts.join(".")
}

// Step 3: putting the layers together.

/// Lists add up, and everything else is replaced (docs/PROFILES.md, "Several computers"). An item that is the same
/// setting as a shared one, such as a shortcut on the same keys, takes its place.
fn merge(entries: &[Entry], shared: &Layer, own: &Layer) -> Json {
    let mut out = Json::Object(Map::new());
    for (i, entry) in entries.iter().enumerate() {
        let mut items: Vec<&Found> = shared.found[i]
            .iter()
            .filter(|f| match &entry.value {
                // An equal item keeps its place in the order.
                Kind::List { identity: None, .. } => true,
                _ => !own.seen[i].contains_key(&f.identity),
            })
            .collect();
        items.extend(own.found[i].iter().filter(|f| match &entry.value {
            Kind::List { identity: None, .. } => !shared.seen[i].contains_key(&f.identity),
            _ => true,
        }));
        if items.is_empty() {
            continue;
        }
        let value = match &entry.value {
            Kind::List { ordered, .. } => {
                if !ordered {
                    items.sort_by(|a, b| in_order(a, b));
                }
                items.iter().map(|f| f.value.clone()).collect()
            }
            Kind::Map { .. } => {
                items.sort_by(|a, b| a.identity.cmp(&b.identity));
                items
                    .iter()
                    .map(|f| (f.identity.clone(), f.value.clone()))
                    .collect::<Map<_, _>>()
                    .into()
            }
            _ => items[0].value.clone(),
        };
        put(&mut out, &entry.key, value);
    }
    out
}

/// Numbers by size, everything else by its text.
fn in_order(a: &Found, b: &Found) -> Ordering {
    match (a.value.as_i64(), b.value.as_i64()) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.identity.cmp(&b.identity),
    }
}

/// Adds what counts if nobody sets it.
fn fill_in(entry: &Entry, merged: &mut Json) {
    match at_mut(merged, &entry.key) {
        Some(value) => fill_in_fields(&entry.value, value),
        None => {
            let empty = match &entry.value {
                Kind::List { .. } => Some(Json::Array(Vec::new())),
                Kind::Map { .. } => Some(Json::Object(Map::new())),
                _ => None,
            };
            if let Some(default) = entry.default.clone().or(empty) {
                put(merged, &entry.key, default);
            }
        }
    }
}

fn fill_in_fields(kind: &Kind, value: &mut Json) {
    match (kind, value) {
        (Kind::List { of, .. }, Json::Array(items)) => {
            for item in items {
                fill_in_fields(of, item);
            }
        }
        (Kind::Map { of, .. }, Json::Object(map)) => {
            for (_, item) in map {
                fill_in_fields(of, item);
            }
        }
        (Kind::Table { fields, .. }, Json::Object(map)) => {
            for field in fields {
                match map.get_mut(&field.key) {
                    Some(value) => fill_in_fields(&field.value, value),
                    None => {
                        if let Some(default) = &field.default {
                            map.insert(field.key.clone(), default.clone());
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// Takes out sections without the setting that they need.
fn leave_out_unfinished(entries: &[Entry], merged: &mut Json) {
    for entry in entries.iter().filter(|e| e.required) {
        if let Some((section, _)) = entry.key.rsplit_once('.')
            && at(merged, &entry.key).is_none()
        {
            take_out(merged, section);
        }
    }
}

fn take_out(json: &mut Json, key: &str) {
    let (outer, last) = match key.rsplit_once('.') {
        Some((outer, last)) => (at_mut(json, outer), last),
        None => (Some(json), key),
    };
    if let Some(Json::Object(map)) = outer {
        map.remove(last);
    }
}

fn put(json: &mut Json, key: &str, value: Json) {
    // Never anything else, unless the schema of another build has a setting inside of a setting.
    let Json::Object(map) = json else { return };
    match key.split_once('.') {
        None => {
            map.insert(key.into(), value);
        }
        Some((first, rest)) => {
            let inner = map.entry(first).or_insert_with(|| Json::Object(Map::new()));
            put(inner, rest, value);
        }
    }
}

fn at<'j>(json: &'j Json, key: &str) -> Option<&'j Json> {
    key.split('.').try_fold(json, |json, part| json.get(part))
}

fn at_mut<'j>(json: &'j mut Json, key: &str) -> Option<&'j mut Json> {
    key.split('.')
        .try_fold(json, |json, part| json.get_mut(part))
}

// What leaves with the profile, and what doesn't.

fn needs_files(kind: &Kind) -> bool {
    match kind {
        Kind::Text { format } => {
            matches!(format, Format::Asset | Format::Picture | Format::Sound)
        }
        Kind::List { of, .. } => needs_files(of),
        // `[files]` says which files come along, and here none can.
        Kind::Map { keys, of } => *keys == Format::HomePath || needs_files(of),
        Kind::Table { fields, .. } => fields.iter().any(|f| needs_files(&f.value)),
        _ => false,
    }
}

fn collect_assets(kind: &Kind, value: &Json, assets: &mut BTreeSet<String>) {
    match (kind, value) {
        (Kind::Text { format }, Json::String(path)) if format.names_file(path) => {
            assets.insert(path.clone());
        }
        (Kind::List { of, .. }, Json::Array(items)) => {
            for item in items {
                collect_assets(of, item, assets);
            }
        }
        (Kind::Map { of, .. }, Json::Object(map)) => {
            for item in map.values() {
                collect_assets(of, item, assets);
            }
        }
        (Kind::Table { fields, .. }, Json::Object(map)) => {
            for field in fields {
                if let Some(value) = map.get(&field.key) {
                    collect_assets(&field.value, value, assets);
                }
            }
        }
        _ => {}
    }
}

/// Whether the name of a folder to keep gives nothing away: every Doma starts with it, or it is a hidden one where apps
/// store their data. Folders that are included would be fine too, if their files came along.
fn is_a_usual_name(folder: &str) -> bool {
    folder.starts_with("~/.") || crate::default_folders().iter().any(|usual| usual == folder)
}

/// Takes everything that opens a door out of the addresses in a setup, in the form that [`Profile::merged`] returns.
/// Whoever hands a setup to somebody else has to call this first. [`Profile::to_single_file`] does.
///
/// A proxy or a package cache with a password is of no use to anyone else, so it stays behind as a whole. The address of
/// the Doma build goes along without the password, because it says what the setup was made with.
pub fn leave_out_passwords(setup: &mut Json) {
    let has_sign_in = |address: Option<&Json>| {
        let address = address.and_then(Json::as_str).unwrap_or_default();
        sign_in(address).is_some()
    };
    if let Some(Json::String(build)) = setup.get_mut("build")
        && let Some((scheme, who, rest)) = sign_in(build)
    {
        // With SSH, the name says how to reach the host: `git@`. With HTTPS, it is a person or even the token itself.
        let name = who.split(':').next().unwrap_or_default();
        *build = match scheme {
            "ssh://" if !name.is_empty() => format!("{scheme}{name}@{rest}"),
            _ => format!("{scheme}{rest}"),
        };
    }
    // The address of a proxy ends with its port, so an `@` anywhere in it belongs to a password.
    let proxy = at(setup, "network.proxy").and_then(Json::as_str);
    if proxy.is_some_and(|address| address.contains('@')) {
        take_out(setup, "network.proxy");
    }
    if let Some(Json::Array(caches)) = setup.pointer_mut("/nix/caches") {
        caches.retain(|cache| !has_sign_in(cache.get("url")));
    }
}

/// Splits `https://amber:secret@example.org/doma` into `https://`, `amber:secret` and `example.org/doma`. `None` if
/// nobody signs in.
fn sign_in(address: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = address.split_at(address.find("://")? + "://".len());
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let end = match host.rfind('@') {
        Some(end) => end,
        // In `amber:pa/ss@example.org`, the password goes on behind the slash. What stands for the port gives it away.
        None => {
            let (_, port) = host.rsplit_once(':')?;
            if host.ends_with(']') || port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest.rfind('@')?
        }
    };
    Some((scheme, &rest[..end], &rest[end + 1..]))
}

/// Writes a setup the way that people write it: settings at the top, then sections, then tables that can repeat, and
/// lists with one entry per line. Leaves out what is as it would be anyway.
fn write_toml<'e>(entries: impl Iterator<Item = &'e Entry>, setup: &Json) -> String {
    let mut top = String::new();
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut repeated = String::new();
    for entry in entries {
        let Some(value) = at(setup, &entry.key) else {
            continue;
        };
        let (section, key) = match entry.key.rsplit_once('.') {
            Some((section, key)) => (Some(section), key),
            None => (None, entry.key.as_str()),
        };
        // At the top is what the file is about, even if it is nothing special.
        if section.is_some() && entry.default.as_ref() == Some(value) {
            continue;
        }
        let line = match (section, value) {
            (_, Json::Array(items)) if items.is_empty() => continue,
            (None, Json::Array(items)) if items.iter().all(Json::is_object) => {
                for item in items {
                    repeated += &format!("\n[[{key}]]\n");
                    for (key, value) in item.as_object().into_iter().flatten() {
                        repeated += &format!("{} = {}\n", toml_key(key), toml_value(value));
                    }
                }
                continue;
            }
            (_, Json::Array(items)) => {
                let items: String = items
                    .iter()
                    .map(|item| format!("  {},\n", toml_value(item)))
                    .collect();
                format!("{key} = [\n{items}]\n")
            }
            _ => format!("{key} = {}\n", toml_value(value)),
        };
        match section {
            None => top += &line,
            Some(section) => match sections.iter_mut().find(|(name, _)| *name == section) {
                Some((_, lines)) => *lines += &line,
                None => sections.push((section, line)),
            },
        }
    }
    let mut out = top;
    for (name, lines) in sections {
        out += &format!("\n[{name}]\n{lines}");
    }
    out + &repeated
}

fn toml_key(key: &str) -> String {
    let bare = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if !key.is_empty() && key.bytes().all(bare) {
        key.into()
    } else {
        toml_text(key)
    }
}

/// Always between plain quotes, as in the rest of a profile. The TOML library would pick another kind for each text.
fn toml_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            c if c.is_control() => out += &format!("\\u{:04x}", u32::from(c)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn toml_value(value: &Json) -> String {
    match value {
        Json::String(text) => toml_text(text),
        Json::Array(items) => {
            let items: Vec<String> = items.iter().map(toml_value).collect();
            format!("[{}]", items.join(", "))
        }
        Json::Object(map) => {
            let fields: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("{} = {}", toml_key(key), toml_value(value)))
                .collect();
            format!("{{ {} }}", fields.join(", "))
        }
        // Numbers and switches look the same in both. There is no null, because an unset key isn't there.
        other => other.to_string(),
    }
}
