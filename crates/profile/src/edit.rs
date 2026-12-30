//! Small edits that keep comments, order and spacing (docs/PROFILES.md, "How Doma edits a profile").
//!
//! An edit is a set of splices into the text of one or more files, worked out by [`text`]. What goes into which file
//! follows docs/PROFILES.md, "One setup for one computer" and "Imports and assets". Nothing reaches the disk before
//! [`Profile::save`].

use crate::folders::PROFILE;
use crate::load::TomlFile;
use crate::{
    Activation, Change, Computers, Display, Entry, FileRule, FolderState, Keep, Kind, Misfit,
    Place, Problem, Problems, Profile, Projection, SCHEMA, Schema, Scope, check_computer_name,
    check_folder, closest, default_folders, file_rule, folder_state, needs_system, renamed,
    setting_for, shown,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use text::{Along, Step, Text, below};

const ENTRY: &str = "doma.toml";
const HARDWARE: &str = "hardware.toml";
const HOSTS: &str = "hosts";
/// How the names of Doma's own temporary files begin. If the power fails, the next save finds and removes them.
const TEMPORARY: &str = ".doma-";
/// Settings that people try out, many of them with one click: a power mode, or how long the screen saver waits.
const TRIED: [&str; 5] = [
    "away",
    "away-on-battery",
    "power",
    "power-on-battery",
    "screen-saver",
];
/// How often a save starts over because somebody else is writing at the same moment.
const ROUNDS: usize = 5;

/// What an edit did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Edited {
    /// Files that changed, relative to the root.
    pub files: Vec<String>,
    pub activation: Activation,
    /// False when the profile already said so.
    pub changed: bool,
    /// Entries for files below the one whose switches changed. They keep their own switches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub below: Vec<String>,
    /// What a move took out of a folder that was encrypted or left out, and into one that goes along as it is. Also what
    /// goes along only because of an entry that was there under the new name before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub now_readable: Vec<String>,
}

impl Profile {
    /// Writes the files of a new profile: `doma.toml` with the default folders, and `assets/`.
    ///
    /// The folder is created if it isn't there. One that already has a `doma.toml` is refused.
    pub fn create(root: &Path, name: &str, build: &str) -> Result<Profile, Problems> {
        let mut text = Text::default();
        let folders: Vec<Json> = default_folders().into_iter().map(Json::from).collect();
        for (key, value) in [
            ("schema", Json::from(SCHEMA)),
            ("name", Json::from(name)),
            ("build", Json::from(build)),
            ("keep.folders", Json::from(folders)),
        ] {
            let (Spot::Value(entry, _) | Spot::List(entry)) = spot(key)?.0 else {
                continue;
            };
            text.set(&keys(key), &tidy(key, &entry.value, &value)?)?;
        }
        let path = root.join(ENTRY);
        let error = |e: io::Error| cannot_write(ENTRY, &e);
        fs::create_dir_all(root).map_err(error)?;
        let staged = stage(root, &path, text.as_str()).map_err(error)?;
        staged.persist_noclobber(&path).map_err(|e| {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                refuse(
                    "already-exists",
                    format!(
                        "There is already a profile in \"{}\". Open it, or choose another folder.",
                        shown(&root.to_string_lossy())
                    ),
                )
            } else {
                error(e.error)
            }
        })?;
        fs::create_dir_all(root.join("assets")).map_err(|e| cannot_write("assets", &e))?;
        sync_folder(root).map_err(error)?;
        Profile::load(root, None)
    }

    /// Changes only the lines it has to, in memory. If a file changed on disk since it was read, reads it again first.
    ///
    /// Either the whole change is made, or none of it and the error says why. Paths of assets are relative to the
    /// profile's root, as in [`Setup`](crate::Setup), whichever file they end up in. The asset has to be there already.
    pub fn apply(&mut self, change: &Change) -> Result<Edited, Problem> {
        self.pick_up_edits()?;
        self.refuse_newer_schema()?;
        let mut next = self.clone();
        let mut edited = Edited {
            files: Vec::new(),
            activation: Activation::Immediate,
            changed: false,
            below: Vec::new(),
            now_readable: Vec::new(),
        };
        let activation = next.make(change, &mut edited)?;
        edited.files = next.differs_from(self);
        edited.changed = !edited.files.is_empty();
        if edited.changed {
            next.check()?;
            edited.activation = activation;
            if is_about_apps(change) && next.other_system_apps(self)? {
                edited.activation = activation.max(Activation::Rebuild);
            }
            *self = next;
        }
        Ok(edited)
    }

    /// Replaces each changed file in one step.
    ///
    /// Edits that somebody made by hand since then are put together with these. If both changed the same setting, the
    /// error `changed-by-hand` says so, nothing is written, and the profile is as on the disk again.
    pub fn save(&mut self) -> Result<(), Problem> {
        for _ in 0..ROUNDS {
            self.pick_up_edits()?;
            if !self.files.iter().any(|file| file.dirty) {
                return Ok(());
            }
            self.refuse_newer_schema()?;
            if self.write()? {
                return Ok(());
            }
        }
        Err(refuse(
            "keeps-changing",
            "Another program keeps changing the profile. Nothing was saved. Try again.",
        ))
    }

    /// Makes a change without checking what comes out of it. Returns when it takes effect.
    fn make(&mut self, change: &Change, edited: &mut Edited) -> Result<Activation, Problem> {
        let touched = match change {
            Change::Set {
                key,
                value,
                computers,
            } => {
                let (spot, hardware) = spot(key)?;
                let scope = self.scope(computers, hardware)?;
                self.set(key, &spot, value, &scope)?;
                key
            }
            Change::Unset { key, computers } => {
                let (spot, hardware) = spot(key)?;
                let scope = self.scope(computers, hardware)?;
                self.unset(&spot, &scope)?;
                key
            }
            Change::AddApp { app, computers } => {
                let entry = entry("software.apps")?;
                let app = tidy(&entry.key, &entry.value, &Json::from(vec![app.as_str()]))?;
                let scope = self.scope(computers, false)?;
                self.add(entry, &app[0], &scope)?;
                "software.apps"
            }
            Change::RemoveApp { app, computers } => {
                let scope = self.scope(computers, false)?;
                self.take_out(entry("software.apps")?, app, &scope)?;
                "software.apps"
            }
            Change::SetShortcut {
                shortcut,
                computers,
            } => {
                let entry = entry("shortcut")?;
                let shortcut = serde_json::to_value(shortcut).map_err(|_| text::stuck())?;
                let shortcut = tidy(&entry.key, &entry.value, &Json::from(vec![shortcut]))?;
                let scope = self.scope(computers, false)?;
                self.put_item(entry, &shortcut[0], &scope)?;
                "shortcut"
            }
            Change::RemoveShortcut { keys, computers } => {
                let keys = crate::canonical_keys(keys)?;
                let scope = self.scope(computers, false)?;
                self.take_out(entry("shortcut")?, &keys, &scope)?;
                "shortcut"
            }
            Change::Keep { folder, computers } => {
                let scope = self.scope(computers, false)?;
                self.keep(&check_folder(folder)?, &scope)?;
                "keep.folders"
            }
            Change::KeepFile {
                path,
                keep,
                computers,
            } => {
                let scope = self.scope(computers, false)?;
                let path = check_folder(path)?;
                let files = entry("keep.files")?;
                if path == "~/" {
                    return Err(refuse("bad-path", "Choose a file inside Home."));
                }
                if *keep {
                    self.take_out(entry("keep.temporary")?, &path, &scope)?;
                    if !self.is_kept_on(&path, &scope)? {
                        self.add(files, &Json::from(path), &scope)?;
                    }
                } else {
                    self.take_out(files, &path, &scope)?;
                }
                "keep.files"
            }
            Change::StopKeeping { folder, computers } => {
                let scope = self.scope(computers, false)?;
                self.stop_keeping(&check_folder(folder)?, &scope)?;
                "keep.folders"
            }
            Change::LetGo { path, computers } => {
                let scope = self.scope(computers, false)?;
                self.let_go(&check_folder(path)?, &scope)?;
                "keep.temporary"
            }
            Change::AskAgain { path, computers } => {
                let scope = self.scope(computers, false)?;
                self.take_out(entry("keep.temporary")?, &check_folder(path)?, &scope)?;
                "keep.temporary"
            }
            Change::SetFile {
                path,
                include,
                encrypted,
                computers,
            } => {
                let scope = self.scope(computers, false)?;
                self.set_file(&home_path(path)?, *include, *encrypted, &scope, edited)?;
                "files"
            }
            Change::Moved { from, to } => {
                self.moved(&home_path(from)?, &home_path(to)?, edited)?;
                "files"
            }
            Change::SetDisplays { computer, displays } => {
                self.set_displays(computer, displays)?;
                "display"
            }
            Change::SetProjection {
                computer,
                displays,
                show,
            } => {
                self.set_projection(computer, displays, *show)?;
                "projection"
            }
            // The name is also the hostname, so it is a part of the system.
            Change::RenameComputer { from, to } => {
                self.rename_computer(from, to)?;
                return Ok(Activation::Rebuild);
            }
            Change::RemoveComputer { computer } => {
                self.remove_computer(computer)?;
                return Ok(Activation::Live);
            }
        };
        // A section takes effect when its slowest setting does.
        let inside = format!("{touched}.");
        let activation = setting_for(touched).map(|s| s.activation).or_else(|| {
            crate::settings()
                .iter()
                .filter(|s| s.key.starts_with(&inside))
                .map(|s| s.activation)
                .max()
        });
        Ok(activation.unwrap_or(Activation::Rebuild))
    }

    /// Whether an app that is a part of the system is in other files than before.
    fn other_system_apps(&self, before: &Profile) -> Result<bool, Problem> {
        let entry = entry("software.apps")?;
        let named = |profile: &Profile| -> Result<BTreeSet<(String, String)>, Problem> {
            let mut named = BTreeSet::new();
            for layer in [vec![Layer::Shared], profile.own()].concat() {
                let apps = profile.items(&layer, entry)?.into_iter();
                let apps = apps.filter(|app| needs_system(&app.id));
                named.extend(apps.map(|app| (profile.files[app.file].path.clone(), app.id)));
            }
            Ok(named)
        };
        Ok(named(self)? != named(before)?)
    }

    /// An older Doma never edits a newer profile.
    fn refuse_newer_schema(&self) -> Result<(), Problem> {
        for (i, file) in self.files.iter().enumerate() {
            let (text, path) = (self.text(i)?, keys("schema"));
            let schema = text.get(&path).and_then(|schema| schema.as_i64());
            if let Some(schema) = schema.filter(|schema| *schema > i64::from(SCHEMA)) {
                return Err(newer_schema(&file.path, schema, text.line(&path)));
            }
        }
        Ok(())
    }

    /// The first thing that is wrong with the profile as it is in memory.
    fn check(&self) -> Result<(), Problem> {
        // The assets of a renamed computer are still in its old folder, so this looks at the profile with the old name.
        let mut now = self.clone();
        let renamed: Vec<(String, String)> = self
            .leaving()
            .filter_map(|(_, folder, to)| Some((folder.rsplit_once('/')?.1.to_owned(), to?)))
            .collect();
        for (from, to) in renamed.iter().rev() {
            now.relabel(to, from)?;
        }
        now.setup(None).map_err(first)?;
        for computer in now.computers() {
            now.setup(Some(&computer)).map_err(first)?;
            if !now.layer(&Layer::Hardware(computer.clone())).is_empty() {
                now.hardware(&computer).map_err(first)?;
            }
        }
        Ok(())
    }

    /// The files whose path or text is different.
    fn differs_from(&self, before: &Profile) -> Vec<String> {
        let list = |profile: &Profile| -> BTreeSet<(String, String)> {
            profile
                .files
                .iter()
                .filter(|file| !is_leaving(file))
                .map(|file| (file.path.clone(), file.text().to_owned()))
                .collect()
        };
        let (old, new) = (list(before), list(self));
        let different: BTreeSet<&String> = old
            .symmetric_difference(&new)
            .map(|(path, _)| path)
            .collect();
        // In the order of the files, with those that are gone at the end.
        let mut files: Vec<String> = self
            .files
            .iter()
            .map(|file| &file.path)
            .filter(|path| different.contains(path))
            .cloned()
            .collect();
        for path in different {
            if !files.contains(path) {
                files.push(path.clone());
            }
        }
        files
    }
}

// Which computers, and which files.

/// Which computers a change is for, once the profile's own ones are known.
#[derive(Debug, Clone, PartialEq)]
enum Reach {
    /// What all computers have in common. One that has a value of its own keeps it.
    Common,
    /// Each computer, by name.
    Every,
    Only(Vec<String>),
}

/// Files that count together.
#[derive(Debug, Clone, PartialEq)]
enum Layer {
    Shared,
    Own(String),
    Hardware(String),
}

/// What a dotted key names.
#[derive(Debug)]
enum Spot {
    /// One value, such as `night-light.on`, or a field of it, such as `appearance.wallpaper.fit`.
    Value(&'static Entry, Vec<String>),
    /// Something that adds up, such as `software.apps` or `files`.
    List(&'static Entry),
    /// One of its items, such as `shortcut.Super+B`.
    Item(&'static Entry, String),
    /// Everything in a section, such as `night-light`.
    Section(Vec<&'static Entry>),
}

/// What a computer says about one file, or with [`Layer::Shared`] what all have in common.
struct View {
    layer: Layer,
    rules: BTreeMap<String, FileRule>,
    /// Whether its own file names exactly this path.
    has_own: bool,
    now: FileRule,
    wanted: FileRule,
    /// Whether what is wanted makes a difference to anybody.
    matters: bool,
}

/// An item of something that adds up.
struct Found {
    file: usize,
    path: Vec<Step>,
    id: String,
    /// In its canonical form, with assets relative to the root.
    value: Json,
}

/// The setting that a key names, and whether it is about hardware.
fn spot(key: &str) -> Result<(Spot, bool), Problem> {
    let schema = Schema::current();
    for (entries, hardware) in [(&schema.profile, false), (&schema.hardware, true)] {
        for entry in entries {
            let adds_up = matches!(entry.value, Kind::List { .. } | Kind::Map { .. });
            if entry.key == key {
                let spot = if adds_up {
                    Spot::List(entry)
                } else {
                    Spot::Value(entry, Vec::new())
                };
                return Ok((spot, hardware));
            }
            let inside = key
                .strip_prefix(entry.key.as_str())
                .and_then(|rest| rest.strip_prefix('.'))
                .filter(|rest| !rest.is_empty());
            let Some(inside) = inside else { continue };
            if adds_up {
                return Ok((Spot::Item(entry, inside.to_owned()), hardware));
            }
            if entry.key.starts_with("preferences.")
                && let Some(path) = field_path(&entry.value, inside)
            {
                return Ok((Spot::Value(entry, path), hardware));
            }
            if let Kind::Table { fields, .. } = &entry.value
                && fields.iter().any(|field| field.key == inside)
            {
                return Ok((Spot::Value(entry, vec![inside.to_owned()]), hardware));
            }
        }
        let section: Vec<&Entry> = entries
            .iter()
            .filter(|entry| {
                entry
                    .key
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with('.'))
            })
            .collect();
        if !section.is_empty() {
            return Ok((Spot::Section(section), hardware));
        }
    }
    if key == "imports" {
        return Err(refuse(
            "fixed-key",
            "imports says how the profile is split into files, so it can only be changed by hand.",
        ));
    }
    let known = schema.profile.iter().chain(&schema.hardware);
    let hint = closest(key, known.map(|entry| entry.key.as_str()))
        .map(|near| format!(" Did you mean \"{near}\"?"))
        .unwrap_or_default();
    Err(refuse(
        "unknown-key",
        format!("There is no setting \"{}\".{hint}", shown(key)),
    ))
}

/// Map keys can contain dots themselves, so use the TOML spelling of each
/// step just as when resolving a conflict.
fn field_path(mut kind: &Kind, inside: &str) -> Option<Vec<String>> {
    let keys = toml_edit::Key::parse(inside).ok()?;
    let mut path = Vec::new();
    for key in &keys {
        kind = match kind {
            Kind::Table { fields, .. } => &fields.iter().find(|f| f.key == key.get())?.value,
            Kind::Map { of, .. } => of,
            _ => return None,
        };
        path.push(key.get().to_owned());
    }
    (!path.is_empty()).then_some(path)
}

/// Whether a change can install or remove apps. That a computer goes away doesn't count: nothing happens on the others.
fn is_about_apps(change: &Change) -> bool {
    match change {
        Change::AddApp { .. } | Change::RemoveApp { .. } => true,
        Change::Set { key, .. } | Change::Unset { key, .. } => {
            key == "software"
                || setting_for(key).is_some_and(|setting| setting.key == "software.apps")
        }
        _ => false,
    }
}

fn entry(key: &str) -> Result<&'static Entry, Problem> {
    let mut entries = Schema::current().profile.iter();
    entries
        .find(|entry| entry.key == key)
        .ok_or_else(text::stuck)
}

impl Profile {
    fn scope(&self, computers: &Computers, hardware: bool) -> Result<Reach, Problem> {
        let mut known = self.computers();
        if known.is_empty()
            && let Some((_, name)) = crate::host_of(&self.root)
        {
            known.push(name.into());
        }
        let Computers::Only(names) = computers else {
            return match known.as_slice() {
                [only] if hardware => Ok(Reach::Only(vec![only.clone()])),
                _ if hardware => Err(refuse(
                    "choose-computer",
                    "Hardware settings belong to one computer. Say which one.",
                )),
                [] | [_] => Ok(Reach::Every),
                _ => Ok(Reach::Common),
            };
        };
        let names: BTreeSet<&String> = names.iter().collect();
        if names.is_empty() {
            return Err(refuse(
                "choose-computer",
                "This change is for no computer at all. Choose at least one.",
            ));
        }
        for name in &names {
            check_computer_name(name)?;
            // A profile with a single computer may never have heard its name.
            if !known.contains(name) && !(known.is_empty() && names.len() == 1) {
                return Err(self.unknown_computer(name));
            }
        }
        if known.iter().all(|name| names.contains(name)) && !hardware {
            return Ok(Reach::Every);
        }
        Ok(Reach::Only(names.into_iter().cloned().collect()))
    }

    fn unknown_computer(&self, name: &str) -> Problem {
        let known = self.computers();
        let hint = match closest(name, known.iter().map(String::as_str)) {
            Some(near) => format!("Did you mean \"{near}\"?"),
            None if known.is_empty() => "It has only one, without a folder of its own.".into(),
            None => format!("It has {}.", known.join(", ")),
        };
        refuse(
            "unknown-computer",
            format!(
                "There is no computer \"{}\" in this profile. {hint}",
                shown(name)
            ),
        )
    }

    /// The files of a layer. The one that new settings go into comes first, if it is there.
    fn layer(&self, layer: &Layer) -> Vec<usize> {
        let belongs = |file: &TomlFile| match layer {
            Layer::Shared => file.computer.is_none() && !is_leaving(file),
            Layer::Own(name) => file.computer.as_ref() == Some(name) && !file.hardware,
            Layer::Hardware(name) => file.computer.as_ref() == Some(name) && file.hardware,
        };
        let main = self.main(layer);
        let mut files: Vec<usize> = (0..self.files.len())
            .filter(|i| belongs(&self.files[*i]))
            .collect();
        files.sort_by_key(|i| self.files[*i].path != main);
        files
    }

    fn main(&self, layer: &Layer) -> String {
        match layer {
            Layer::Shared => self.entry.clone(),
            Layer::Own(name) => format!("{HOSTS}/{name}/{ENTRY}"),
            Layer::Hardware(_) if crate::host_of(&self.root).is_some() => HARDWARE.into(),
            Layer::Hardware(name) => format!("{HOSTS}/{name}/{HARDWARE}"),
        }
    }

    /// The file that holds this setting or list. New ones go into the layer's main file, which is created if needed.
    fn home(&mut self, layer: &Layer, path: &[Step]) -> Result<usize, Problem> {
        let files = self.layer(layer);
        for &i in &files {
            if self.text(i)?.get(path).is_some() {
                return Ok(i);
            }
        }
        let main = self.main(layer);
        if let Some(i) = files.into_iter().find(|i| self.files[*i].path == main) {
            return Ok(i);
        }
        let (computer, hardware) = match layer {
            Layer::Shared => return Err(text::stuck()),
            Layer::Own(name) => (name, false),
            Layer::Hardware(name) => (name, true),
        };
        let file = self.new_file(main, Some(computer.clone()), hardware)?;
        Ok(self.add_file(file))
    }

    /// Computers come by name, and each one's hardware last.
    fn add_file(&mut self, file: TomlFile) -> usize {
        let after =
            |other: &TomlFile| (&other.computer, other.hardware) > (&file.computer, file.hardware);
        let end = self.files.len();
        let at = self.files.iter().position(after).unwrap_or(end);
        self.files.insert(at, file);
        at
    }

    /// An empty file that isn't on the disk yet.
    fn new_file(
        &self,
        path: String,
        computer: Option<String>,
        hardware: bool,
    ) -> Result<TomlFile, Problem> {
        let mut file = TomlFile {
            path,
            computer,
            hardware,
            on_disk: None,
            // There is always the entry point.
            ..self.files.first().ok_or_else(text::stuck)?.clone()
        };
        file.put(Text::default());
        Ok(file)
    }

    fn text(&self, file: usize) -> Result<Text, Problem> {
        Text::new(self.files[file].text()).map_err(|_| text::stuck())
    }

    fn edit(
        &mut self,
        file: usize,
        change: impl FnOnce(&mut Text) -> Result<(), Problem>,
    ) -> Result<(), Problem> {
        let mut text = self.text(file)?;
        let file = &mut self.files[file];
        change(&mut text).map_err(|p| Problem {
            file: p.file.or_else(|| Some(file.path.clone())),
            ..p
        })?;
        file.put(text);
        Ok(())
    }

    /// Makes a value from a change ready for the profile: canonical, and with assets relative to the root.
    fn incoming(
        &self,
        key: &str,
        kind: &Kind,
        value: &Json,
        layer: &Layer,
    ) -> Result<Json, Problem> {
        let mut value = tidy(key, kind, value)?;
        let folder = match layer {
            Layer::Shared => String::new(),
            Layer::Own(name) | Layer::Hardware(name) => format!("{HOSTS}/{name}"),
        };
        for_assets(kind, &mut value, &|asset| {
            // Somebody may have copied the way it is written in the computer's own file.
            let near = join(&folder, asset);
            if !self.root.join(asset).exists() && self.root.join(&near).exists() {
                near
            } else {
                join("", asset)
            }
        });
        Ok(value)
    }

    /// The value of a setting in one layer, with assets relative to the root.
    fn value(&self, layer: &Layer, entry: &Entry) -> Result<Option<Json>, Problem> {
        for i in self.layer(layer) {
            if let Some(mut value) = self.text(i)?.get(&keys(&entry.key)) {
                let folder = folder_of(&self.files[i].path);
                for_assets(&entry.value, &mut value, &|asset| join(folder, asset));
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    fn put_value(&mut self, layer: &Layer, entry: &Entry, value: &Json) -> Result<(), Problem> {
        let path = keys(&entry.key);
        let file = self.home(layer, &path)?;
        let value = localized(&self.files[file].path, &entry.value, value);
        self.edit(file, |text| text.set(&path, &value))
    }

    /// Whether this is what counts without a line for it. Somebody who tries a power mode and goes back to the one before then has
    /// nothing to commit.
    ///
    /// Only for the [`TRIED`] sections. A line that says it already stays, and so does one with a comment. What is only for some
    /// computers is written down if it could be for all: whoever says so wants it to stay when the others change.
    fn counts_anyway(&self, layer: &Layer, entry: &Entry, value: &Json) -> Result<bool, Problem> {
        let without = match layer {
            _ if tried(entry).is_none() => return Ok(false),
            Layer::Shared => entry.default.clone(),
            Layer::Own(_) if entry.scope == Scope::Host => self
                .value(&Layer::Shared, entry)?
                .or_else(|| entry.default.clone()),
            _ => return Ok(false),
        };
        let says_so = |now: Json| text::same(&now, value);
        if self.value(layer, entry)?.is_some_and(says_so) {
            return Ok(false);
        }
        let path = keys(&entry.key);
        for file in self.layer(layer) {
            if self.text(file)?.along(&path).is_some() {
                return Ok(false);
            }
        }
        Ok(without.is_some_and(|without| text::same(&without, value)))
    }

    /// Takes away the header of a [`TRIED`] section that has nothing below it any more, not even a comment.
    fn drop_empty(&mut self, layer: &Layer, entry: &Entry) -> Result<(), Problem> {
        let Some(section) = tried(entry) else {
            return Ok(());
        };
        let path = keys(section);
        for file in self.layer(layer) {
            let text = self.text(file)?;
            let is_empty = |now: Json| now.as_object().is_some_and(Map::is_empty);
            if text.get(&path).is_some_and(is_empty) && !text.has_comments(&path) {
                self.edit(file, |text| text.remove(&path))?;
            }
        }
        Ok(())
    }

    fn drop_value(&mut self, layer: &Layer, entry: &Entry) -> Result<(), Problem> {
        let path = keys(&entry.key);
        for file in self.layer(layer) {
            self.edit(file, |text| text.remove(&path))?;
        }
        Ok(())
    }

    /// The items of a list or map in one layer, from top to bottom.
    fn items(&self, layer: &Layer, entry: &Entry) -> Result<Vec<Found>, Problem> {
        let mut found = Vec::new();
        for file in self.layer(layer) {
            let folder = folder_of(&self.files[file].path);
            let list = keys(&entry.key);
            let all: Vec<(Step, Json)> = match self.text(file)?.get(&list) {
                Some(Json::Array(items)) => {
                    let steps = (0..items.len()).map(Step::Item);
                    steps.zip(items).collect()
                }
                Some(Json::Object(fields)) => {
                    let steps = fields.into_iter();
                    steps.map(|(key, value)| (Step::Key(key), value)).collect()
                }
                _ => continue,
            };
            for (step, value) in all {
                let kind = item_kind(entry);
                let mut value = tidy(&entry.key, kind, &value).unwrap_or(value);
                for_assets(kind, &mut value, &|asset| join(folder, asset));
                let id = match &step {
                    Step::Key(key) => home_path(key).unwrap_or_else(|_| key.clone()),
                    Step::Item(_) => identity(entry, &value),
                };
                found.push(Found {
                    file,
                    path: below(&list, step),
                    id,
                    value,
                });
            }
        }
        Ok(found)
    }

    fn find(&self, layer: &Layer, entry: &Entry, id: &str) -> Result<Option<Found>, Problem> {
        let items = self.items(layer, entry)?;
        Ok(items.into_iter().find(|item| item.id == id))
    }

    /// Adds an item to a layer, or changes the one that is the same setting.
    fn put_in(
        &mut self,
        layer: &Layer,
        entry: &Entry,
        id: &str,
        value: &Json,
        along: Option<&Along>,
    ) -> Result<(), Problem> {
        let kind = item_kind(entry);
        if let Some(old) = self.find(layer, entry, id)? {
            if text::same(&old.value, value) {
                return Ok(());
            }
            let value = localized(&self.files[old.file].path, kind, value);
            return self.edit(old.file, |text| text.set(&old.path, &value));
        }
        let list = keys(&entry.key);
        let file = self.home(layer, &list)?;
        let value = localized(&self.files[file].path, kind, value);
        self.edit(file, |text| match &entry.value {
            Kind::Map { .. } => text.put(&below(&list, id), &value, along),
            _ => text.insert(&list, usize::MAX, &value, along),
        })
    }

    /// Takes an item out of a layer, however often it is there. Returns what it had besides its value.
    fn drop_item(
        &mut self,
        layer: &Layer,
        entry: &Entry,
        id: &str,
    ) -> Result<Option<Along>, Problem> {
        let mut along = None;
        while let Some(found) = self.find(layer, entry, id)? {
            along = along.or(self.text(found.file)?.along(&found.path));
            self.edit(found.file, |text| text.remove(&found.path))?;
        }
        Ok(along)
    }

    fn own(&self) -> Vec<Layer> {
        self.computers().into_iter().map(Layer::Own).collect()
    }

    /// Where a setting for every computer goes. If there is only one and its own file has it already, that is the place.
    fn common(&self, holds: impl Fn(&Layer) -> Result<bool, Problem>) -> Result<Layer, Problem> {
        if let [only] = self.own().as_slice()
            && holds(only)?
        {
            return Ok(only.clone());
        }
        Ok(Layer::Shared)
    }

    // Settings with one value.

    fn set(&mut self, key: &str, spot: &Spot, value: &Json, reach: &Reach) -> Result<(), Problem> {
        match spot {
            Spot::Section(entries) => {
                let Some(fields) = value.as_object() else {
                    return Err(refuse(
                        "wrong-type",
                        format!("{key} has several settings, so its value has to be a table."),
                    ));
                };
                let names = |entry: &Entry| entry.key[key.len() + 1..].to_owned();
                if let Some(unknown) = fields
                    .keys()
                    .find(|field| !entries.iter().any(|entry| names(entry) == **field))
                {
                    let known: Vec<String> = entries.iter().map(|entry| names(entry)).collect();
                    let hint = closest(unknown, known.iter().map(String::as_str))
                        .map(|near| format!(" Did you mean \"{near}\"?"))
                        .unwrap_or_default();
                    return Err(refuse(
                        "unknown-key",
                        format!("There is no \"{}\" in {key}.{hint}", shown(unknown)),
                    ));
                }
                for entry in entries {
                    let spot = self::spot(&entry.key)?.0;
                    match fields.get(&names(entry)) {
                        Some(value) => self.set(&entry.key, &spot, value, reach)?,
                        None => self.unset(&spot, reach)?,
                    }
                }
                Ok(())
            }
            Spot::Value(entry, field) => self.set_value(entry, field, Some(value), reach),
            Spot::List(entry) => self.set_list(entry, value, reach),
            Spot::Item(entry, id) => {
                let kind = item_kind(entry);
                let id = canonical_id(entry, id);
                if let Kind::Map { .. } = entry.value {
                    let value = tidy(&entry.key, kind, value)?;
                    return self.put_keyed(entry, &id, &value, reach);
                }
                let value = self.incoming(&entry.key, kind, value, &Layer::Shared)?;
                if identity(entry, &value) != id {
                    return Err(refuse(
                        "bad-value",
                        format!(
                            "\"{}\" and the value name two different items of {}.",
                            shown(&id),
                            entry.key
                        ),
                    ));
                }
                self.put_item(entry, &value, reach)
            }
        }
    }

    fn unset(&mut self, spot: &Spot, reach: &Reach) -> Result<(), Problem> {
        match spot {
            Spot::Section(entries) => {
                for entry in entries {
                    let spot = self::spot(&entry.key)?.0;
                    self.unset(&spot, reach)?;
                }
                Ok(())
            }
            Spot::Value(entry, field) => self.set_value(entry, field, None, reach),
            Spot::List(entry) => {
                let layers = match reach {
                    Reach::Common => vec![Layer::Shared],
                    Reach::Every => [vec![Layer::Shared], self.own()].concat(),
                    Reach::Only(names) => own_layers(entry, names),
                };
                for layer in layers {
                    self.drop_value(&layer, entry)?;
                }
                Ok(())
            }
            Spot::Item(entry, id) => {
                let id = canonical_id(entry, id);
                if !is_keyed(entry) {
                    return self.take_out(entry, &id, reach);
                }
                let layers = match reach {
                    Reach::Common => vec![Layer::Shared],
                    Reach::Every => [vec![Layer::Shared], self.own()].concat(),
                    // Back to what the others have, and not away from here.
                    Reach::Only(names) => own_layers(entry, names),
                };
                for layer in layers {
                    self.drop_item(&layer, entry, &id)?;
                    self.drop_empty(&layer, entry)?;
                }
                // What was taken away only here has moved into the files of the others, so it comes back from there.
                if let Reach::Only(names) = reach
                    && let Some(theirs) = self.only_elsewhere(entry, &id, names)?
                {
                    self.put_keyed(entry, &id, &theirs, &Reach::Every)?;
                }
                Ok(())
            }
        }
    }

    /// The value of a shortcut that every computer but these has, the same on each. `None` if these have it too, or if the
    /// others don't agree.
    ///
    /// Only for shortcuts: they can be taken away from a single computer. Whoever unsets another setting, such as a
    /// network, wants it gone from there.
    fn only_elsewhere(
        &self,
        entry: &Entry,
        id: &str,
        names: &[String],
    ) -> Result<Option<Json>, Problem> {
        if entry.key != "shortcut" || self.find(&Layer::Shared, entry, id)?.is_some() {
            return Ok(None);
        }
        let mut theirs: Option<Json> = None;
        for computer in self.computers() {
            let there = self.find(&Layer::Own(computer.clone()), entry, id)?;
            match (names.contains(&computer), there) {
                (true, None) => {}
                (false, Some(found))
                    if theirs
                        .as_ref()
                        .is_none_or(|value| text::same(value, &found.value)) =>
                {
                    theirs = Some(found.value);
                }
                _ => return Ok(None),
            }
        }
        Ok(theirs)
    }

    /// The keys of the shortcuts that all other computers have and this one hasn't, because they were removed only there.
    /// [`Change::Unset`] for this computer brings each of them back.
    pub fn left_out(&self, computer: &str) -> Vec<String> {
        let names = [computer.to_owned()];
        let found = || -> Result<Vec<String>, Problem> {
            let entry = entry("shortcut")?;
            let Some(other) = self.computers().into_iter().find(|name| name != computer) else {
                return Ok(Vec::new());
            };
            let mut keys = Vec::new();
            for item in self.items(&Layer::Own(other), entry)? {
                if self.only_elsewhere(entry, &item.id, &names)?.is_some()
                    && !keys.contains(&item.id)
                {
                    keys.push(item.id);
                }
            }
            Ok(keys)
        };
        // A file that can't be read is said elsewhere.
        found().unwrap_or_default()
    }

    /// Sets or, without a value, unsets a setting or one field of it.
    fn set_value(
        &mut self,
        entry: &Entry,
        field: &[String],
        value: Option<&Json>,
        reach: &Reach,
    ) -> Result<(), Problem> {
        if entry.key == "schema" {
            return Err(refuse(
                "fixed-key",
                "schema says how the profile is written, so only an upgrade changes it.",
            ));
        }
        let hardware = is_hardware(entry);
        let each;
        let reach = if entry.scope == Scope::Host && *reach == Reach::Every {
            // Each computer decides this for itself, so there is nothing to share.
            let computers = self.computers();
            each = Reach::Only(computers);
            if self.own().len() > 1 { &each } else { reach }
        } else {
            reach
        };
        if entry.scope == Scope::Host && !hardware && *reach == Reach::Common {
            return Err(refuse(
                "choose-computer",
                format!("{} belongs to one computer. Say which one.", entry.key),
            ));
        }
        if entry.place != Place::Anywhere && matches!(reach, Reach::Only(_)) && !hardware {
            return Err(refuse(
                "wrong-place",
                format!(
                    "{} is the same in the whole setup, so it can't be for one computer alone.",
                    entry.key
                ),
            ));
        }
        let layers = match reach {
            Reach::Common => vec![Layer::Shared],
            Reach::Every => {
                vec![self.common(|own| Ok(self.value(own, entry)?.is_some()))?]
            }
            Reach::Only(names) => own_layers(entry, names),
        };
        for layer in &layers {
            // A computer's own value replaces the whole setting, so a single field needs the rest of it as well.
            let whole = match field {
                [] => value
                    .map(|v| self.incoming(&entry.key, &entry.value, v, layer))
                    .transpose()?,
                path => {
                    let mut now = self.value(layer, entry)?;
                    // A window clearing e.g. the last column width means
                    // "use the app default here", even when a shared table
                    // supplied the old width. Keep an empty override then.
                    let preference = entry.key.starts_with("preferences.");
                    let inherited = preference
                        && *layer != Layer::Shared
                        && self.value(&Layer::Shared, entry)?.is_some();
                    if now.is_none() && value.is_none() && !inherited {
                        continue;
                    }
                    if now.is_none() {
                        now = self.value(&Layer::Shared, entry)?;
                    }
                    let mut fields = match now {
                        Some(Json::Object(fields)) => fields,
                        _ => Map::new(),
                    };
                    change_field(&mut fields, path, value);
                    if fields.is_empty() && value.is_none() && preference && !inherited {
                        None
                    } else {
                        Some(self.incoming(&entry.key, &entry.value, &fields.into(), layer)?)
                    }
                }
            };
            match whole {
                Some(whole) if !self.counts_anyway(layer, entry, &whole)? => {
                    self.put_value(layer, entry, &whole)?;
                }
                _ => {
                    self.drop_value(layer, entry)?;
                    self.drop_empty(layer, entry)?;
                }
            }
        }
        if *reach == Reach::Every {
            // They were all named, so none keeps a value of its own.
            for own in self.own() {
                if !layers.contains(&own) {
                    self.drop_value(&own, entry)?;
                }
            }
        }
        Ok(())
    }

    // Settings that add up.

    /// Makes sure that these computers have an item. If all have it, it is in `doma.toml`, and otherwise in the files of
    /// those that do.
    fn add(&mut self, entry: &Entry, item: &Json, reach: &Reach) -> Result<(), Problem> {
        let id = identity(entry, item);
        if self.find(&Layer::Shared, entry, &id)?.is_some() {
            return Ok(());
        }
        if is_ordered(entry) {
            let mut lists = self.lists(entry)?;
            let has_it = |list: &[(String, Json)]| list.iter().any(|(other, _)| *other == id);
            // The end of the shared list isn't the end for a computer that adds something to it.
            let mut own_ends = false;
            for own in self.own() {
                own_ends |= !self.items(&own, entry)?.is_empty();
            }
            let for_each = match reach {
                Reach::Common => lists.values().any(|list| has_it(list)),
                Reach::Every => own_ends,
                Reach::Only(_) => true,
            };
            if for_each {
                for (name, list) in &mut lists {
                    let named = !matches!(reach, Reach::Only(names) if !names.contains(name));
                    if named && !has_it(list) {
                        list.push((id.clone(), item.clone()));
                    }
                }
                return self.set_lists(entry, &lists);
            }
        }
        let own = self.own();
        let mut wanted = Vec::new();
        for layer in &own {
            let named = match (reach, layer) {
                (Reach::Only(names), Layer::Own(name)) => names.contains(name),
                _ => true,
            };
            if named || self.find(layer, entry, &id)?.is_some() {
                wanted.push(layer);
            }
        }
        if wanted.len() < own.len() {
            for layer in wanted {
                self.put_in(layer, entry, &id, item, None)?;
            }
            return Ok(());
        }
        if self.common(|own| Ok(self.find(own, entry, &id)?.is_some()))? != Layer::Shared {
            return Ok(());
        }
        let mut along = None;
        for layer in &own {
            along = along.or(self.drop_item(layer, entry, &id)?);
        }
        self.put_in(&Layer::Shared, entry, &id, item, along.as_ref())
    }

    /// Makes sure that these computers don't have an item. Nothing is subtracted, so an entry for all moves into the
    /// files of the others.
    fn take_out(&mut self, entry: &Entry, id: &str, reach: &Reach) -> Result<(), Problem> {
        let id = canonical_id(entry, id);
        let Reach::Only(names) = reach else {
            for layer in [vec![Layer::Shared], self.own()].concat() {
                self.drop_item(&layer, entry, &id)?;
            }
            return Ok(());
        };
        if is_ordered(entry) {
            let mut lists = self.lists(entry)?;
            for (name, list) in &mut lists {
                if names.contains(name) {
                    list.retain(|(other, _)| *other != id);
                }
            }
            return self.set_lists(entry, &lists);
        }
        let shared = self.find(&Layer::Shared, entry, &id)?;
        for name in names {
            self.drop_item(&Layer::Own(name.clone()), entry, &id)?;
        }
        let Some(shared) = shared else {
            return Ok(());
        };
        let along = self.drop_item(&Layer::Shared, entry, &id)?;
        for own in self.own() {
            let others = !matches!(&own, Layer::Own(name) if names.contains(name));
            if others && self.find(&own, entry, &id)?.is_none() {
                self.put_in(&own, entry, &id, &shared.value, along.as_ref())?;
            }
        }
        Ok(())
    }

    /// What each computer has in a list, put together from the files.
    fn lists(&self, entry: &Entry) -> Result<Lists, Problem> {
        let mut lists = Lists::new();
        for name in self.computers() {
            let mut list: Vec<(String, Json)> = Vec::new();
            for layer in [Layer::Shared, Layer::Own(name.clone())] {
                for item in self.items(&layer, entry)? {
                    if !list.iter().any(|(id, _)| *id == item.id) {
                        list.push((item.id, item.value));
                    }
                }
            }
            lists.insert(name, list);
        }
        Ok(lists)
    }

    /// Gives every computer exactly this list, where the order counts.
    ///
    /// What `doma.toml` has comes first on all of them. So it keeps only what they all begin with, and the rest moves into
    /// their own files.
    fn set_lists(&mut self, entry: &Entry, lists: &Lists) -> Result<(), Problem> {
        let mut shared = self.items(&Layer::Shared, entry)?;
        let mut seen = BTreeSet::new();
        shared.retain(|item| seen.insert(item.id.clone()));
        let begins_like = |list: &Vec<(String, Json)>| {
            let pairs = shared.iter().zip(list);
            pairs
                .take_while(|(a, (id, value))| a.id == *id && text::same(&a.value, value))
                .count()
        };
        let stays = lists.values().map(begins_like).min();
        let stays = stays.unwrap_or(shared.len());
        let along = self.all_along(&shared[stays..])?;
        let before = self.lists(entry)?;
        for (name, list) in lists {
            if stays < shared.len() || before.get(name) != Some(list) {
                self.sync_layer(&Layer::Own(name.clone()), entry, &list[stays..], &along)?;
            }
        }
        if stays == shared.len() {
            return Ok(());
        }
        shared.truncate(stays);
        let shared = shared.into_iter().map(|item| (item.id, item.value));
        self.sync_layer(&Layer::Shared, entry, &shared.collect::<Vec<_>>(), &[])
    }

    fn all_along(&self, items: &[Found]) -> Result<Vec<(Json, Along)>, Problem> {
        let mut along = Vec::new();
        for item in items {
            let what = self.text(item.file)?.along(&item.path);
            along.extend(what.map(|what| (item.value.clone(), what)));
        }
        Ok(along)
    }

    /// Adds an item, or replaces the one that is the same setting.
    fn put_item(&mut self, entry: &Entry, item: &Json, reach: &Reach) -> Result<(), Problem> {
        if !is_keyed(entry) {
            return self.add(entry, item, reach);
        }
        self.put_keyed(entry, &identity(entry, item), item, reach)
    }

    fn put_keyed(
        &mut self,
        entry: &Entry,
        id: &str,
        item: &Json,
        reach: &Reach,
    ) -> Result<(), Problem> {
        match reach {
            Reach::Common => self.put_in(&Layer::Shared, entry, id, item, None),
            Reach::Every => {
                let layer = self.common(|own| Ok(self.find(own, entry, id)?.is_some()))?;
                let mut along = None;
                for own in self.own() {
                    if own != layer {
                        along = along.or(self.drop_item(&own, entry, id)?);
                    }
                }
                self.put_in(&layer, entry, id, item, along.as_ref())
            }
            Reach::Only(names) => {
                for layer in own_layers(entry, names) {
                    self.put_in(&layer, entry, id, item, None)?;
                }
                Ok(())
            }
        }
    }

    /// Makes a whole list say exactly this.
    fn set_list(&mut self, entry: &Entry, value: &Json, reach: &Reach) -> Result<(), Problem> {
        let layer = match reach {
            Reach::Only(names) if names.len() == 1 => own_layers(entry, names)[0].clone(),
            _ => Layer::Shared,
        };
        let value = self.incoming(&entry.key, &entry.value, value, &layer)?;
        let target: Vec<(String, Json)> = match value {
            Json::Array(items) => {
                let mut target: Vec<(String, Json)> = Vec::new();
                for item in items {
                    let id = identity(entry, &item);
                    if !target.iter().any(|(other, _)| *other == id) {
                        target.push((id, item));
                    }
                }
                target
            }
            Json::Object(fields) => fields
                .into_iter()
                .map(|(key, value)| (canonical_id(entry, &key), value))
                .collect(),
            _ => {
                return Err(refuse(
                    "wrong-type",
                    format!("{} has to be {}.", entry.key, entry.value.expected()),
                ));
            }
        };
        let wanted = |id: &str| target.iter().any(|(other, _)| other == id);
        match reach {
            Reach::Common => {
                let before = self.items(&Layer::Shared, entry)?;
                self.sync_layer(&Layer::Shared, entry, &target, &[])?;
                if is_keyed(entry) {
                    return Ok(());
                }
                // What is new for all of them doesn't have to be in the file of one.
                let new = target.iter().map(|(id, _)| id);
                for id in new.filter(|id| !before.iter().any(|item| item.id == **id)) {
                    for own in self.own() {
                        self.drop_item(&own, entry, id)?;
                    }
                }
                Ok(())
            }
            Reach::Every => {
                let mut shared = target.clone();
                let mut along = Vec::new();
                let own = self.own();
                if let [only @ Layer::Own(name)] = own.as_slice() {
                    if is_ordered(entry) && !self.items(only, entry)?.is_empty() {
                        return self.set_lists(entry, &Lists::from([(name.clone(), target)]));
                    }
                    // What its own file has stays there.
                    let there: Vec<String> = self
                        .items(only, entry)?
                        .into_iter()
                        .map(|item| item.id)
                        .collect();
                    let (mine, rest): (Vec<_>, Vec<_>) = target
                        .iter()
                        .cloned()
                        .partition(|(id, _)| there.contains(id));
                    let only_there =
                        self.items(&Layer::Shared, entry)?.is_empty() && !there.is_empty();
                    if only_there {
                        return self.sync_layer(only, entry, &target, &[]);
                    }
                    self.sync_layer(only, entry, &mine, &[])?;
                    shared = rest;
                } else {
                    for own in &own {
                        along.extend(self.all_along(&self.items(own, entry)?)?);
                        self.sync_layer(own, entry, &[], &[])?;
                    }
                }
                self.sync_layer(&Layer::Shared, entry, &shared, &along)
            }
            Reach::Only(names) => {
                if is_hardware(entry) {
                    for layer in own_layers(entry, names) {
                        self.sync_layer(&layer, entry, &target, &[])?;
                    }
                    return Ok(());
                }
                if is_ordered(entry) {
                    let mut lists = self.lists(entry)?;
                    for name in names {
                        lists.insert(name.clone(), target.clone());
                    }
                    return self.set_lists(entry, &lists);
                }
                for item in self.items(&Layer::Shared, entry)? {
                    if !wanted(&item.id) {
                        self.take_out(entry, &item.id, reach)?;
                    }
                }
                let shared = self.items(&Layer::Shared, entry)?;
                let more: Vec<(String, Json)> = target
                    .iter()
                    .filter(|(id, value)| {
                        !shared
                            .iter()
                            .any(|item| item.id == *id && text::same(&item.value, value))
                    })
                    .cloned()
                    .collect();
                for layer in own_layers(entry, names) {
                    self.sync_layer(&layer, entry, &more, &[])?;
                }
                Ok(())
            }
        }
    }

    /// Makes the files of a layer together hold exactly these items. `along` is for those that come from another file.
    fn sync_layer(
        &mut self,
        layer: &Layer,
        entry: &Entry,
        target: &[(String, Json)],
        along: &[(Json, Along)],
    ) -> Result<(), Problem> {
        let list = keys(&entry.key);
        let mut holding = Vec::new();
        for file in self.layer(layer) {
            if self.text(file)?.get(&list).is_some() {
                holding.push(file);
            }
        }
        if holding.is_empty() && target.is_empty() {
            return Ok(());
        }
        let is_map = matches!(entry.value, Kind::Map { .. });
        if holding.len() <= 1 && !is_map || is_ordered(entry) {
            let now = self.items(layer, entry)?;
            let is_same = |item: &Found, (id, value): &(String, Json)| {
                item.id == *id && text::same(&item.value, value)
            };
            // Another spelling of the same item is no change.
            if now.len() == target.len() && now.iter().zip(target).all(|(a, b)| is_same(a, b)) {
                return Ok(());
            }
            // One list, so the order can be the wanted one, too. If several files have a part of it, what is new goes
            // where the item before it is.
            let first = self.home(layer, &list)?;
            let ids: Vec<&String> = now.iter().map(|item| &item.id).collect();
            let wanted: Vec<&String> = target.iter().map(|(id, _)| id).collect();
            let stay = text::common(&ids, &wanted, &|a, b| a == b);
            let mut parts: BTreeMap<usize, Vec<Json>> = BTreeMap::from([(first, Vec::new())]);
            parts.extend(holding.iter().map(|file| (*file, Vec::new())));
            let mut file = first;
            for (i, (_, value)) in target.iter().enumerate() {
                if let Some((old, _)) = stay.iter().find(|(_, new)| *new == i) {
                    file = now[*old].file;
                }
                let value = localized(&self.files[file].path, item_kind(entry), value);
                parts.entry(file).or_default().push(value);
            }
            let kind = item_kind(entry);
            let alike = |a: &Json, b: &Json| {
                let canonical = |value: &Json| {
                    let value = tidy(&entry.key, kind, value).unwrap_or_else(|_| value.clone());
                    identity(entry, &value)
                };
                canonical(a) == canonical(b)
            };
            let along = [along, &self.all_along(&now)?].concat();
            for (file, part) in parts {
                self.edit(file, |text| text.sync(&list, &part, &alike, &along))?;
            }
            return Ok(());
        }
        for item in self.items(layer, entry)? {
            if !target.iter().any(|(id, _)| *id == item.id) {
                self.drop_item(layer, entry, &item.id)?;
            }
        }
        for (id, value) in target {
            self.put_in(layer, entry, id, value, None)?;
        }
        Ok(())
    }

    // Folders to keep.

    /// The entries that count for a computer, or with `None`, those that all have in common.
    fn keep_of(&self, computer: Option<&String>) -> Result<Keep, Problem> {
        let list = |key: &str| -> Result<Vec<String>, Problem> {
            let entry = entry(key)?;
            let mut rules = self.items(&Layer::Shared, entry)?;
            if let Some(name) = computer {
                rules.extend(self.items(&Layer::Own(name.clone()), entry)?);
            }
            Ok(rules.into_iter().map(|rule| rule.id).collect())
        };
        Ok(Keep {
            folders: list("keep.folders")?,
            files: list("keep.files")?,
            temporary: list("keep.temporary")?,
        })
    }

    /// Everything that is kept, also without an entry.
    fn folders(&self, computer: Option<&String>) -> Result<Vec<String>, Problem> {
        Ok(self.keep_of(computer)?.all())
    }

    /// Whether a folder is kept on any of these computers, or on all of them.
    fn is_kept_on(&self, folder: &str, reach: &Reach) -> Result<bool, Problem> {
        let mut computers = vec![None];
        match reach {
            Reach::Common | Reach::Every => {}
            Reach::Only(names) => computers = names.iter().map(Some).collect(),
        }
        for computer in computers {
            let keep = self.keep_of(computer)?;
            if keep.files.iter().any(|file| file == folder)
                || folder_state(&keep.all(), folder) != FolderState::Temporary
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn let_go(&mut self, path: &str, reach: &Reach) -> Result<(), Problem> {
        if self.is_kept_on(path, reach)? {
            return Err(refuse(
                "is-kept",
                format!("{} is kept, so a restart doesn't erase it.", shown(path)),
            ));
        }
        self.add(entry("keep.temporary")?, &Json::from(path), reach)
    }

    fn keep(&mut self, folder: &str, reach: &Reach) -> Result<(), Problem> {
        self.take_out(entry("keep.temporary")?, folder, reach)?;
        let covered = |rules: Vec<String>| folder_state(&rules, folder) != FolderState::Temporary;
        let entry = entry("keep.folders")?;
        let item = Json::from(folder);
        if covered(self.folders(None)?) {
            return Ok(());
        }
        let names = match reach {
            Reach::Common | Reach::Every => self.computers(),
            Reach::Only(names) => names.clone(),
        };
        let mut missing = Vec::new();
        for name in &names {
            if !covered(self.folders(Some(name))?) {
                missing.push(name.clone());
            }
        }
        if missing.is_empty() && !names.is_empty() {
            // Each keeps it already, perhaps with different folders above it.
            return Ok(());
        }
        match reach {
            Reach::Common | Reach::Every => self.add(entry, &item, reach),
            Reach::Only(_) => self.add(entry, &item, &Reach::Only(missing)),
        }
    }

    fn stop_keeping(&mut self, folder: &str, reach: &Reach) -> Result<(), Problem> {
        let mut rules = self.folders(None)?;
        let mut has_entry = self
            .keep_of(None)?
            .folders
            .iter()
            .any(|rule| rule == folder);
        let names = match reach {
            Reach::Common | Reach::Every => self.computers(),
            Reach::Only(names) => names.clone(),
        };
        for name in &names {
            rules.extend(self.folders(Some(name))?);
            has_entry |= self
                .keep_of(Some(name))?
                .folders
                .iter()
                .any(|rule| rule == folder);
        }
        if !rules.iter().any(|rule| rule == folder) {
            return match folder_state(&rules, folder) {
                FolderState::Temporary => Ok(()),
                FolderState::Persistent => Err(refuse(
                    "always-kept",
                    match folder == PROFILE {
                        true => "Doma's own profile is in this folder, so it is always kept.",
                        false => {
                            "What Doma remembers about this computer is in this folder, so it is always kept."
                        }
                    },
                )),
                FolderState::Inherited { from } if rules.contains(&from) => Err(refuse(
                    "kept-with-parent",
                    format!(
                        "{0} is kept with {1}. Stop keeping {1}, or leave it.",
                        shown(folder),
                        shown(&from)
                    ),
                )),
                FolderState::Inherited { .. } => Err(refuse(
                    "always-kept",
                    "This folder belongs to Doma itself, so it is always kept.",
                )),
            };
        }
        if has_entry {
            self.take_out(entry("keep.folders")?, folder, reach)?;
        }
        // The usual folders are kept without an entry, unless something says that they may go.
        if crate::restart::defaults().any(|path| path == folder)
            && self.is_kept_on(folder, reach)?
        {
            self.add(entry("keep.temporary")?, &Json::from(folder), reach)?;
        }
        Ok(())
    }

    // Files in the repository.

    /// The switches in a layer by path. A computer's own ones come on top of what all have in common.
    fn switches(&self, layer: &Layer) -> Result<BTreeMap<String, FileRule>, Problem> {
        let entry = entry("files")?;
        let mut rules = BTreeMap::new();
        let layers = match layer {
            Layer::Shared => vec![Layer::Shared],
            own => vec![Layer::Shared, own.clone()],
        };
        for layer in layers {
            for item in self.items(&layer, entry)? {
                if let Ok(rule) = serde_json::from_value(item.value) {
                    rules.insert(item.id, rule);
                }
            }
        }
        Ok(rules)
    }

    fn set_file(
        &mut self,
        path: &str,
        include: Option<bool>,
        encrypted: Option<bool>,
        reach: &Reach,
        edited: &mut Edited,
    ) -> Result<(), Problem> {
        let entry = entry("files")?;
        if include.is_none() && encrypted.is_none() {
            return self.take_out(entry, path, reach);
        }
        if include == Some(false) && encrypted == Some(true) {
            return Err(refuse(
                "encrypted-not-included",
                format!(
                    "{} can't be encrypted in the repository and left out of it. Choose one of the two.",
                    shown(path)
                ),
            ));
        }
        let probe = FileRule {
            include: true,
            encrypted: false,
        };
        if file_rule(&BTreeMap::from([(path.to_owned(), probe)]), path).is_none() {
            // An entry would change nothing.
            if include == Some(true) || encrypted == Some(true) {
                return Err(refuse(
                    "never-included",
                    format!(
                        "{} belongs to Doma itself, so it never goes into the repository. Choose another file.",
                        shown(path)
                    ),
                ));
            }
            return Ok(());
        }
        let only;
        let reach = match self.common(|own| Ok(self.find(own, entry, path)?.is_some()))? {
            // The only computer there is, and its own file has the entry already.
            Layer::Own(name) if *reach == Reach::Every => {
                only = Reach::Only(vec![name]);
                &only
            }
            _ => reach,
        };

        // What each of the named computers has now, and in the first place what all have in common. That counts for
        // computers that come later.
        let named = |layer: &Layer| match (reach, layer) {
            (Reach::Only(names), Layer::Own(name)) => names.contains(name),
            (Reach::Only(_), _) => false,
            _ => true,
        };
        let mut views = Vec::new();
        for layer in [vec![Layer::Shared], self.own()].concat() {
            if named(&layer) {
                let rules = self.switches(&layer)?;
                let now = rule_for(&rules, path);
                let has_own = layer != Layer::Shared && self.find(&layer, entry, path)?.is_some();
                views.push(View {
                    layer,
                    rules,
                    has_own,
                    now,
                    wanted: now,
                    matters: false,
                });
            }
        }
        let one_encrypts = views.iter().any(|view| view.now.encrypted);
        let computers = self.own().len();
        for view in &mut views {
            let now = view.now;
            if *reach == Reach::Common && view.has_own {
                // It keeps its own switches. It may leave the file out, but it can't make public what all others encrypt.
                view.wanted.encrypted |= encrypted == Some(true) && now.include;
            } else {
                if let Some(include) = include {
                    view.wanted.include = include;
                    // Who gets the file only now gets it as the one that has it.
                    view.wanted.encrypted |= include && !now.include && one_encrypts;
                }
                if let Some(encrypted) = encrypted {
                    view.wanted.encrypted = encrypted;
                    view.wanted.include |= encrypted;
                }
                view.wanted.encrypted &= view.wanted.include;
            }
            // If all computers are as wanted, `doma.toml` still has to say so for those that come later. It needs nothing
            // about a file that it doesn't list.
            view.matters = view.wanted != now
                && match (&view.layer, computers) {
                    (Layer::Shared, 1) => false,
                    (Layer::Shared, 2..) => file_rule(&view.rules, path).is_some(),
                    _ => true,
                };
        }
        if !views.iter().any(|view| view.matters) {
            return Ok(());
        }
        for view in views.iter().filter(|view| view.now != view.wanted) {
            let inside = view.rules.keys().filter(|other| is_below(other, path));
            edited.below.extend(inside.cloned());
        }
        edited.below.sort();
        edited.below.dedup();
        self.write_rules(path, &views, reach)
    }

    /// Writes what is wanted for a file: into `doma.toml` what suits most, and only what is different into the computers'
    /// own files.
    fn write_rules(&mut self, path: &str, views: &[View], reach: &Reach) -> Result<(), Problem> {
        let entry = entry("files")?;
        if let Some(common) = views.iter().find(|view| view.layer == Layer::Shared) {
            // Those that an entry in `doma.toml` is right for.
            let wanted = common.wanted;
            let reached: Vec<&View> = views
                .iter()
                .filter(|view| view.wanted == wanted && (*reach == Reach::Every || !view.has_own))
                .collect();
            if reached.iter().any(|view| view.matters) {
                let is_right_without = |view: &&View| {
                    let mut rules = view.rules.clone();
                    rules.remove(path);
                    rule_for(&rules, path) == wanted
                };
                if reached.iter().all(is_right_without) {
                    // What stands above it says the same already.
                    self.drop_item(&Layer::Shared, entry, path)?;
                } else {
                    let own = views.iter().find(|view| view.has_own);
                    let along = match own {
                        Some(own) if *reach == Reach::Every => {
                            self.along(&own.layer, entry, path)?
                        }
                        _ => None,
                    };
                    self.put_rule(&Layer::Shared, path, wanted, along.as_ref())?;
                }
            }
        }
        for view in views.iter().filter(|view| view.layer != Layer::Shared) {
            let is_right = rule_for(&self.switches(&view.layer)?, path) == view.wanted;
            if is_right && !(view.has_own && *reach == Reach::Every) {
                continue;
            }
            let mut rules = self.switches(&Layer::Shared)?;
            for item in self.items(&view.layer, entry)? {
                if item.id != path
                    && let Ok(rule) = serde_json::from_value(item.value)
                {
                    rules.insert(item.id, rule);
                }
            }
            if rule_for(&rules, path) == view.wanted {
                self.drop_item(&view.layer, entry, path)?;
            } else {
                self.put_rule(&view.layer, path, view.wanted, None)?;
            }
        }
        Ok(())
    }

    fn put_rule(
        &mut self,
        layer: &Layer,
        path: &str,
        rule: FileRule,
        along: Option<&Along>,
    ) -> Result<(), Problem> {
        let value = serde_json::to_value(rule).map_err(|_| text::stuck())?;
        self.put_in(layer, entry("files")?, path, &value, along)
    }

    fn along(&self, layer: &Layer, entry: &Entry, id: &str) -> Result<Option<Along>, Problem> {
        Ok(match self.find(layer, entry, id)? {
            Some(found) => self.text(found.file)?.along(&found.path),
            None => None,
        })
    }

    fn moved(&mut self, from: &str, to: &str, edited: &mut Edited) -> Result<(), Problem> {
        if from == to {
            return Ok(());
        }
        if is_below(to, from) {
            return Err(refuse(
                "bad-value",
                format!("{} can't move into itself.", shown(from)),
            ));
        }
        let layers = [vec![Layer::Shared], self.own()].concat();
        let mut before = Vec::new();
        for layer in &layers {
            before.push(self.switches(layer)?);
        }
        let files = entry("files")?;
        for (i, layer) in layers.iter().enumerate() {
            // An entry in `doma.toml` counts on every computer.
            let counts = match layer {
                Layer::Shared => &before[..],
                _ => &before[i..=i],
            };
            self.make_room(layer, counts, from, to)?;
            self.follow(layer, files, from, to)?;
            self.follow(layer, entry("keep.folders")?, from, to)?;
            self.follow(layer, entry("keep.files")?, from, to)?;
            self.follow(layer, entry("keep.temporary")?, from, to)?;
        }

        // Nothing gets readable without a word about it.
        for (layer, before) in layers.iter().zip(&before) {
            let after = self.switches(layer)?;
            for name in after.keys().map(String::as_str).chain([to]) {
                let Some(rest) = name_in(name, to) else {
                    continue;
                };
                let Some((says_so, _)) = file_rule(&after, name).filter(|(_, rule)| is_open(rule))
                else {
                    continue;
                };
                let was = file_rule(before, &format!("{from}{rest}"));
                let opens = match was {
                    Some((_, was)) => !is_open(&was),
                    // An ordinary file in a folder that is included goes along like any other in it. Nobody expects that
                    // because of an entry that was there for something else.
                    None => name_in(&says_so, to).is_some(),
                };
                if opens {
                    edited.now_readable.push(name.to_owned());
                }
            }
        }
        edited.now_readable.sort();
        edited.now_readable.dedup();
        Ok(())
    }

    /// Before something gets a new name, decides about entries that are there under this name. They may be left over from
    /// something that is gone, or belong to a folder that becomes one with this one. Nobody can tell from here, so of two
    /// entries for the same file, the one that shows less counts.
    ///
    /// `before` are the switches of each computer that this layer counts for, before anything moved.
    fn make_room(
        &mut self,
        layer: &Layer,
        before: &[BTreeMap<String, FileRule>],
        from: &str,
        to: &str,
    ) -> Result<(), Problem> {
        let entry = entry("files")?;
        let items = self.items(layer, entry)?;
        for item in &items {
            let Some(rest) = name_in(&item.id, to) else {
                continue;
            };
            if name_in(&item.id, from).is_some() {
                continue;
            }
            let Ok(there) = serde_json::from_value::<FileRule>(item.value.clone()) else {
                continue;
            };
            let old_name = format!("{from}{rest}");
            let was = before
                .iter()
                .filter_map(|rules| file_rule(rules, &old_name))
                .map(|(_, rule)| shows(&rule))
                .min();
            let comes = items.iter().any(|other| other.id == old_name);
            if was.is_some_and(|was| was < shows(&there) || comes && was == shows(&there)) {
                self.drop_item(layer, entry, &item.id)?;
            } else if comes {
                self.drop_item(layer, entry, &old_name)?;
            }
        }
        Ok(())
    }

    /// Gives the entries for something and for what is in it the new name.
    fn follow(
        &mut self,
        layer: &Layer,
        entry: &Entry,
        from: &str,
        to: &str,
    ) -> Result<(), Problem> {
        let items = self.items(layer, entry)?.into_iter().map(|item| item.id);
        let mut moving: Vec<String> = items.filter(|id| name_in(id, from).is_some()).collect();
        // The new name can be the one of a folder above it. Then the inner names only get free one after the other.
        moving.sort_by_key(String::len);
        for id in moving {
            let Some(rest) = name_in(&id, from) else {
                continue;
            };
            let name = format!("{to}{rest}");
            if self.find(layer, entry, &name)?.is_some() {
                // A folder that is already kept needs no second rule.
                self.drop_item(layer, entry, &id)?;
            }
            while let Some(item) = self.find(layer, entry, &id)? {
                self.edit(item.file, |text| match &entry.value {
                    Kind::Map { .. } => text.rename(&item.path, &name),
                    _ => text.set(&item.path, &Json::from(name.as_str())),
                })?;
            }
        }
        Ok(())
    }

    // Computers.

    fn has_computer(&self, computer: &str) -> Result<(), Problem> {
        check_computer_name(computer)?;
        let known = self.computers();
        match known.is_empty() || known.iter().any(|name| name == computer) {
            true => Ok(()),
            false => Err(self.unknown_computer(computer)),
        }
    }

    fn set_projection(
        &mut self,
        computer: &str,
        displays: &[String],
        show: Projection,
    ) -> Result<(), Problem> {
        self.has_computer(computer)?;
        let schema = Schema::current();
        let mut entries = schema.hardware.iter();
        let entry = entries.find(|entry| entry.key == "projection");
        let entry = entry.ok_or_else(text::stuck)?;
        let layer = Layer::Hardware(computer.to_owned());
        let together = Projection::of(displays.iter().map(String::as_str));
        // Written by hand, the names can be in any order.
        let known = self.items(&layer, entry)?;
        let mut known = known.into_iter().map(|item| item.id);
        let known = known.find(|id| Projection::of([id.as_str()]) == together);
        let id = known.unwrap_or(together);
        self.put_in(&layer, entry, &id, &Json::from(show.name()), None)
    }

    fn set_displays(&mut self, computer: &str, displays: &[Display]) -> Result<(), Problem> {
        self.has_computer(computer)?;
        let schema = Schema::current();
        let entry = schema.hardware.iter().find(|entry| entry.key == "display");
        let entry = entry.ok_or_else(text::stuck)?;
        let layer = Layer::Hardware(computer.to_owned());
        // The compositor reports screens in its own order. Keep existing tables in place
        // and append new displays in the order they arrived.
        let saved = self.items(&layer, entry)?;
        let mut displays: Vec<_> = displays.iter().collect();
        displays.sort_by_key(|display| {
            saved
                .iter()
                .position(|item| item.id == display.name)
                .unwrap_or(saved.len())
        });
        let mut target = Vec::new();
        for display in displays {
            let mut value = serde_json::to_value(display).map_err(|_| text::stuck())?;
            let old = saved.iter().find(|item| item.id == display.name);
            if let Json::Object(fields) = &mut value {
                // What everybody has anyway is only written if it is there already.
                let usual = [
                    ("on", Json::from(true)),
                    ("scale", Json::from(1.0)),
                    ("rotation", Json::from(0)),
                ];
                for (field, usual) in usual {
                    let written = old.is_some_and(|old| old.value.get(field).is_some());
                    if !written
                        && fields
                            .get(field)
                            .is_some_and(|value| text::same(value, &usual))
                    {
                        fields.shift_remove(field);
                    }
                }
            }
            target.push(value);
        }
        self.set_list(
            entry,
            &target.into(),
            &Reach::Only(vec![computer.to_owned()]),
        )
    }

    fn rename_computer(&mut self, from: &str, to: &str) -> Result<(), Problem> {
        check_computer_name(to)?;
        let known = self.computers();
        if !known.iter().any(|name| name == from) {
            return Err(self.unknown_computer(from));
        }
        if from == to {
            return Ok(());
        }
        // Names that differ only in capitals would be the same computer on the network.
        let taken = known
            .iter()
            .find(|name| *name != from && name.eq_ignore_ascii_case(to));
        if let Some(taken) = taken {
            return Err(refuse(
                "name-taken",
                format!("There is already a computer called \"{taken}\". Choose another name."),
            ));
        }
        self.leave(from, Some(to))?;
        self.relabel(from, to)
    }

    /// Gives a computer another name in memory, with everything that names something in its folder.
    fn relabel(&mut self, from: &str, to: &str) -> Result<(), Problem> {
        let (old, new) = (format!("{HOSTS}/{from}/"), format!("{HOSTS}/{to}/"));
        for file in &mut self.files {
            if file.computer.as_deref() == Some(from) {
                file.computer = Some(to.to_owned());
                if let Some(rest) = file.path.strip_prefix(&old) {
                    file.path = format!("{new}{rest}");
                }
            }
        }
        for i in 0..self.files.len() {
            if is_leaving(&self.files[i]) || self.files[i].hardware {
                continue;
            }
            let path = self.files[i].path.clone();
            let folder = folder_of(&path);
            let renamed = |asset: &str| {
                let there = join(folder, asset);
                match there.strip_prefix(&old) {
                    Some(rest) => localize(folder, &format!("{new}{rest}")),
                    None => asset.to_owned(),
                }
            };
            for entry in &Schema::current().profile {
                let path = keys(&entry.key);
                let Some(mut value) = self.text(i)?.get(&path) else {
                    continue;
                };
                for_assets(&entry.value, &mut value, &renamed);
                self.edit(i, |text| text.set(&path, &value))?;
            }
            let imports = self.text(i)?.list(&keys("imports"));
            for (at, import) in imports.iter().enumerate() {
                if let Some(import) = import.as_str() {
                    let path = below(&keys("imports"), Step::Item(at));
                    self.edit(i, |text| text.set(&path, &renamed(import).into()))?;
                }
            }
        }
        self.files.sort_by(|a, b| a.computer.cmp(&b.computer));
        Ok(())
    }

    fn remove_computer(&mut self, computer: &str) -> Result<(), Problem> {
        if !self.computers().iter().any(|name| name == computer) {
            return Err(self.unknown_computer(computer));
        }
        let folder = format!("{HOSTS}/{computer}/");
        let mut layers = vec![Layer::Shared];
        layers.extend(
            self.own()
                .into_iter()
                .filter(|own| *own != Layer::Own(computer.to_owned())),
        );
        for layer in &layers {
            for i in self.layer(layer) {
                let file = &self.files[i];
                let text = self.text(i)?;
                for entry in &Schema::current().profile {
                    let Some(mut value) = text.get(&keys(&entry.key)) else {
                        continue;
                    };
                    let used = std::cell::RefCell::new(None);
                    for_assets(&entry.value, &mut value, &|asset| {
                        let there = join(folder_of(&file.path), asset);
                        if there.starts_with(&folder) {
                            used.replace(Some(there));
                        }
                        asset.to_owned()
                    });
                    if let Some(used) = used.into_inner() {
                        return Err(Problem {
                            code: "in-use".into(),
                            file: Some(file.path.clone()),
                            line: text.line(&keys(&entry.key)),
                            message: format!(
                                "{} names \"{}\", which would go away with {computer}. Choose another file first.",
                                entry.key,
                                shown(&used)
                            ),
                        });
                    }
                }
            }
        }
        self.leave(computer, None)?;
        self.files
            .retain(|file| file.computer.as_deref() != Some(computer));
        Ok(())
    }

    /// Notes that a computer's folder on the disk gets another name, or goes away.
    ///
    /// The note is an entry in `files` for the folder itself, which belongs to nobody and says nothing. Its path ends with
    /// a slash, as no file's does, and its text is the new name of the computer in a comment.
    fn leave(&mut self, computer: &str, to: Option<&str>) -> Result<(), Problem> {
        let text = to.map(|to| format!("# {to}")).unwrap_or_default();
        let note = Text::new(text).map_err(|_| text::stuck())?;
        // It may already have had another name before the last save.
        let known = self
            .leaving()
            .find(|(_, _, name)| name.as_deref() == Some(computer));
        if let Some((i, folder, _)) = known {
            if to.is_some_and(|to| folder == format!("{HOSTS}/{to}")) {
                self.files.remove(i);
            } else {
                self.files[i].put(note);
            }
            return Ok(());
        }
        let own_folder = |file: &&TomlFile| file.computer.as_deref() == Some(computer);
        if self
            .files
            .iter()
            .filter(own_folder)
            .any(|file| file.on_disk.is_some())
        {
            let mut folder = self.new_file(format!("{HOSTS}/{computer}/"), None, false)?;
            folder.put(note);
            folder.dirty = true;
            self.files.push(folder);
        }
        Ok(())
    }

    /// The folders that [`leave`](Self::leave) noted, and the computers' new names.
    fn leaving(&self) -> impl Iterator<Item = (usize, String, Option<String>)> + '_ {
        self.files
            .iter()
            .enumerate()
            .filter(|(_, file)| is_leaving(file))
            .map(|(i, file)| {
                let to = file.text().strip_prefix("# ").map(String::from);
                (i, file.path.trim_end_matches('/').to_owned(), to)
            })
    }

    /// Where a file is right now. The folder of a renamed computer still has its old name.
    fn place(&self, file: &TomlFile) -> PathBuf {
        if let Some(computer) = &file.computer {
            for (_, folder, to) in self.leaving() {
                let new = format!("{HOSTS}/{computer}/");
                if to.as_ref() == Some(computer)
                    && let Some(rest) = file.path.strip_prefix(&new)
                {
                    return self.root.join(folder).join(rest);
                }
            }
        }
        self.root.join(&file.path)
    }

    // The disk.

    /// Whether somebody else has written to the profile since it was read.
    fn changed_by_hand(&self) -> bool {
        let differs = |file: &TomlFile| match (fs::read(self.place(file)), &file.on_disk) {
            (Ok(now), Some(then)) => now != then.as_bytes(),
            (Err(e), None) => e.kind() != io::ErrorKind::NotFound,
            _ => true,
        };
        let files = self.files.iter().filter(|file| !is_leaving(file));
        files.into_iter().any(differs) || self.computers_on_disk() != self.computers_read()
    }

    /// The folders in `hosts/` that hold a computer.
    fn computers_on_disk(&self) -> BTreeSet<String> {
        let folders = fs::read_dir(self.root.join(HOSTS)).into_iter().flatten();
        folders
            .filter_map(|folder| {
                let folder = folder.ok()?;
                let name = folder.file_name().into_string().ok()?;
                let there = |file| fs::symlink_metadata(folder.path().join(file)).is_ok();
                (!name.starts_with('.') && (there(ENTRY) || there(HARDWARE))).then_some(name)
            })
            .collect()
    }

    /// The same, from what was read.
    fn computers_read(&self) -> BTreeSet<String> {
        let name = |place: &Path| {
            let mut parts = place.strip_prefix(self.root.join(HOSTS)).ok()?.iter();
            Some(parts.next()?.to_str()?.to_owned())
        };
        let files = self.files.iter().filter(|file| file.on_disk.is_some());
        let main = files.filter(|file| {
            file.computer.is_some() && {
                let own = file
                    .path
                    .strip_prefix(HOSTS)
                    .map(|path| path.split('/').count());
                own == Some(3) && (file.path.ends_with(ENTRY) || file.path.ends_with(HARDWARE))
            }
        });
        let left = self.leaving().map(|(_, folder, _)| self.root.join(folder));
        let mut names: BTreeSet<String> = main.filter_map(|file| name(&self.place(file))).collect();
        names.extend(left.filter_map(|folder| name(&folder)));
        names
    }

    /// Reads the profile again if somebody changed it, and puts changes that aren't saved yet together with that.
    fn pick_up_edits(&mut self) -> Result<(), Problem> {
        if !self.changed_by_hand() {
            return Ok(());
        }
        let mut fresh = Profile::load(&self.root, Some(&self.entry)).map_err(first)?;
        let mut clash = None;
        if let Some((_, folder, _)) = self.leaving().next() {
            clash = Some((folder, None));
        }
        for file in self
            .files
            .iter()
            .filter(|file| file.dirty && !is_leaving(file))
        {
            if clash.is_some() {
                break;
            }
            match fresh.files.iter().position(|other| other.path == file.path) {
                Some(i) => {
                    let base = file.on_disk.as_deref().unwrap_or_default();
                    let (text, conflicts) =
                        crate::merge_toml(&file.path, base, fresh.files[i].text(), file.text())?;
                    if let Some(conflict) = conflicts.into_iter().next() {
                        clash = Some((file.path.clone(), Some(conflict.key)));
                    }
                    let text = Text::new(text).map_err(|_| text::stuck())?;
                    fresh.files[i].put(text);
                }
                None if file.on_disk.is_none() => {
                    fresh.add_file(file.clone());
                }
                None => clash = Some((file.path.clone(), None)),
            }
        }
        if let Some((file, key)) = clash {
            // Whoever edits by hand wins, and the next click starts from there.
            *self = Profile::load(&self.root, Some(&self.entry)).map_err(first)?;
            let what = key.map_or_else(String::new, |key| format!("{} in ", shown(&key)));
            return Err(refuse(
                "changed-by-hand",
                format!(
                    "Somebody changed {what}{} at the same moment. That edit stays, and nothing else was saved. Make your change again if you still want it.",
                    shown(&file)
                ),
            ));
        }
        if let Err(problem) = fresh.check() {
            // Each side was fine on its own. The one on the disk stays.
            *self = Profile::load(&self.root, Some(&self.entry)).map_err(first)?;
            return Err(problem);
        }
        *self = fresh;
        Ok(())
    }

    /// Writes everything that isn't saved yet. False if somebody else changed a file in the meantime.
    fn write(&mut self) -> Result<bool, Problem> {
        self.sweep();
        let mut order: Vec<usize> = (0..self.files.len())
            .filter(|i| self.files[*i].dirty && !is_leaving(&self.files[*i]))
            .collect();
        // First the files that only gain something. If the power fails in between, an app is on more computers than it
        // should be, and never gone.
        order.sort_by_key(|i| loses_something(&self.files[*i]));
        // Everything is on the disk under another name before anything is replaced. A full disk changes nothing.
        let mut staged = Vec::new();
        for i in order {
            let file = &self.files[i];
            let error = |e: io::Error| cannot_write(&file.path, &e);
            let temporary = stage(&self.root, &self.place(file), file.text()).map_err(error)?;
            staged.push((file.path.clone(), temporary));
        }
        // This takes notes out of the list, so positions in it don't count any more.
        self.move_folders()?;
        for (name, temporary) in staged {
            let i = self.files.iter().position(|file| file.path == name);
            let i = i.ok_or_else(text::stuck)?;
            let error = |e: io::Error| cannot_write(&self.files[i].path, &e);
            let path = self.target(&self.files[i].path).map_err(error)?;
            let saved = match &self.files[i].on_disk {
                // Looked at again at the last moment, because an editor may have been faster.
                Some(then) => match fs::read(&path) {
                    Ok(now) if now == then.as_bytes() => {
                        temporary.persist(&path).map_err(|e| error(e.error))?;
                        true
                    }
                    _ => false,
                },
                None => match temporary.persist_noclobber(&path) {
                    Ok(_) => true,
                    Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => false,
                    Err(e) => return Err(error(e.error)),
                },
            };
            if !saved {
                return Ok(false);
            }
            if let Some(folder) = path.parent() {
                sync_folder(folder).map_err(error)?;
            }
            self.files[i].saved();
        }
        // Each folder disappears in one step, so that no computer is ever half there.
        loop {
            let next = self.leaving().next();
            let Some((i, folder, _)) = next else {
                return Ok(true);
            };
            self.remove_folder(i, &folder)?;
        }
    }

    /// The file that a path leads to, which is another one if the path is a link. Its folder is created if needed.
    fn target(&self, path: &str) -> io::Result<PathBuf> {
        let path = self.root.join(path);
        let folder = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(folder)?;
        let target = match fs::canonicalize(&path) {
            Ok(target) => target,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
                fs::canonicalize(folder)?.join(path.file_name().unwrap_or_default())
            }
            Err(e) => return Err(e),
        };
        // Loading has checked this, but a link can change at any time.
        if target.starts_with(fs::canonicalize(&self.root)?) {
            Ok(target)
        } else {
            Err(io::Error::other(
                "it is a link that leads outside the profile",
            ))
        }
    }

    /// Gives the folders of renamed computers their new names, each in one step.
    fn move_folders(&mut self) -> Result<(), Problem> {
        loop {
            let moves: Vec<(usize, String, String)> = self
                .leaving()
                .filter_map(|(i, folder, to)| Some((i, folder, format!("{HOSTS}/{}", to?))))
                .collect();
            let Some((_, first, _)) = moves.first() else {
                return Ok(());
            };
            // One new name can be the old name of another, so the order matters.
            let free = moves
                .iter()
                .find(|(_, _, to)| fs::symlink_metadata(self.root.join(to)).is_err());
            let Some((i, folder, to)) = free else {
                // The name of a computer that is gone can be used again.
                let gone = self.leaving().find(|(_, folder, to)| {
                    to.is_none() && moves.iter().any(|(_, _, new)| new == folder)
                });
                if let Some((i, folder, _)) = gone {
                    self.remove_folder(i, &folder)?;
                    continue;
                }
                return Err(refuse(
                    "name-taken",
                    format!(
                        "{first} can't get its new name, because there is another folder with it. Nothing was saved."
                    ),
                ));
            };
            let error = |e: io::Error| cannot_write(folder, &e);
            fs::rename(self.root.join(folder), self.root.join(to)).map_err(error)?;
            sync_folder(&self.root.join(HOSTS)).map_err(error)?;
            self.files.remove(*i);
        }
    }

    /// Removes the folder of a computer that is gone, with everything in it.
    fn remove_folder(&mut self, note: usize, folder: &str) -> Result<(), Problem> {
        let error = |e: io::Error| cannot_write(folder, &e);
        let there = self.root.join(folder);
        if fs::symlink_metadata(&there).is_ok() {
            let away = tempfile::Builder::new()
                .prefix(TEMPORARY)
                .suffix(".tmp")
                .tempdir_in(&self.root)
                .map_err(error)?;
            fs::rename(&there, away.path().join("gone")).map_err(error)?;
            sync_folder(&self.root.join(HOSTS)).map_err(error)?;
            away.close().map_err(error)?;
        }
        self.files.remove(note);
        Ok(())
    }

    /// Removes what an earlier save left behind when the power failed.
    fn sweep(&self) {
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(TEMPORARY) && name.ends_with(".tmp") {
                // If it can't be removed, it is still only a leftover.
                let _ = match entry.file_type() {
                    Ok(kind) if kind.is_dir() => fs::remove_dir_all(entry.path()),
                    _ => fs::remove_file(entry.path()),
                };
            }
        }
    }
}

impl TomlFile {
    /// The text as it is in memory.
    ///
    /// `toml_edit` can't print a document the way it was written, so once a file is edited, its document has no tables
    /// and carries the exact text as what comes behind them. Read again from there, it says the same.
    fn text(&self) -> &str {
        match &self.on_disk {
            Some(text) if !self.dirty => text,
            _ => self.document.trailing().as_str().unwrap_or_default(),
        }
    }

    fn put(&mut self, text: Text) {
        self.dirty = self.on_disk.as_deref() != Some(text.as_str());
        self.document = toml_edit::DocumentMut::new();
        self.document.set_trailing(text.into_string());
    }

    fn saved(&mut self) {
        self.on_disk = Some(self.text().to_owned());
        self.dirty = false;
    }
}

fn first(problems: Problems) -> Problem {
    let first = problems.0.into_iter().next();
    first.unwrap_or_else(text::stuck)
}

/// Whether this is a note about a folder and no file.
fn is_leaving(file: &TomlFile) -> bool {
    file.path.ends_with('/')
}

/// Whether a save takes something out of this file.
fn loses_something(file: &TomlFile) -> bool {
    let Some(before) = &file.on_disk else {
        return false;
    };
    match (Text::new(before.as_str()), Text::new(file.text())) {
        (Ok(before), Ok(after)) => match (before.value(), after.value()) {
            (Ok(before), Ok(after)) => loses(&before, &after),
            _ => true,
        },
        _ => true,
    }
}

fn loses(before: &Json, after: &Json) -> bool {
    match (before, after) {
        (Json::Object(before), Json::Object(after)) => before
            .iter()
            .any(|(key, value)| after.get(key).is_none_or(|after| loses(value, after))),
        (Json::Array(before), Json::Array(after)) => {
            before.iter().any(|item| !after.contains(item))
        }
        _ => false,
    }
}

/// A new file in `folder`, complete and on the disk, that can take the place of `old` in one step.
fn stage(folder: &Path, old: &Path, text: &str) -> io::Result<tempfile::NamedTempFile> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut file = tempfile::Builder::new()
        .prefix(TEMPORARY)
        .suffix(".tmp")
        // Like any other new file: whatever the owner's umask leaves of it.
        .permissions(fs::Permissions::from_mode(0o666))
        .tempfile_in(folder)?;
    file.write_all(text.as_bytes())?;
    if let Ok(old) = fs::metadata(old) {
        file.as_file().set_permissions(old.permissions())?;
    }
    file.as_file().sync_all()?;
    Ok(file)
}

/// A new name in a folder survives a power cut only once the folder is on the disk as well.
fn sync_folder(folder: &Path) -> io::Result<()> {
    fs::File::open(folder)?.sync_all()
}

// Words and paths.

pub(crate) fn refuse(code: &str, message: impl Into<String>) -> Problem {
    Problem {
        code: code.into(),
        file: None,
        line: None,
        message: message.into(),
    }
}

fn cannot_write(what: &str, e: &io::Error) -> Problem {
    let why = match e.kind() {
        io::ErrorKind::PermissionDenied => "you aren't allowed to write there".into(),
        io::ErrorKind::StorageFull => "the disk is full".into(),
        io::ErrorKind::QuotaExceeded => "your share of the disk is full".into(),
        io::ErrorKind::ReadOnlyFilesystem => "the disk is read-only".into(),
        _ => shown(&e.to_string()),
    };
    refuse(
        "cannot-write",
        format!("{} can't be saved: {why}.", shown(what)),
    )
}

pub(crate) fn newer_schema(file: &str, schema: i64, line: Option<usize>) -> Problem {
    Problem {
        code: "newer-schema".into(),
        file: Some(file.into()),
        line,
        message: format!(
            "this profile uses schema {schema}, and this Doma knows schemas up to {SCHEMA}. Nothing was changed. Update Doma to edit it."
        ),
    }
}

pub(crate) fn keys(key: &str) -> Vec<Step> {
    key.split('.').map(Step::from).collect()
}

fn is_hardware(entry: &Entry) -> bool {
    let mut hardware = Schema::current().hardware.iter();
    hardware.any(|other| std::ptr::eq(other, entry))
}

/// The one of the [`TRIED`] sections that a setting is in.
fn tried(entry: &Entry) -> Option<&'static str> {
    let section = entry.key.split('.').next();
    TRIED.into_iter().find(|tried| Some(*tried) == section)
}

fn own_layers(entry: &Entry, names: &[String]) -> Vec<Layer> {
    let names = names.iter().cloned();
    if is_hardware(entry) {
        names.map(Layer::Hardware).collect()
    } else {
        names.map(Layer::Own).collect()
    }
}

/// What single computers have in a list: each item with its identity.
type Lists = BTreeMap<String, Vec<(String, Json)>>;

/// Whether the order of a list says something, such as which server is asked first.
pub(crate) fn is_ordered(entry: &Entry) -> bool {
    matches!(entry.value, Kind::List { ordered: true, .. })
}

/// Whether two items with different values can be the same setting.
pub(crate) fn is_keyed(entry: &Entry) -> bool {
    matches!(
        entry.value,
        Kind::Map { .. }
            | Kind::List {
                identity: Some(_),
                ..
            }
    )
}

pub(crate) fn item_kind(entry: &Entry) -> &Kind {
    match &entry.value {
        Kind::List { of, .. } | Kind::Map { of, .. } => of,
        other => other,
    }
}

/// What makes an item of a list the one it is. The same as when a profile is loaded.
pub(crate) fn identity(entry: &Entry, item: &Json) -> String {
    let named = match &entry.value {
        Kind::List {
            identity: Some(field),
            ..
        } => item.get(field).unwrap_or(item),
        _ => item,
    };
    match named {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// An identity from outside, such as `super+b`.
fn canonical_id(entry: &Entry, id: &str) -> String {
    let format = match &entry.value {
        Kind::Map { keys, .. } => Some(*keys),
        Kind::List { of, identity, .. } => match (&**of, identity) {
            (Kind::Text { format }, _) => Some(*format),
            (Kind::Table { fields, .. }, Some(identity)) => {
                let field = fields.iter().find(|field| field.key == *identity);
                match field.map(|field| &field.value) {
                    Some(Kind::Text { format }) => Some(*format),
                    _ => None,
                }
            }
            _ => None,
        },
        _ => None,
    };
    let canonical = format.and_then(|format| format.check(id).ok());
    canonical.unwrap_or_else(|| id.to_owned())
}

/// Edit the current value under the writer lock. Taking away a map's last
/// item also takes away the empty tables that led to it.
fn change_field(fields: &mut Map<String, Json>, path: &[String], value: Option<&Json>) {
    let Some((key, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        if let Some(value) = value {
            fields.insert(key.clone(), value.clone());
        } else {
            fields.shift_remove(key);
        }
        return;
    }
    let child = fields
        .entry(key.clone())
        .or_insert_with(|| Json::Object(Map::new()));
    if let Some(nested) = child.as_object_mut() {
        change_field(nested, rest, value);
        if nested.is_empty() {
            fields.shift_remove(key);
        }
    }
}

/// The canonical form of a value: texts as the schema writes them, and fields in its order. What has the wrong type is
/// left as it is, because loading the result says more about it.
pub(crate) fn tidy(name: &str, kind: &Kind, value: &Json) -> Result<Json, Problem> {
    Ok(match (kind, value) {
        (Kind::Text { format }, Json::String(text)) => match format.check(text) {
            Ok(text) => text.into(),
            Err(Misfit::Sentence(code, message)) => return Err(refuse(&code, message)),
            Err(Misfit::Expected(code)) => {
                return Err(refuse(
                    code,
                    format!(
                        "{name} has to be {}, not \"{}\".",
                        kind.expected(),
                        shown(text)
                    ),
                ));
            }
        },
        (Kind::List { of, .. }, Json::Array(items)) => {
            let items = items.iter().map(|item| tidy(name, of, item));
            Json::Array(items.collect::<Result<_, _>>()?)
        }
        (Kind::Map { keys, of }, Json::Object(fields)) => {
            let key_kind = Kind::Text { format: *keys };
            let mut out = Map::new();
            for (key, value) in fields {
                let Json::String(key) = tidy(name, &key_kind, &Json::from(key.as_str()))? else {
                    continue;
                };
                out.insert(key, tidy(name, of, value)?);
            }
            out.into()
        }
        (Kind::Table { fields, .. }, Json::Object(given)) => {
            let mut out = Map::new();
            for field in fields {
                if let Some(value) = given.get(&field.key).filter(|value| !value.is_null()) {
                    let whole = format!("{name}.{}", field.key);
                    let old = value.as_str().and_then(|name| renamed(&field.key, name));
                    let value = match old {
                        Some(name) => name.into(),
                        None => tidy(&whole, &field.value, value)?,
                    };
                    out.insert(field.key.clone(), value);
                }
            }
            for (key, value) in given {
                if !out.contains_key(key) && !value.is_null() {
                    out.insert(key.clone(), value.clone());
                }
            }
            out.into()
        }
        _ => value.clone(),
    })
}

/// Files and folders share their rules, but an error about a file shouldn't talk about folders.
fn home_path(path: &str) -> Result<String, Problem> {
    check_folder(path).map_err(|_| {
        refuse(
            "bad-value",
            format!(
                "\"{}\" isn't a path in your home folder. Write it like \"~/test.txt\", without \"..\".",
                shown(path)
            ),
        )
    })
}

fn is_below(path: &str, folder: &str) -> bool {
    // The home folder itself is `~/`.
    path != folder
        && path
            .strip_prefix(folder.trim_end_matches('/'))
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What follows the name of a folder in a path, such as `/a` for something in it and nothing for the folder itself.
fn name_in<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(folder)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Whether everybody who gets the repository can read a file.
fn is_open(rule: &FileRule) -> bool {
    rule.include && !rule.encrypted
}

/// How much others see of a file: nothing, that it is there, or everything.
fn shows(rule: &FileRule) -> u8 {
    u8::from(rule.include) + u8::from(is_open(rule))
}

/// Both switches of a file. What isn't listed is left out.
fn rule_for(rules: &BTreeMap<String, FileRule>, path: &str) -> FileRule {
    file_rule(rules, path).map_or(
        FileRule {
            include: false,
            encrypted: false,
        },
        |(_, rule)| rule,
    )
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A path that a file in `folder` names, relative to the root. What leaves the profile stays as it is, to be refused.
fn join(folder: &str, path: &str) -> String {
    if path.starts_with(['/', '~']) || path.contains("://") {
        return path.to_owned();
    }
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return path.to_owned();
                }
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// The other way round: how a file in `folder` names a path that is relative to the root.
fn localize(folder: &str, path: &str) -> String {
    if path.starts_with(['/', '~']) || path.contains("://") || path.split('/').any(|p| p == "..") {
        return path.to_owned();
    }
    let from: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<&str> = path.split('/').collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..", from.len() - shared);
    up.chain(to[shared..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

fn localized(file: &str, kind: &Kind, value: &Json) -> Json {
    let mut value = value.clone();
    for_assets(kind, &mut value, &|asset| localize(folder_of(file), asset));
    value
}

/// Replaces every path of an asset in a value.
fn for_assets(kind: &Kind, value: &mut Json, new: &dyn Fn(&str) -> String) {
    match (kind, value) {
        (Kind::Text { format }, Json::String(path)) if format.names_file(path) => *path = new(path),
        (Kind::List { of, .. }, Json::Array(items)) => {
            for item in items {
                for_assets(of, item, new);
            }
        }
        (Kind::Map { of, .. }, Json::Object(fields)) => {
            for (_, item) in fields.iter_mut() {
                for_assets(of, item, new);
            }
        }
        (Kind::Table { fields, .. }, Json::Object(values)) => {
            for field in fields {
                if let Some(value) = values.get_mut(&field.key) {
                    for_assets(&field.value, value, new);
                }
            }
        }
        _ => {}
    }
}

/// One TOML file as text. Every edit replaces as few bytes as it can and leaves the rest alone.
///
/// `toml_edit` finds the places but doesn't write the file: what it writes has other line ends, and dotted keys and
/// headers can come out moved or respelled.
pub(crate) mod text {
    use crate::Problem;
    use serde_json::{Map, Value as Json};
    use std::ops::Range;
    use toml_edit::{Document, Item, Key, Table, TomlError, Value};

    /// One step on the way to a value: into a table by key, or into a list by position.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Step {
        Key(String),
        Item(usize),
    }

    impl From<&str> for Step {
        fn from(key: &str) -> Step {
            Step::Key(key.into())
        }
    }

    /// `path` and one more step.
    pub(crate) fn below(path: &[Step], step: impl Into<Step>) -> Vec<Step> {
        let mut path = path.to_vec();
        path.push(step.into());
        path
    }

    /// What an entry has besides its value. It goes along when the entry gets another place.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Along {
        /// The comment behind an entry that has its line for itself.
        Comment(String),
        /// A whole `[[shortcut]]` as it is written, with the comments in it.
        Block { value: Json, text: String },
    }

    /// Always valid TOML: an edit that would break it is refused and changes nothing.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub(crate) struct Text(String);

    type Edits = Vec<(Range<usize>, String)>;

    /// What `set` has to do once it has seen what is there.
    enum Plan {
        Splice(Edits),
        Fields,
        Items,
        Replace,
    }

    impl Text {
        pub fn new(text: impl Into<String>) -> Result<Text, TomlError> {
            let text = text.into();
            Document::parse(text.as_str())?;
            Ok(Text(text))
        }

        pub fn as_str(&self) -> &str {
            &self.0
        }

        pub fn into_string(self) -> String {
            self.0
        }

        /// Whether a comment stands behind the header of a table or below it, before anything else.
        pub fn has_comments(&self, path: &[Step]) -> bool {
            let header = || {
                let document = self.document().ok()?;
                match walk(document.as_table(), path).get(path.len())? {
                    Node::Table(table) => table.span(),
                    _ => None,
                }
            };
            let Some(header) = header() else {
                return false;
            };
            let is_comment = |line: &str| line.trim_start().starts_with('#');
            let mut below = self.0[header.end..].lines();
            below
                .find(|line| !line.trim().is_empty())
                .is_some_and(is_comment)
        }

        /// Everything the file says, without comments and spelling.
        pub fn value(&self) -> Result<Json, Problem> {
            Ok(Node::Table(self.document()?.as_table()).json())
        }

        pub fn get(&self, path: &[Step]) -> Option<Json> {
            let document = self.document().ok()?;
            let nodes = walk(document.as_table(), path);
            (nodes.len() > path.len()).then(|| nodes[path.len()].json())
        }

        /// The items of a list, however it is written. Empty if there is none.
        pub fn list(&self, path: &[Step]) -> Vec<Json> {
            match self.get(path) {
                Some(Json::Array(items)) => items,
                _ => Vec::new(),
            }
        }

        /// Makes the value at `path` say exactly `value`, and touches only what says something else now.
        pub fn set(&mut self, path: &[Step], value: &Json) -> Result<(), Problem> {
            self.checked(
                |json| put(json, path, value),
                |text| text.write(path, value),
            )
        }

        /// The same for an entry that may have been somewhere else before.
        pub fn put(
            &mut self,
            path: &[Step],
            value: &Json,
            along: Option<&Along>,
        ) -> Result<(), Problem> {
            self.checked(
                |json| put(json, path, value),
                |text| {
                    let is_new = text.get(path).is_none();
                    text.write(path, value)?;
                    if is_new {
                        text.add_comment(path, along)
                    } else {
                        Ok(())
                    }
                },
            )
        }

        /// Takes out a value, a whole table or an item of a list. Comments on lines of their own stay.
        pub fn remove(&mut self, path: &[Step]) -> Result<(), Problem> {
            self.checked(|json| take(json, path), |text| text.cut(path))
        }

        /// Makes a list hold exactly these items, in this order. `alike` tells which items are the same setting, and may
        /// then differ in the rest: those are changed where they are. `along` belongs to items that come from another file.
        pub fn sync(
            &mut self,
            list: &[Step],
            target: &[Json],
            alike: &dyn Fn(&Json, &Json) -> bool,
            along: &[(Json, Along)],
        ) -> Result<(), Problem> {
            let whole = Json::Array(target.to_vec());
            self.checked(
                |json| put(json, list, &whole),
                |text| text.write_list(list, target, alike, along),
            )
        }

        /// Puts an item into a list, which is created if there is none. `at` can be the number of items: the end.
        pub fn insert(
            &mut self,
            list: &[Step],
            at: usize,
            item: &Json,
            along: Option<&Along>,
        ) -> Result<(), Problem> {
            let mut items = self.list(list);
            items.insert(at.min(items.len()), item.clone());
            let items = Json::Array(items);
            self.checked(
                |json| put(json, list, &items),
                |text| text.write_item(list, at, item, along),
            )
        }

        /// Gives a key another name and leaves its value, place and quotes alone.
        pub fn rename(&mut self, path: &[Step], name: &str) -> Result<(), Problem> {
            let Some((_, parents)) = path.split_last() else {
                return Err(stuck());
            };
            let Some(value) = self.get(path) else {
                return Ok(());
            };
            self.checked(
                |json| {
                    take(json, path)?;
                    put(json, &below(parents, name), &value)
                },
                |text| text.write_key(path, name),
            )
        }

        /// Makes an edit and reads the result back. If it doesn't say what it should, nothing has happened: a mistake in
        /// the rules below can stop a click, but never damage a file.
        fn checked(
            &mut self,
            expect: impl FnOnce(&mut Json) -> Option<()>,
            edit: impl FnOnce(&mut Text) -> Result<(), Problem>,
        ) -> Result<(), Problem> {
            let mut expected = self.value()?;
            expect(&mut expected).ok_or_else(stuck)?;
            let mut edited = self.clone();
            edit(&mut edited)?;
            if !same(&without_empty(edited.value()?), &without_empty(expected)) {
                return Err(stuck());
            }
            *self = edited;
            Ok(())
        }

        fn write(&mut self, path: &[Step], value: &Json) -> Result<(), Problem> {
            if self.get(path).is_some_and(|old| same(&old, value)) {
                return Ok(());
            }
            let plan = {
                let document = self.document()?;
                let nodes = walk(document.as_table(), path);
                match (nodes[nodes.len() - 1], value) {
                    _ if nodes.len() <= path.len() => {
                        Plan::Splice(self.insertion(&nodes, path, value)?)
                    }
                    (Node::Table(_) | Node::Value(Value::InlineTable(_)), Json::Object(_)) => {
                        Plan::Fields
                    }
                    (Node::Tables(_) | Node::Value(Value::Array(_)), Json::Array(_)) => Plan::Items,
                    (Node::Value(old), _) if !is_dotted(old) => {
                        let span = old.span().ok_or_else(stuck)?;
                        let parent = &nodes[..nodes.len() - 1];
                        let lines = own_lines(parent).then(|| indent(&self.0, span.start));
                        let new = render(value, lines, Some(&self.0[span.clone()]))?;
                        Plan::Splice(vec![(span, new)])
                    }
                    _ => Plan::Replace,
                }
            };
            match (plan, value) {
                (Plan::Splice(edits), _) => self.splice(edits),
                (Plan::Fields, Json::Object(fields)) => {
                    let old = self.get(path);
                    for (key, value) in fields {
                        self.write(&below(path, key.as_str()), value)?;
                    }
                    for key in old
                        .as_ref()
                        .and_then(Json::as_object)
                        .into_iter()
                        .flat_map(Map::keys)
                    {
                        if !fields.contains_key(key) {
                            self.cut(&below(path, key.as_str()))?;
                        }
                    }
                    Ok(())
                }
                (Plan::Items, Json::Array(items)) => self.write_list(path, items, &same, &[]),
                _ => {
                    self.cut(path)?;
                    self.write(path, value)
                }
            }
        }

        fn write_list(
            &mut self,
            list: &[Step],
            target: &[Json],
            alike: &dyn Fn(&Json, &Json) -> bool,
            along: &[(Json, Along)],
        ) -> Result<(), Problem> {
            let current = self.list(list);
            if current.is_empty() && self.get(list).is_none() && target.is_empty() {
                return Ok(());
            }
            let kept = common(&current, target, alike);
            // An item that only gets another place in the list is taken out and put in again.
            let mut moving = Vec::new();
            for i in (0..current.len()).rev() {
                if !kept.iter().any(|(old, _)| *old == i) {
                    let place = below(list, Step::Item(i));
                    moving.extend(self.along(&place).map(|along| (current[i].clone(), along)));
                    self.cut(&place)?;
                }
            }
            moving.extend_from_slice(along);
            for (at, item) in target.iter().enumerate() {
                let along = moving.iter().find(|(old, _)| alike(old, item));
                let along = along.map(|(_, along)| along);
                if kept.iter().any(|(_, new)| *new == at) {
                    let place = below(list, Step::Item(at));
                    self.write(&place, item)?;
                    // It was there twice, and the other one said something about it.
                    self.add_comment(&place, along)?;
                } else {
                    self.write_item(list, at, item, along)?;
                }
            }
            Ok(())
        }

        fn write_item(
            &mut self,
            list: &[Step],
            at: usize,
            item: &Json,
            along: Option<&Along>,
        ) -> Result<(), Problem> {
            enum Found {
                Nothing,
                Block(usize, String),
                Splice(Edits),
            }
            let comment = match along {
                Some(Along::Comment(comment)) => Some(comment.as_str()),
                _ => None,
            };
            let as_it_was = match along {
                Some(Along::Block { value, text }) if same(value, item) => Some(text),
                _ => None,
            };
            let found = {
                let document = self.document()?;
                let nodes = walk(document.as_table(), list);
                match nodes[nodes.len() - 1] {
                    _ if nodes.len() <= list.len() => Found::Nothing,
                    Node::Tables(tables) => {
                        let item = item.as_object().ok_or_else(stuck)?;
                        let block = match as_it_was {
                            Some(text) => text.clone(),
                            None => block(&format!("[[{}]]", header(list)?), item)?,
                        };
                        let place = match at.min(tables.len()).checked_sub(1) {
                            Some(before) => tables
                                .get(before)
                                .and_then(|t| end_of_block(&self.0, t))
                                .ok_or_else(stuck)?,
                            None => {
                                let first =
                                    tables.get(0).and_then(Table::span).ok_or_else(stuck)?;
                                above_comments(&self.0, line_start(&self.0, first.start))
                            }
                        };
                        Found::Block(place, block)
                    }
                    Node::Value(value @ Value::Array(_)) => {
                        let sequence = Sequence::of(&self.0, value).ok_or_else(stuck)?;
                        let new = render(item, None, None)?;
                        let lines = own_lines(&nodes[..nodes.len() - 1]);
                        Found::Splice(sequence.insertion(&self.0, at, &new, comment, lines))
                    }
                    _ => return Err(stuck()),
                }
            };
            match found {
                Found::Splice(edits) => self.splice(edits),
                Found::Block(place, block) => self.add_block(place, &block),
                Found::Nothing => match as_it_was {
                    Some(block) if list.len() == 1 => self.add_block(self.0.len(), block),
                    _ => {
                        self.write(list, &Json::Array(vec![item.clone()]))?;
                        self.add_comment(&below(list, Step::Item(0)), along)
                    }
                },
            }
        }

        /// Puts a comment behind an entry that was just written, if there is room for it.
        fn add_comment(&mut self, path: &[Step], along: Option<&Along>) -> Result<(), Problem> {
            let Some(Along::Comment(comment)) = along else {
                return Ok(());
            };
            let place = {
                let document = self.document()?;
                let nodes = walk(document.as_table(), path);
                match nodes.get(path.len()) {
                    Some(Node::Value(value)) if !is_dotted(value) => value.span().map(|s| s.end),
                    _ => None,
                }
            };
            let Some(end) = place else { return Ok(()) };
            let rest = self.0[end..line_end(&self.0, end)].trim_end();
            if !matches!(rest.trim_start(), "" | ",") {
                return Ok(());
            }
            let end = end + rest.len();
            self.splice(vec![(end..end, format!(" {comment}"))])
        }

        fn cut(&mut self, path: &[Step]) -> Result<(), Problem> {
            loop {
                let edits = {
                    let document = self.document()?;
                    let nodes = walk(document.as_table(), path);
                    if nodes.len() <= path.len() || path.is_empty() {
                        return Ok(());
                    }
                    let text = &self.0;
                    let node = nodes[path.len()];
                    match (nodes[path.len() - 1], &path[path.len() - 1]) {
                        (Node::Value(parent @ Value::Array(_)), Step::Item(i)) => {
                            Sequence::of(text, parent)
                                .ok_or_else(stuck)?
                                .removal(text, *i)
                        }
                        (Node::Value(Value::InlineTable(_)), _) => {
                            // The braces around it. Tables that come from dotted keys have none.
                            let home = (0..path.len())
                                .rev()
                                .find(|i| matches!(nodes[*i], Node::Value(v) if !is_dotted(v)))
                                .ok_or_else(stuck)?;
                            let Node::Value(braces) = nodes[home] else {
                                return Err(stuck());
                            };
                            let sequence = Sequence::of(text, braces).ok_or_else(stuck)?;
                            let first = braces
                                .as_inline_table()
                                .into_iter()
                                .flat_map(|t| t.get_values())
                                .find(|(keys, _)| starts_with(keys, &path[home..]))
                                .and_then(|(_, value)| value.span())
                                .ok_or_else(stuck)?;
                            let i = sequence
                                .items
                                .iter()
                                .position(|item| item.end == first.end)
                                .ok_or_else(stuck)?;
                            sequence.removal(text, i)
                        }
                        (Node::Table(parent), Step::Key(key)) if matches!(node, Node::Value(_)) => {
                            let Node::Value(value) = node else {
                                return Err(stuck());
                            };
                            let key = parent.key(key).and_then(Key::span).ok_or_else(stuck)?;
                            let value = value.span().ok_or_else(stuck)?;
                            vec![(
                                line_start(text, key.start)..line_end(text, value.end),
                                String::new(),
                            )]
                        }
                        _ => {
                            let mut blocks = Vec::new();
                            find_blocks(text, node, &mut blocks);
                            joined(blocks)
                                .into_iter()
                                .map(|block| (without_gap(text, block), String::new()))
                                .collect()
                        }
                    }
                };
                if edits.is_empty() {
                    return Err(stuck());
                }
                self.splice(edits)?;
                // An entry written with dotted keys inside braces goes key by key. A list moves up, so once is enough.
                if matches!(path[path.len() - 1], Step::Item(_)) {
                    return Ok(());
                }
            }
        }

        fn write_key(&mut self, path: &[Step], name: &str) -> Result<(), Problem> {
            let Some((Step::Key(old), parents)) = path.split_last() else {
                return Err(stuck());
            };
            if old == name {
                return Ok(());
            }
            let span = {
                let document = self.document()?;
                let nodes = walk(document.as_table(), path);
                if nodes.len() <= path.len() {
                    return Ok(());
                }
                let key = match nodes[parents.len()] {
                    Node::Table(table) => table.key(old),
                    Node::Value(Value::InlineTable(table)) => table.key(old),
                    _ => None,
                };
                let written_once = match nodes[path.len()] {
                    Node::Value(value) => !is_dotted(value),
                    Node::Table(table) => {
                        !table.is_dotted()
                            && !table.is_implicit()
                            && table.iter().all(|(_, item)| item.is_value())
                    }
                    Node::Tables(tables) => tables.len() == 1,
                };
                key.and_then(Key::span).filter(|_| written_once)
            };
            match span {
                Some(span) => {
                    let literal = self.0[span.clone()].starts_with('\'');
                    let new = match key_text(name) {
                        new if literal && new.starts_with('"') && !name.contains(['\'', '\n']) => {
                            format!("'{name}'")
                        }
                        new => new,
                    };
                    self.splice(vec![(span, new)])
                }
                None => {
                    let value = self.get(path).ok_or_else(stuck)?;
                    self.write(&below(parents, name), &value)?;
                    self.cut(path)
                }
            }
        }

        /// What an entry of a list or table has besides its value.
        pub fn along(&self, path: &[Step]) -> Option<Along> {
            let document = self.document().ok()?;
            let nodes = walk(document.as_table(), path);
            let (parent, node) = (
                nodes.get(path.len().checked_sub(1)?)?,
                nodes.get(path.len())?,
            );
            let after = match (parent, path.last()?, node) {
                (Node::Tables(_), _, Node::Table(table)) => {
                    let mut blocks = Vec::new();
                    find_blocks(&self.0, *node, &mut blocks);
                    let [block] = joined(blocks).try_into().ok()?;
                    // Another table may stand in between, or the last line may have no end.
                    let text = self.0[block].replace("\r\n", "\n");
                    return Some(Along::Block {
                        value: Node::Table(table).json(),
                        text: format!("{}\n", text.trim_end_matches('\n')),
                    });
                }
                (Node::Value(list), Step::Item(i), _) => {
                    let sequence = Sequence::of(&self.0, list)?;
                    let (item, after, ends) = sequence.item(&self.0, *i)?;
                    if !ends || !own_line(&self.0, Some(item)) {
                        return None;
                    }
                    after
                }
                (Node::Table(_), Step::Key(_), Node::Value(value)) if !is_dotted(value) => {
                    value.span()?.end
                }
                _ => return None,
            };
            let rest = self.0[after..line_end(&self.0, after)].trim();
            rest.starts_with('#')
                .then(|| Along::Comment(rest.to_owned()))
        }

        /// Where the value at `path` begins, counted in lines from 1.
        pub fn line(&self, path: &[Step]) -> Option<usize> {
            let document = self.document().ok()?;
            let nodes = walk(document.as_table(), path);
            let span = match nodes.get(path.len())? {
                Node::Table(table) => table.span(),
                Node::Tables(tables) => tables.get(0).and_then(Table::span),
                Node::Value(value) => value.span(),
            }?;
            Some(self.0[..span.start].matches('\n').count() + 1)
        }

        fn document(&self) -> Result<Document<&str>, Problem> {
            Document::parse(self.0.as_str()).map_err(|_| stuck())
        }

        fn splice(&mut self, mut edits: Edits) -> Result<(), Problem> {
            edits.sort_by_key(|(range, _)| (range.start, range.end));
            let newline = newline(&self.0);
            let mut out = String::with_capacity(self.0.len() + 64);
            let mut at = 0;
            for (range, new) in edits {
                out.push_str(self.0.get(at..range.start.max(at)).ok_or_else(stuck)?);
                out.push_str(&new.replace('\n', newline));
                at = at.max(range.end);
            }
            out.push_str(self.0.get(at..).ok_or_else(stuck)?);
            Document::parse(out.as_str()).map_err(|_| stuck())?;
            self.0 = out;
            Ok(())
        }

        /// Whole lines, at the start of a line or at the end of the file.
        fn new_lines(&self, at: usize, lines: String) -> Edits {
            let unfinished = at > start(&self.0) && !self.0[..at].ends_with('\n');
            let lines = if unfinished {
                format!("\n{lines}")
            } else {
                lines
            };
            vec![(at..at, lines)]
        }

        /// A table with its header, with a blank line on either side.
        fn block_edits(&self, at: usize, block: &str) -> Edits {
            let before = if is_blank_above(&self.0, at) {
                ""
            } else {
                "\n"
            };
            let after = if is_blank_below(&self.0, at) {
                ""
            } else {
                "\n"
            };
            self.new_lines(at, format!("{before}{block}{after}"))
        }

        fn add_block(&mut self, at: usize, block: &str) -> Result<(), Problem> {
            let edits = self.block_edits(at, block);
            self.splice(edits)
        }

        /// How to write a value that isn't there yet. `nodes` is as much of the path as exists.
        fn insertion(&self, nodes: &[Node], path: &[Step], value: &Json) -> Result<Edits, Problem> {
            let depth = nodes.len() - 1;
            let mut keys = Vec::new();
            for step in &path[depth..] {
                let Step::Key(key) = step else {
                    return Err(stuck());
                };
                keys.push(key.as_str());
            }
            // The first missing key gets a line. What is below it goes into braces.
            let mut value = value.clone();
            for key in keys.drain(1..).rev() {
                value = Json::Object(Map::from_iter([(key.to_owned(), value)]));
            }
            let key = keys[0];
            let text = &self.0;
            match nodes[depth] {
                Node::Table(table) => {
                    if depth == 0
                        && let Some(blocks) = sections(key, &value)?
                    {
                        return Ok(self.block_edits(text.len(), &blocks));
                    }
                    if table.is_implicit() && !table.is_dotted() && depth > 0 {
                        // Only tables inside it have a header so far.
                        let fields = Map::from_iter([(key.to_owned(), value)]);
                        let block = block(&format!("[{}]", header(&path[..depth])?), &fields)?;
                        return Ok(self.block_edits(text.len(), &block));
                    }
                    // Dotted keys stand under the closest header above them.
                    let home = (0..=depth)
                        .rev()
                        .find(|i| matches!(nodes[*i], Node::Table(t) if !t.is_dotted()))
                        .ok_or_else(stuck)?;
                    let Node::Table(under) = nodes[home] else {
                        return Err(stuck());
                    };
                    let mut name = String::new();
                    for step in &path[home..depth] {
                        if let Step::Key(key) = step {
                            name.push_str(&key_text(key));
                            name.push('.');
                        }
                    }
                    name.push_str(&key_text(key));
                    let last = pairs(table).pop().or_else(|| pairs(under).pop());
                    let (at, indent) = match (last, under.span()) {
                        (Some(pair), _) => {
                            (line_end(text, pair.value.end), indent(text, pair.key.start))
                        }
                        (None, Some(header)) if home > 0 => {
                            (line_end(text, header.end), indent(text, header.start))
                        }
                        _ => {
                            // A file that begins with a table. A comment at the top is about the file, so it stays there.
                            let mut at = start(text);
                            while at < text.len() && is_comment_line(text, at) {
                                at = line_end(text, at);
                            }
                            let gap = if is_blank_below(text, at) { "" } else { "\n" };
                            let value = render(&value, Some(""), None)?;
                            return Ok(self.new_lines(at, format!("{name} = {value}\n{gap}")));
                        }
                    };
                    let value = render(&value, Some(indent), None)?;
                    Ok(self.new_lines(at, format!("{indent}{name} = {value}\n")))
                }
                Node::Value(Value::InlineTable(_)) => {
                    let home = (0..=depth)
                        .rev()
                        .find(|i| matches!(nodes[*i], Node::Value(v) if !is_dotted(v)))
                        .ok_or_else(stuck)?;
                    let Node::Value(braces) = nodes[home] else {
                        return Err(stuck());
                    };
                    let mut name = String::new();
                    for step in &path[home..depth] {
                        if let Step::Key(key) = step {
                            name.push_str(&key_text(key));
                            name.push('.');
                        }
                    }
                    name.push_str(&key_text(key));
                    let sequence = Sequence::of(text, braces).ok_or_else(stuck)?;
                    let new = format!("{name} = {}", render(&value, None, None)?);
                    Ok(sequence.insertion(text, sequence.items.len(), &new, None, false))
                }
                _ => Err(stuck()),
            }
        }
    }

    /// `value` at `path`, with the tables on the way.
    fn put(json: &mut Json, path: &[Step], value: &Json) -> Option<()> {
        let mut at = json;
        for step in path {
            at = match step {
                Step::Key(key) => at
                    .as_object_mut()?
                    .entry(key.as_str())
                    .or_insert_with(|| Json::Object(Map::new())),
                Step::Item(i) => at.as_array_mut()?.get_mut(*i)?,
            };
        }
        *at = value.clone();
        Some(())
    }

    fn take(json: &mut Json, path: &[Step]) -> Option<()> {
        let (last, parents) = path.split_last()?;
        let mut at = json;
        for step in parents {
            let next = match step {
                Step::Key(key) => at.get_mut(key.as_str()),
                Step::Item(i) => at.get_mut(*i),
            };
            at = match next {
                Some(next) => next,
                None => return Some(()),
            };
        }
        match (last, at) {
            (Step::Key(key), Json::Object(fields)) => {
                fields.shift_remove(key.as_str());
            }
            (Step::Item(i), Json::Array(items)) if *i < items.len() => {
                items.remove(*i);
            }
            _ => {}
        }
        Some(())
    }

    /// An empty list or table says nothing, so it is the same as none.
    pub(crate) fn without_empty(json: Json) -> Json {
        let says_something = |json: &Json| match json {
            Json::Array(items) => !items.is_empty(),
            Json::Object(fields) => !fields.is_empty(),
            _ => true,
        };
        match json {
            Json::Object(fields) => fields
                .into_iter()
                .map(|(key, value)| (key, without_empty(value)))
                .filter(|(_, value)| says_something(value))
                .collect(),
            other => other,
        }
    }

    /// Something in a document, however it is written.
    #[derive(Clone, Copy)]
    enum Node<'a> {
        Table(&'a Table),
        /// `[[shortcut]]`
        Tables(&'a toml_edit::ArrayOfTables),
        Value(&'a Value),
    }

    impl<'a> Node<'a> {
        fn child(self, step: &Step) -> Option<Node<'a>> {
            match (self, step) {
                (Node::Table(table), Step::Key(key)) => table.get(key).and_then(Node::of),
                (Node::Value(Value::InlineTable(table)), Step::Key(key)) => {
                    table.get(key).map(Node::Value)
                }
                (Node::Tables(tables), Step::Item(i)) => tables.get(*i).map(Node::Table),
                (Node::Value(Value::Array(array)), Step::Item(i)) => array.get(*i).map(Node::Value),
                _ => None,
            }
        }

        fn of(item: &'a Item) -> Option<Node<'a>> {
            match item {
                Item::None => None,
                Item::Value(value) => Some(Node::Value(value)),
                Item::Table(table) => Some(Node::Table(table)),
                Item::ArrayOfTables(tables) => Some(Node::Tables(tables)),
            }
        }

        fn json(self) -> Json {
            match self {
                Node::Table(table) => table
                    .iter()
                    .filter_map(|(key, item)| Some((key.to_owned(), Node::of(item)?.json())))
                    .collect(),
                Node::Tables(tables) => tables.iter().map(|t| Node::Table(t).json()).collect(),
                Node::Value(value) => match value {
                    Value::String(s) => Json::String(s.value().clone()),
                    Value::Integer(i) => Json::from(*i.value()),
                    // JSON has no word for infinity. No setting has a use for it either.
                    Value::Float(f) => serde_json::Number::from_f64(*f.value())
                        .map_or_else(|| Json::String(f.value().to_string()), Json::Number),
                    Value::Boolean(b) => Json::Bool(*b.value()),
                    Value::Datetime(d) => Json::String(d.value().to_string()),
                    Value::Array(array) => array.iter().map(|v| Node::Value(v).json()).collect(),
                    Value::InlineTable(table) => table
                        .iter()
                        .map(|(key, value)| (key.to_owned(), Node::Value(value).json()))
                        .collect(),
                },
            }
        }
    }

    /// The nodes on a path, from the top of the file to the last one that exists.
    fn walk<'a>(root: &'a Table, path: &[Step]) -> Vec<Node<'a>> {
        let mut nodes = vec![Node::Table(root)];
        for step in path {
            match nodes[nodes.len() - 1].child(step) {
                Some(node) => nodes.push(node),
                None => break,
            }
        }
        nodes
    }

    /// `1` and `1.0` say the same.
    pub(crate) fn same(a: &Json, b: &Json) -> bool {
        match (a, b) {
            (Json::Number(a), Json::Number(b)) => a == b || a.as_f64() == b.as_f64(),
            (Json::Array(a), Json::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
            }
            (Json::Object(a), Json::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
            }
            _ => a == b,
        }
    }

    /// A longest common subsequence, as pairs of positions.
    pub(crate) fn common<T>(
        a: &[T],
        b: &[T],
        alike: &dyn Fn(&T, &T) -> bool,
    ) -> Vec<(usize, usize)> {
        /// Beyond this, only equal beginnings and ends are found. The table would take too much memory.
        const MOST: usize = 16_000_000;
        let first = a.iter().zip(b).take_while(|(a, b)| alike(a, b)).count();
        let last = a[first..]
            .iter()
            .rev()
            .zip(b[first..].iter().rev())
            .take_while(|(a, b)| alike(a, b))
            .count();
        let mut pairs: Vec<(usize, usize)> = (0..first).map(|i| (i, i)).collect();
        let (rows, columns) = (a.len() - first - last, b.len() - first - last);
        if rows > 0 && columns > 0 && rows.saturating_mul(columns) <= MOST {
            // `length[i][j]` is the longest common subsequence of what follows `i` and `j`.
            let width = columns + 1;
            let mut length = vec![0u32; (rows + 1) * width];
            for i in (0..rows).rev() {
                for j in (0..columns).rev() {
                    length[i * width + j] = if alike(&a[first + i], &b[first + j]) {
                        length[(i + 1) * width + j + 1] + 1
                    } else {
                        length[(i + 1) * width + j].max(length[i * width + j + 1])
                    };
                }
            }
            let (mut i, mut j) = (0, 0);
            while i < rows && j < columns {
                if alike(&a[first + i], &b[first + j]) {
                    pairs.push((first + i, first + j));
                    (i, j) = (i + 1, j + 1);
                } else if length[(i + 1) * width + j] >= length[i * width + j + 1] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
        }
        pairs.extend((0..last).rev().map(|i| (a.len() - 1 - i, b.len() - 1 - i)));
        pairs
    }

    /// A byte order mark isn't part of the first line.
    fn start(text: &str) -> usize {
        if text.starts_with('\u{feff}') { 3 } else { 0 }
    }

    /// The line end that new lines get: the one of the first line.
    pub(crate) fn newline(text: &str) -> &'static str {
        match text.find('\n') {
            Some(end) if text[..end].ends_with('\r') => "\r\n",
            _ => "\n",
        }
    }

    fn line_start(text: &str, at: usize) -> usize {
        text[..at].rfind('\n').map_or(start(text), |i| i + 1)
    }

    /// Behind the line break, or the end of the file.
    fn line_end(text: &str, at: usize) -> usize {
        text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
    }

    fn indent(text: &str, at: usize) -> &str {
        let line = &text[line_start(text, at)..at];
        &line[..line.len() - line.trim_start().len()]
    }

    /// Whether only spaces stand before it on its line.
    fn own_line(text: &str, span: Option<Range<usize>>) -> bool {
        span.is_some_and(|s| text[line_start(text, s.start)..s.start].trim().is_empty())
    }

    /// `at` is the start of a line. The top of the file counts as blank.
    fn is_blank_above(text: &str, at: usize) -> bool {
        let above = &text[start(text)..at];
        above.is_empty()
            || above
                .strip_suffix('\n')
                .is_some_and(|above| above.rsplit('\n').next().unwrap_or("").trim().is_empty())
    }

    /// The end of the file counts as blank.
    fn is_blank_below(text: &str, at: usize) -> bool {
        text[at..line_end(text, at)].trim().is_empty()
    }

    fn is_comment_line(text: &str, at: usize) -> bool {
        text[at..line_end(text, at)].trim_start().starts_with('#')
    }

    /// The first of the comment lines that stand directly above a line.
    fn above_comments(text: &str, mut at: usize) -> usize {
        while at > start(text) {
            let above = line_start(text, at - 1);
            if !is_comment_line(text, above) {
                break;
            }
            at = above;
        }
        at
    }

    struct Pair {
        /// The last part of a dotted key.
        key: Range<usize>,
        value: Range<usize>,
    }

    /// Every `key = value` under this table's own header, dotted ones included, from top to bottom.
    fn pairs(table: &Table) -> Vec<Pair> {
        let mut pairs: Vec<Pair> = table
            .get_values()
            .into_iter()
            .filter_map(|(keys, value)| {
                Some(Pair {
                    key: keys.last()?.span()?,
                    value: value.span()?,
                })
            })
            .collect();
        pairs.sort_by_key(|pair| pair.key.start);
        pairs
    }

    /// The lines of a table and the tables in it: each header with everything down to its last value.
    fn find_blocks(text: &str, node: Node, out: &mut Vec<Range<usize>>) {
        match node {
            Node::Value(_) => {}
            Node::Tables(tables) => {
                for table in tables {
                    find_blocks(text, Node::Table(table), out);
                }
            }
            Node::Table(table) => {
                let lines = pairs(table)
                    .into_iter()
                    .map(|p| line_start(text, p.key.start)..line_end(text, p.value.end));
                match table.span() {
                    Some(header) if !table.is_dotted() && !table.is_implicit() => {
                        let end = lines.fold(line_end(text, header.end), |_, line| line.end);
                        out.push(line_start(text, header.start)..end);
                    }
                    _ => out.extend(lines),
                }
                for (_, item) in table {
                    if let Some(child) = Node::of(item) {
                        find_blocks(text, child, out);
                    }
                }
            }
        }
    }

    /// Blocks that touch become one.
    fn joined(mut blocks: Vec<Range<usize>>) -> Vec<Range<usize>> {
        blocks.sort_by_key(|block| block.start);
        let mut joined: Vec<Range<usize>> = Vec::new();
        for block in blocks {
            match joined.last_mut() {
                Some(last) if block.start <= last.end => last.end = last.end.max(block.end),
                _ => joined.push(block),
            }
        }
        joined
    }

    /// The end of the last line that says something in this table. What comes after it, comments too, belongs to what
    /// follows.
    fn end_of_block(text: &str, table: &Table) -> Option<usize> {
        let mut blocks = Vec::new();
        find_blocks(text, Node::Table(table), &mut blocks);
        blocks.iter().map(|block| block.end).max()
    }

    /// A block that goes away takes the blank lines above it along, or at the top of the file those below. If something
    /// follows directly, they stay, because they now keep that apart.
    fn without_gap(text: &str, block: Range<usize>) -> Range<usize> {
        let Range { mut start, mut end } = block;
        if !is_blank_below(text, end) {
            return start..end;
        }
        while start > self::start(text) && is_blank_above(text, start) {
            start = line_start(text, start - 1);
        }
        if start == self::start(text) {
            while end < text.len() && is_blank_below(text, end) {
                end = line_end(text, end);
            }
        }
        start..end
    }

    /// Whether everything around a value is a table with lines of its own, so that a list can have several.
    fn own_lines(parents: &[Node]) -> bool {
        parents.iter().all(|node| matches!(node, Node::Table(_)))
    }

    /// Tables that toml_edit makes up for `a.b = 1` have no braces.
    fn is_dotted(value: &Value) -> bool {
        value
            .as_inline_table()
            .is_some_and(|table| table.is_dotted())
    }

    fn starts_with(keys: &[&Key], path: &[Step]) -> bool {
        keys.len() >= path.len()
            && keys
                .iter()
                .zip(path)
                .all(|(key, step)| matches!(step, Step::Key(name) if name == key.get()))
    }

    /// The items between two brackets or braces.
    struct Sequence {
        /// Behind the opening bracket.
        open: usize,
        /// At the closing bracket.
        close: usize,
        items: Vec<Range<usize>>,
        braces: bool,
    }

    impl Sequence {
        fn of(text: &str, value: &Value) -> Option<Sequence> {
            let span = value.span()?;
            let (open, close) = (span.start + 1, span.end - 1);
            let mut items: Vec<Range<usize>> = match value {
                Value::Array(array) => array.iter().filter_map(Value::span).collect(),
                Value::InlineTable(table) => {
                    let values = table.get_values();
                    values.iter().filter_map(|(_, v)| v.span()).collect()
                }
                _ => return None,
            };
            let braces = matches!(value, Value::InlineTable(_));
            if braces {
                // An item begins with its key, wherever that is written.
                items.sort_by_key(|item| item.end);
                let mut at = open;
                for item in &mut items {
                    item.start = skip_blank(text, at, item.start);
                    at = gap(text, item.end, close).comma.map_or(item.end, |c| c + 1);
                }
            }
            Some(Sequence {
                open,
                close,
                items,
                braces,
            })
        }

        /// An item, the place behind it and its comma, and whether nothing else follows on that line.
        fn item(&self, text: &str, i: usize) -> Option<(Range<usize>, usize, bool)> {
            let item = self.items.get(i)?.clone();
            let next = self.items.get(i + 1).map_or(self.close, |next| next.start);
            let comma = gap(text, item.end, next).comma;
            let after = comma.map_or(item.end, |comma| comma + 1);
            let ends = !text[item.end..after].contains('\n') && text[after..next].contains('\n');
            Some((item, after, ends))
        }

        fn insertion(
            &self,
            text: &str,
            at: usize,
            new: &str,
            comment: Option<&str>,
            lines: bool,
        ) -> Edits {
            let note = comment.map(|c| format!(" {c}")).unwrap_or_default();
            let inside = &text[self.open..self.close];
            if self.items.is_empty() {
                return if inside.contains('\n') {
                    // Perhaps with comments, so the last line is the one to put it above.
                    let line = line_start(text, self.close);
                    let indent = inside
                        .lines()
                        .rfind(|line| line.trim_start().starts_with('#') && !line.starts_with('#'))
                        .map_or_else(
                            || format!("{}  ", indent(text, self.close)),
                            |line| line[..line.len() - line.trim_start().len()].to_owned(),
                        );
                    vec![(line..line, format!("{indent}{new},{note}\n"))]
                } else if lines && !self.braces {
                    let indent = indent(text, self.open);
                    let new = format!("\n{indent}  {new},{note}\n{indent}");
                    vec![(self.open..self.close, new)]
                } else if self.braces {
                    vec![(self.open..self.close, format!(" {new} "))]
                } else {
                    vec![(self.open..self.close, new.to_owned())]
                };
            }
            let at = at.min(self.items.len());
            if lines && !self.braces && !inside.contains('\n') {
                // A list on one line becomes one entry per line. There is no room for comments in it.
                let indent = indent(text, self.open);
                let mut entries: Vec<String> = self
                    .items
                    .iter()
                    .map(|i| format!("{},", &text[i.clone()]))
                    .collect();
                entries.insert(at, format!("{new},{note}"));
                let mut all = String::from("\n");
                for entry in entries {
                    all.push_str(&format!("{indent}  {entry}\n"));
                }
                all.push_str(indent);
                return vec![(self.open..self.close, all)];
            }
            let before = at.checked_sub(1).and_then(|i| self.item(text, i));
            let Some((item, after, ends)) = before else {
                let first = &self.items[0];
                return if own_line(text, Some(first.clone())) {
                    let line = line_end(text, self.open);
                    let indent = indent(text, first.start);
                    vec![(line..line, format!("{indent}{new},{note}\n"))]
                } else {
                    vec![(first.start..first.start, format!("{new}, "))]
                };
            };
            let has_comma = after > item.end;
            let missing = if has_comma { "" } else { "," };
            let same_line = !text[item.end..after].contains('\n');
            // Not on the line of the opening bracket, so its indentation is the one of the list.
            let indented = line_start(text, item.start) > self.open;
            if ends && indented {
                let indent = indent(text, item.start);
                let line = line_end(text, after);
                return vec![
                    (item.end..item.end, missing.to_owned()),
                    (line..line, format!("{indent}{new},{note}\n")),
                ];
            }
            if at == self.items.len() && same_line && indented && !self.braces {
                // The closing bracket is behind the last item, and gets a line of its own.
                let (inner, outer) = (indent(text, item.start), indent(text, self.open));
                let lines = format!("{missing}\n{inner}{new},{note}\n{outer}");
                return vec![(after..self.close, lines)];
            }
            if has_comma {
                vec![(after..after, format!(" {new},"))]
            } else {
                vec![(item.end..item.end, format!(", {new}"))]
            }
        }

        fn removal(&self, text: &str, i: usize) -> Edits {
            let Some((item, after, ends)) = self.item(text, i) else {
                return Vec::new();
            };
            if ends && own_line(text, Some(item.clone())) {
                let line = line_start(text, item.start)..line_end(text, after);
                return vec![(line, String::new())];
            }
            let plain = |range: Range<usize>| !text[range].contains(['\n', '#']);
            let next = self.items.get(i + 1).map(|next| next.start);
            let last = i.checked_sub(1).map(|i| self.items[i].end);
            let range = if let Some(next) = next
                && plain(item.end..next)
            {
                item.start..next
            } else if after > item.end {
                let from = last.and_then(|last| gap(text, last, item.start).comma);
                match from {
                    Some(comma) if plain(comma + 1..item.start) => comma + 1..after,
                    _ => item.start..after,
                }
            } else {
                match last {
                    Some(last) if plain(last..item.start) => last..item.end,
                    _ => item.start..item.end,
                }
            };
            let left = [self.open..range.start, range.end..self.close];
            if left
                .iter()
                .all(|r| text[r.clone()].trim().is_empty() && plain(r.clone()))
            {
                return vec![(self.open..self.close, String::new())];
            }
            vec![(range, String::new())]
        }
    }

    struct Gap {
        comma: Option<usize>,
    }

    /// Looks for the comma between an item and the next one, past spaces, line breaks and comments.
    fn gap(text: &str, from: usize, to: usize) -> Gap {
        let at = skip_blank(text, from, to);
        Gap {
            comma: (at < to && text.as_bytes()[at] == b',').then_some(at),
        }
    }

    /// The first place from `from` on that isn't a space, a line break or a comment.
    fn skip_blank(text: &str, from: usize, to: usize) -> usize {
        let mut at = from;
        while at < to {
            match text.as_bytes()[at] {
                b'#' => at = line_end(text, at),
                b' ' | b'\t' | b'\r' | b'\n' => at += 1,
                _ => break,
            }
        }
        at.min(to)
    }

    /// `[night-light]` or one `[[shortcut]]` for each item, if the value is made of tables.
    fn sections(key: &str, value: &Json) -> Result<Option<String>, Problem> {
        match value {
            Json::Object(fields) => Ok(Some(block(&format!("[{}]", key_text(key)), fields)?)),
            Json::Array(items) if !items.is_empty() && items.iter().all(Json::is_object) => {
                let mut blocks = Vec::new();
                for fields in items.iter().filter_map(Json::as_object) {
                    blocks.push(block(&format!("[[{}]]", key_text(key)), fields)?);
                }
                Ok(Some(blocks.join("\n")))
            }
            _ => Ok(None),
        }
    }

    fn block(header: &str, fields: &Map<String, Json>) -> Result<String, Problem> {
        let mut block = format!("{header}\n");
        for (key, value) in fields {
            let value = render(value, Some(""), None)?;
            block.push_str(&format!("{} = {value}\n", key_text(key)));
        }
        Ok(block)
    }

    /// The dotted name of a table. Only the last item of a list can be named this way, so paths into lists are refused.
    fn header(path: &[Step]) -> Result<String, Problem> {
        let mut keys = Vec::new();
        for step in path {
            match step {
                Step::Key(key) => keys.push(key_text(key)),
                Step::Item(_) => return Err(stuck()),
            }
        }
        Ok(keys.join("."))
    }

    pub(crate) fn key_text(key: &str) -> String {
        let bare = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !key.is_empty() && key.chars().all(bare) {
            key.to_owned()
        } else {
            quote(key)
        }
    }

    /// Always on one line.
    fn quote(text: &str) -> String {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// Writes a value. `lines` is the indentation of the line it begins on: lists then get one line per entry.
    /// `old` is what it replaces, for its quotes.
    fn render(value: &Json, lines: Option<&str>, old: Option<&str>) -> Result<String, Problem> {
        Ok(match value {
            Json::Null => {
                return Err(Problem {
                    code: "bad-value".into(),
                    file: None,
                    line: None,
                    message: "null isn't a value for a setting. Take the setting out instead"
                        .into(),
                });
            }
            Json::Bool(b) => b.to_string(),
            Json::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(i), _) => i.to_string(),
                (None, Some(f)) if n.is_f64() => toml_edit::value(f).to_string().trim().to_owned(),
                _ => {
                    return Err(Problem {
                        code: "bad-value".into(),
                        file: None,
                        line: None,
                        message: format!("{n} is too large for a setting"),
                    });
                }
            },
            Json::String(text) => {
                let literal =
                    old.is_some_and(|old| old.starts_with('\'') && !old.starts_with("'''"));
                if literal && !text.contains('\'') && !text.contains(|c: char| c.is_control()) {
                    format!("'{text}'")
                } else {
                    quote(text)
                }
            }
            Json::Array(items) => {
                let items: Vec<String> = items
                    .iter()
                    .map(|item| render(item, None, None))
                    .collect::<Result<_, _>>()?;
                match lines {
                    Some(indent) if !items.is_empty() => {
                        let mut out = String::from("[\n");
                        for item in items {
                            out.push_str(&format!("{indent}  {item},\n"));
                        }
                        out.push_str(indent);
                        out.push(']');
                        out
                    }
                    _ => format!("[{}]", items.join(", ")),
                }
            }
            Json::Object(fields) if fields.is_empty() => "{}".into(),
            Json::Object(fields) => {
                let mut out = Vec::new();
                for (key, value) in fields {
                    out.push(format!(
                        "{} = {}",
                        key_text(key),
                        render(value, None, None)?
                    ));
                }
                format!("{{ {} }}", out.join(", "))
            }
        })
    }

    /// The file is written in a way that this edit can't deal with. Better no change than a wrong one.
    pub(crate) fn stuck() -> Problem {
        Problem {
            code: "edit-failed".into(),
            file: None,
            line: None,
            message: "Doma can't make this change without rewriting other parts of the file, so nothing was changed. \
                      Please make it by hand"
                .into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::text::{Along, Step, Text, below, same, without_empty};
    use super::*;
    use serde_json::json;

    fn path(key: &str) -> Vec<Step> {
        key.split('/').map(Step::from).collect()
    }

    #[track_caller]
    fn edited(before: &str, edit: impl FnOnce(&mut Text) -> Result<(), Problem>) -> String {
        let mut text = Text::new(before).unwrap();
        edit(&mut text).unwrap();
        text.into_string()
    }

    #[track_caller]
    fn added(before: &str, list: &str, item: Json) -> String {
        edited(before, |text| {
            text.insert(&path(list), usize::MAX, &item, None)
        })
    }

    #[track_caller]
    fn removed(before: &str, list: &str, i: usize) -> String {
        edited(before, |text| {
            text.remove(&below(&path(list), Step::Item(i)))
        })
    }

    #[test]
    fn an_app_is_one_line() {
        let before = "[software]\napps = [\n  \"firefox\",  # work\n]\n";
        let after = "[software]\napps = [\n  \"firefox\",  # work\n  \"blender\",\n]\n";
        assert_eq!(added(before, "software/apps", json!("blender")), after);
        assert_eq!(removed(after, "software/apps", 1), before);
    }

    #[test]
    fn a_missing_last_comma_is_added_before_the_comment() {
        assert_eq!(
            added(
                "apps = [\n  \"firefox\"  # work\n]\n",
                "apps",
                json!("blender")
            ),
            "apps = [\n  \"firefox\",  # work\n  \"blender\",\n]\n"
        );
    }

    #[test]
    fn a_comment_goes_where_its_item_goes() {
        let sync = |before: &str, target: Json, along: &[(Json, Along)]| {
            let target = target.as_array().unwrap().clone();
            edited(before, |text| {
                text.sync(&path("dns"), &target, &same, along)
            })
        };
        let before = "dns = [\n  \"a\", # fast\n  # home\n  \"b\",\n  \"c\", # far\n]\n";
        assert_eq!(
            sync(before, json!(["b", "c", "a"]), &[]),
            "dns = [\n  # home\n  \"b\",\n  \"c\", # far\n  \"a\", # fast\n]\n"
        );
        assert_eq!(
            sync(before, json!(["c", "a", "b"]), &[]),
            "dns = [\n  \"c\", # far\n  \"a\", # fast\n  # home\n  \"b\",\n]\n"
        );
        // One that comes from another file.
        let note = [(json!("d"), Along::Comment("# new".into()))];
        assert_eq!(
            sync("dns = []\n", json!(["d"]), &note),
            "dns = [\n  \"d\", # new\n]\n"
        );
        assert_eq!(
            sync("", json!(["d"]), &note),
            "dns = [\n  \"d\", # new\n]\n"
        );
        // One that was there twice.
        assert_eq!(
            sync(
                "dns = [\n  \"a\", # fast\n  \"b\",\n  \"a\",\n]\n",
                json!(["b", "a"]),
                &[]
            ),
            "dns = [\n  \"b\",\n  \"a\", # fast\n]\n"
        );
    }

    #[test]
    fn a_table_goes_with_everything_in_it() {
        let one = "[[startup]]\nrun = 'a' # first\n";
        let two = "[[startup]]\n# why\nrun = \"b\"\n";
        let target = [json!({"run": "b"}), json!({"run": "a"})];
        for end in ["\n", "\r\n"] {
            let before = format!("x = 1\n\n{one}\n{two}").replace('\n', end);
            let after = edited(&before, |text| {
                text.sync(&path("startup"), &target, &same, &[])
            });
            assert_eq!(after, format!("x = 1\n\n{two}\n{one}").replace('\n', end));
        }
        // Into a file that has none yet, and only as long as it still says the same.
        let text = Text::new(one).unwrap();
        let along = text.along(&below(&path("startup"), Step::Item(0)));
        for (item, wanted) in [
            (json!({"run": "a"}), format!("x = 1\n\n{one}")),
            (
                json!({"run": "c"}),
                "x = 1\n\n[[startup]]\nrun = \"c\"\n".into(),
            ),
        ] {
            let after = edited("x = 1\n", |text| {
                text.insert(&path("startup"), 0, &item, along.as_ref())
            });
            assert_eq!(after, wanted);
        }
    }

    #[test]
    fn a_comment_goes_only_where_there_is_room() {
        let note = Along::Comment("# c".into());
        let value = json!({"include": true});
        let put = |before: &str| {
            edited(before, |text| {
                text.put(&[path("files"), path("~")].concat(), &value, Some(&note))
            })
        };
        assert_eq!(put(""), "[files]\n\"~\" = { include = true } # c\n");
        assert_eq!(
            put("[files]\na = { include = false } # d\n"),
            "[files]\na = { include = false } # d\n\"~\" = { include = true } # c\n"
        );
        assert_eq!(
            put("files = { a = { include = false } }\n"),
            "files = { a = { include = false }, \"~\" = { include = true } }\n"
        );
    }

    #[test]
    fn a_list_on_one_line_gets_one_entry_per_line() {
        assert_eq!(
            added(
                "apps = [\"firefox\"]  # browsers\n",
                "apps",
                json!("blender")
            ),
            "apps = [\n  \"firefox\",\n  \"blender\",\n]  # browsers\n"
        );
        assert_eq!(
            added("  apps = [ 'a', \"b\", ]\n", "apps", json!("c")),
            "  apps = [\n    'a',\n    \"b\",\n    \"c\",\n  ]\n"
        );
    }

    #[test]
    fn empty_lists() {
        for empty in ["[]", "[ ]", "[\n]"] {
            assert_eq!(
                added(
                    &format!("apps = {empty}\nx = 1\n"),
                    "apps",
                    json!("blender")
                ),
                "apps = [\n  \"blender\",\n]\nx = 1\n"
            );
        }
        assert_eq!(
            added("apps = [\n    # \"gimp\",\n]\n", "apps", json!("blender")),
            "apps = [\n    # \"gimp\",\n    \"blender\",\n]\n"
        );
    }

    #[test]
    fn a_bracket_behind_the_last_value_gets_its_own_line() {
        assert_eq!(
            added("apps = [\"a\",\n        \"b\"]\n", "apps", json!("c")),
            "apps = [\"a\",\n        \"b\",\n        \"c\",\n]\n"
        );
    }

    #[test]
    fn several_items_on_a_line() {
        let list = "apps = [\n\t\"a\", \"b\", # two\n]\n";
        assert_eq!(
            added(list, "apps", json!("c")),
            "apps = [\n\t\"a\", \"b\", # two\n\t\"c\",\n]\n"
        );
        assert_eq!(removed(list, "apps", 0), "apps = [\n\t\"b\", # two\n]\n");
        assert_eq!(removed(list, "apps", 1), "apps = [\n\t\"a\", # two\n]\n");
    }

    #[test]
    fn a_list_on_one_line_stays_on_it_when_something_leaves() {
        let list = "apps = [\"a\", \"b\", \"c\"]\n";
        assert_eq!(removed(list, "apps", 0), "apps = [\"b\", \"c\"]\n");
        assert_eq!(removed(list, "apps", 1), "apps = [\"a\", \"c\"]\n");
        assert_eq!(removed(list, "apps", 2), "apps = [\"a\", \"b\"]\n");
        assert_eq!(removed("apps = [\"a\"]\n", "apps", 0), "apps = []\n");
        assert_eq!(
            removed("apps = [\"a\", \"b\",]\n", "apps", 1),
            "apps = [\"a\",]\n"
        );
    }

    #[test]
    fn an_item_takes_its_own_comment_and_no_other() {
        assert_eq!(
            removed(
                "apps = [\n  # for the course\n  \"blender\",  # 3D\n  \"firefox\",\n]\n",
                "apps",
                0
            ),
            "apps = [\n  # for the course\n  \"firefox\",\n]\n"
        );
        assert_eq!(
            removed("apps = [\n  \"blender\",\n]\n", "apps", 0),
            "apps = [\n]\n"
        );
    }

    #[test]
    fn commas_brackets_and_hashes_in_strings_and_comments() {
        let before = "apps = [\n  \"a # ],\", # ], \"x\" [\n  'b\"',\n]\n";
        assert_eq!(
            added(before, "apps", json!("c")),
            "apps = [\n  \"a # ],\", # ], \"x\" [\n  'b\"',\n  \"c\",\n]\n"
        );
        assert_eq!(removed(before, "apps", 0), "apps = [\n  'b\"',\n]\n");
    }

    #[test]
    fn a_comma_at_the_start_of_the_line() {
        let list = "apps = [\n    \"a\"\n  , \"b\"\n]\n";
        assert_eq!(
            added(list, "apps", json!("c")),
            "apps = [\n    \"a\"\n  , \"b\",\n  \"c\",\n]\n"
        );
        for i in 0..2 {
            let left = Text::new(removed(list, "apps", i)).unwrap();
            assert_eq!(left.list(&path("apps")), [["b", "a"][i]]);
        }
    }

    #[test]
    fn a_value_keeps_its_comment_and_quotes() {
        let before = "a = 'x'   # why\nb = \"y\"\n";
        let after = edited(before, |text| {
            text.set(&path("a"), &json!("z"))?;
            text.set(&path("b"), &json!("it's \"q\" \\ \n"))
        });
        assert_eq!(after, "a = 'z'   # why\nb = \"it's \\\"q\\\" \\\\ \\n\"\n");
        let needs_escapes = edited(before, |text| text.set(&path("a"), &json!("it's")));
        assert_eq!(needs_escapes, "a = \"it's\"   # why\nb = \"y\"\n");
    }

    #[test]
    fn one_setting_in_four_spellings() {
        for (before, after) in [
            (
                "[appearance]\nwallpaper = { file = \"a.jpg\", fit = \"fill\" }  # beach\n",
                "[appearance]\nwallpaper = { file = \"b.jpg\", fit = \"fill\" }  # beach\n",
            ),
            (
                "[appearance.wallpaper]\nfile = \"a.jpg\" # beach\nfit = \"fill\"\n",
                "[appearance.wallpaper]\nfile = \"b.jpg\" # beach\nfit = \"fill\"\n",
            ),
            (
                "appearance.wallpaper.fit = \"fill\"\nx = 1\nappearance . wallpaper.file = 'a.jpg'\n",
                "appearance.wallpaper.fit = \"fill\"\nx = 1\nappearance . wallpaper.file = 'b.jpg'\n",
            ),
            (
                "[appearance]\nwallpaper = {\n  file = \"a.jpg\", # beach\n  fit = \"fill\",\n}\n",
                "[appearance]\nwallpaper = {\n  file = \"b.jpg\", # beach\n  fit = \"fill\",\n}\n",
            ),
        ] {
            let new = json!({"file": "b.jpg", "fit": "fill"});
            assert_eq!(
                edited(before, |t| t.set(&path("appearance/wallpaper"), &new)),
                after
            );
        }
    }

    #[test]
    fn fields_come_and_go_in_braces() {
        let off = "[files]\n\"~/.aws/credentials\" = { include = true } # keys\n";
        let on = "[files]\n\"~/.aws/credentials\" = { include = true, encrypted = true } # keys\n";
        let entry = vec![Step::from("files"), Step::from("~/.aws/credentials")];
        let encrypted = json!({"include": true, "encrypted": true});
        assert_eq!(edited(off, |t| t.set(&entry, &encrypted)), on);
        assert_eq!(
            edited(on, |t| t.set(&entry, &json!({"include": true}))),
            off
        );
        assert_eq!(
            edited("a = {}\n", |t| t.set(&path("a/b"), &json!(1))),
            "a = { b = 1 }\n"
        );
        assert_eq!(
            edited("a = { x.y = 1, z = 2, x.w = 3 }\n", |t| t
                .remove(&path("a/x"))),
            "a = { z = 2 }\n"
        );
        assert_eq!(
            edited("a = { x.y = 1, z = 2 }\n", |t| t
                .set(&path("a/x/w"), &json!(3))),
            "a = { x.y = 1, z = 2, x.w = 3 }\n"
        );
    }

    #[test]
    fn new_keys_stand_with_their_siblings() {
        assert_eq!(
            edited("services.printing = true\nz = 1\n", |t| t
                .set(&path("services/tailscale"), &json!(true))),
            "services.printing = true\nservices.tailscale = true\nz = 1\n"
        );
        assert_eq!(
            edited("[services]\n  printing = true # x\n\n[z]\n", |t| t
                .set(&path("services/tailscale"), &json!(true))),
            "[services]\n  printing = true # x\n  tailscale = true\n\n[z]\n"
        );
        assert_eq!(
            edited("[services]\n\n[z]\n", |t| t
                .set(&path("services/x"), &json!(true))),
            "[services]\nx = true\n\n[z]\n"
        );
        // Only a table inside of it has a header so far.
        assert_eq!(
            edited("[a.b]\nx = 1\n", |t| t.set(&path("a/y"), &json!(2))),
            "[a.b]\nx = 1\n\n[a]\ny = 2\n"
        );
    }

    #[test]
    fn keys_at_the_top() {
        let set = |before: &str| edited(before, |t| t.set(&path("name"), &json!("x")));
        assert_eq!(set(""), "name = \"x\"\n");
        assert_eq!(set("a = 1\n\n[b]\n"), "a = 1\nname = \"x\"\n\n[b]\n");
        assert_eq!(set("[b]\nc = 1\n"), "name = \"x\"\n\n[b]\nc = 1\n");
        assert_eq!(set("# mine\n\n[b]\n"), "# mine\nname = \"x\"\n\n[b]\n");
        assert_eq!(set("# mine"), "# mine\nname = \"x\"\n");
    }

    #[test]
    fn blocks_come_and_go() {
        let none = "a = [\n]\n";
        let first = "a = [\n]\n\n[[s]]\nk = 1\n";
        let both = "a = [\n]\n\n[[s]]\nk = 1\n\n[[s]]\nk = 2\nv = \"w\"\n";
        assert_eq!(added(none, "s", json!({"k": 1})), first);
        assert_eq!(added(first, "s", json!({"k": 2, "v": "w"})), both);
        assert_eq!(removed(both, "s", 1), first);
        assert_eq!(removed(first, "s", 0), none);
        assert_eq!(
            removed(both, "s", 0),
            "a = [\n]\n\n[[s]]\nk = 2\nv = \"w\"\n"
        );
        assert_eq!(removed("[[s]]\nk = 1\n\n[t]\n", "s", 0), "[t]\n");
        // The second one goes behind the first, wherever that is.
        assert_eq!(
            added(
                "[[s]]\nk = 1\n\n# about t\n[t]\nx = 1\n",
                "s",
                json!({"k": 2})
            ),
            "[[s]]\nk = 1\n\n[[s]]\nk = 2\n\n# about t\n[t]\nx = 1\n"
        );
        // Written in brackets, it stays there.
        assert_eq!(
            added("s = [\n  { k = 1 },\n]\n", "s", json!({"k": 2})),
            "s = [\n  { k = 1 },\n  { k = 2 },\n]\n"
        );
    }

    #[test]
    fn a_block_leaves_comments_on_their_own_lines() {
        assert_eq!(
            removed(
                "x = 1\n\n# the browser\n[[s]]\nk = 1 # one\n# more\n\n[t]\n",
                "s",
                0
            ),
            "x = 1\n\n# the browser\n# more\n\n[t]\n"
        );
    }

    #[test]
    fn a_block_with_tables_in_it_goes_as_a_whole() {
        assert_eq!(
            removed("[[s]]\nk = 1\n[s.t]\nx = 1\n\n[[s]]\nk = 2\n", "s", 0),
            "[[s]]\nk = 2\n"
        );
    }

    #[test]
    fn other_line_ends_byte_order_marks_and_missing_ends_stay() {
        assert_eq!(
            added("\u{feff}apps = [\r\n  \"a\",\r\n]\r\n", "apps", json!("b")),
            "\u{feff}apps = [\r\n  \"a\",\r\n  \"b\",\r\n]\r\n"
        );
        // Mixed ones as well.
        assert_eq!(
            added("x = 1\r\ny = 2\napps = [\n  \"a\",\n]", "apps", json!("b")),
            "x = 1\r\ny = 2\napps = [\n  \"a\",\n  \"b\",\r\n]"
        );
        assert_eq!(
            added("x = 1", "s", json!({"k": 1})),
            "x = 1\n\n[[s]]\nk = 1\n"
        );
        assert_eq!(
            edited("\u{feff}[a]\n", |t| t.set(&path("n"), &json!(1))),
            "\u{feff}n = 1\n\n[a]\n"
        );
        assert_eq!(edited("a = 1", |t| t.set(&path("a"), &json!(2))), "a = 2");
    }

    #[test]
    fn a_key_gets_another_name_in_place() {
        let key = |name: &str| vec![Step::from("files"), Step::from(name)];
        assert_eq!(
            edited("[files]\n'~/a' = { include = true } # x\n", |t| t
                .rename(&key("~/a"), "~/b")),
            "[files]\n'~/b' = { include = true } # x\n"
        );
        assert_eq!(
            edited("[files.\"~/a\"]\ninclude = true\n", |t| t
                .rename(&key("~/a"), "~/b")),
            "[files.\"~/b\"]\ninclude = true\n"
        );
        // One key in two lines can't be replaced in one place.
        let dotted = "[files]\n\"~/a\".include = true\n\"~/a\".encrypted = true\n";
        let text = Text::new(edited(dotted, |t| t.rename(&key("~/a"), "~/b"))).unwrap();
        assert_eq!(
            text.value().unwrap(),
            json!({"files": {"~/b": {"include": true, "encrypted": true}}})
        );
    }

    #[test]
    fn a_wrong_splice_is_refused() {
        let mut text = Text::new("a = 1\n").unwrap();
        // The parent is a number, so there is nowhere to put this.
        assert_eq!(
            text.set(&path("a/b"), &json!(1)).unwrap_err().code,
            "edit-failed"
        );
        assert_eq!(
            text.set(&path("a"), &json!(null)).unwrap_err().code,
            "bad-value"
        );
        assert_eq!(text.as_str(), "a = 1\n");
    }

    #[test]
    fn nothing_to_do_writes_nothing() {
        let before = "a = 0x10\nb = [ 1,2 ]\nc.d = 1.0\n";
        let after = edited(before, |t| {
            t.set(&path("a"), &json!(16))?;
            t.set(&path("b"), &json!([1, 2]))?;
            t.set(&path("c"), &json!({"d": 1}))?;
            t.remove(&path("nothing/here"))
        });
        assert_eq!(after, before);
    }

    #[test]
    fn the_longest_common_part() {
        let pairs = |a: &str, b: &str| {
            let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            text::common(&a, &b, &|a, b| a == b).len()
        };
        for (a, b, length) in [
            ("", "", 0),
            ("abc", "abc", 3),
            ("abc", "xabcy", 3),
            ("abcbdab", "bdcaba", 4),
            ("aab", "ab", 2),
            ("ab", "ba", 1),
        ] {
            assert_eq!(pairs(a, b), length, "{a} {b}");
            assert_eq!(pairs(b, a), length, "{b} {a}");
        }
    }

    #[test]
    fn paths_from_one_folder_to_another() {
        for (folder, there, whole) in [
            ("", "assets/a.jpg", "assets/a.jpg"),
            ("hosts/x", "assets/a.jpg", "hosts/x/assets/a.jpg"),
            ("hosts/x", "../../assets/a.jpg", "assets/a.jpg"),
            ("hosts/x", "../y/a.jpg", "hosts/y/a.jpg"),
        ] {
            assert_eq!(join(folder, there), whole);
            assert_eq!(localize(folder, whole), there);
        }
        assert_eq!(join("a", "./b//c"), "a/b/c");
        // What leaves the profile is left for the check, which refuses it.
        for outside in ["/etc/passwd", "~/x", "../../x", "https://example.org/a.jpg"] {
            assert_eq!(join("a", outside), outside);
            assert_eq!(localize("a", outside), outside);
        }
    }

    // Generated documents. A simple generator is enough, and every failure can be repeated with its seed.

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            // SplitMix64
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % sides as u64) as usize
        }
        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[self.roll(from.len())]
        }
        fn note(&mut self) -> &'static str {
            self.pick(&["", "", "", " # x", "  # ], \"y\" = {", "\t#"])
        }
        fn gap(&mut self) -> &'static str {
            self.pick(&[
                "",
                "",
                "\n",
                "# a line, [of] {its} \"own\"\n",
                "\n# note\n\n",
            ])
        }
    }

    const WORDS: &[&str] = &[
        "a", "b", "c", "d # e", "f\"g", "h'i", "j]k", "ü, {l}", "m=n", "[o]",
    ];

    /// A list in any of the ways that people write one.
    fn a_list(dice: &mut Dice) -> String {
        let count = dice.roll(5);
        let mut items: Vec<String> = Vec::new();
        for word in WORDS.iter().skip(dice.roll(4)).take(count) {
            items.push(match dice.roll(3) {
                0 if !word.contains('\'') => format!("'{word}'"),
                _ => format!("\"{}\"", word.replace('"', "\\\"")),
            });
        }
        let comma = dice.pick(&["", ","]);
        match dice.roll(4) {
            0 => format!("[{}]", items.join(", ")),
            1 => format!(
                "[ {}{} ]",
                items.join(" , "),
                if items.is_empty() { "" } else { comma }
            ),
            2 => {
                let mut out = String::from("[");
                out.push_str(dice.note());
                out.push('\n');
                let last = items.len();
                for (i, item) in items.iter().enumerate() {
                    out.push_str(dice.pick(&["", "", "  # above\n", "\n"]));
                    let comma = if i + 1 < last { "," } else { comma };
                    out.push_str(&format!("  {item}{comma}{}\n", dice.note()));
                }
                out.push_str(dice.pick(&["", "  # \"old\",\n"]));
                out + dice.pick(&["]", "  ]"])
            }
            _ => {
                let mut out = String::from("[");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(dice.pick(&[", ", ",\n   ", " # y\n , ", ",   # z\n\n  "]));
                    }
                    out.push_str(item);
                }
                out.push_str(if items.is_empty() { "" } else { comma });
                out + dice.pick(&["]", "\n]", " # end\n]"])
            }
        }
    }

    fn a_document(dice: &mut Dice) -> String {
        let mut out = String::from(dice.pick(&["", "# top\n", "\n", "# top\n\n"]));
        for key in ["n1", "n2"] {
            if dice.roll(3) > 0 {
                out.push_str(&format!(
                    "{key} = {}{}\n",
                    dice.pick(&["1", "'x'", "\"y\"", "true"]),
                    dice.note()
                ));
            }
        }
        match dice.roll(4) {
            0 => out.push_str("t.x = 1\nn3 = 2 # between\nt . y = 'z'\n"),
            1 => out.push_str(&format!("t.l = {}\n", a_list(dice))),
            _ => {}
        }
        if !out.contains("t.") && !out.contains("t .") {
            match dice.roll(5) {
                0 => out.push_str("t = { x = 1, y = \"z\" }\n"),
                1 => out.push_str("t = { x = 1, l = ['a', 'b'], }\n"),
                2 => out.push_str("t = {\n  x = 1, # one\n  y = 2\n}\n"),
                3 => {
                    out.push_str(dice.gap());
                    let list = a_list(dice);
                    out.push_str(&format!(
                        "[t]{}\nx = 1\n  l = {list}{}\n",
                        dice.note(),
                        dice.note()
                    ));
                }
                _ => {}
            }
        }
        for i in 0..dice.roll(4) {
            out.push_str(dice.gap());
            out.push_str(&format!(
                "[[s]]{}\n{}k = {i}\n",
                dice.note(),
                dice.pick(&["", "# in it\n", "  "])
            ));
            if dice.roll(2) == 0 {
                out.push_str("v = \"w\" # w\n");
            }
        }
        out.push_str(dice.gap());
        if dice.roll(2) == 0 {
            out.push_str("[u]\nx = 1\n");
        }
        out.push_str(dice.gap());
        if dice.roll(4) == 0 && out.ends_with('\n') {
            out.pop();
        }
        if dice.roll(4) == 0 {
            out = out.replace('\n', "\r\n");
        }
        if dice.roll(6) == 0 {
            out.insert(0, '\u{feff}');
        }
        out
    }

    /// Untouched lines are those that all of a line-by-line comparison finds again. An edit of a single value may lose at
    /// most the lines that hold it.
    fn lines_lost(before: &str, after: &str) -> usize {
        let split = |text: &'_ str| -> Vec<String> { text.split('\n').map(String::from).collect() };
        let (before, after) = (split(before), split(after));
        before.len() - text::common(&before, &after, &|a, b| a == b).len()
    }

    #[test]
    fn generated_documents_keep_every_other_line() {
        for seed in 0..6000 {
            let dice = &mut Dice(seed);
            let before = a_document(dice);
            let Ok(mut text) = Text::new(before.as_str()) else {
                panic!("seed {seed} made a bad document:\n{before}");
            };
            let old = text.value().unwrap();
            let mut expected = old.clone();
            // How many lines of the file the change may touch.
            let mut allowed = 2;
            let what = dice.roll(8);
            let result = match what {
                0 => {
                    let new = json!(dice.pick(WORDS));
                    expected["n1"] = new.clone();
                    text.set(&path("n1"), &new)
                }
                1 => {
                    let new = json!(dice.pick(WORDS));
                    if !expected["t"].is_object() {
                        expected["t"] = json!({});
                    }
                    expected["t"]["y"] = new.clone();
                    text.set(&path("t/y"), &new)
                }
                2 | 3 => {
                    let mut items = text.list(&path("t/l"));
                    // Everything on one line becomes one entry per line.
                    allowed = 3;
                    items.push(json!("new"));
                    if !expected["t"].is_object() {
                        expected["t"] = json!({});
                    }
                    expected["t"]["l"] = items.into();
                    text.insert(&path("t/l"), usize::MAX, &json!("new"), None)
                }
                4 => {
                    let mut items = text.list(&path("t/l"));
                    if items.is_empty() {
                        continue;
                    }
                    let i = dice.roll(items.len());
                    items.remove(i);
                    expected["t"]["l"] = items.into();
                    text.remove(&below(&path("t/l"), Step::Item(i)))
                }
                5 => {
                    let mut items = text.list(&path("s"));
                    items.push(json!({"k": 9}));
                    expected["s"] = items.into();
                    text.insert(&path("s"), usize::MAX, &json!({"k": 9}), None)
                }
                6 => {
                    let mut items = text.list(&path("s"));
                    if items.is_empty() {
                        continue;
                    }
                    let i = dice.roll(items.len());
                    items.remove(i);
                    expected["s"] = items.into();
                    // The header, up to two values, a comment inside and the blank lines above.
                    allowed = 7;
                    text.remove(&below(&path("s"), Step::Item(i)))
                }
                _ => {
                    expected.as_object_mut().unwrap().shift_remove("t");
                    allowed = usize::MAX;
                    text.remove(&path("t"))
                }
            };
            let after = text.as_str();
            result.unwrap_or_else(|e| panic!("seed {seed}, {what}: {e}\n{before}"));
            assert!(
                same(
                    &without_empty(text.value().unwrap()),
                    &without_empty(expected)
                ),
                "seed {seed}, {what}\n--- before\n{before}\n--- after\n{after}"
            );
            let lost = lines_lost(&before, after);
            assert!(
                lost <= allowed,
                "seed {seed}, {what}: {lost} lines changed\n--- before\n{before}\n--- after\n{after}"
            );
            let comments = |text: &str| {
                let own = text
                    .lines()
                    .map(str::trim)
                    .filter(|line| line.starts_with('#'));
                own.map(String::from).collect::<Vec<_>>()
            };
            let (had, has) = (comments(&before), comments(after));
            if what < 6 {
                assert_eq!(
                    had, has,
                    "seed {seed}, {what}\n--- before\n{before}\n--- after\n{after}"
                );
            }
        }
    }

    #[test]
    fn adding_and_removing_gives_back_the_same_bytes() {
        let mut tried = 0;
        for seed in 0..6000 {
            let dice = &mut Dice(seed);
            let before = a_document(dice);
            let mut text = Text::new(before.as_str()).unwrap();
            let list = if dice.roll(2) == 0 { "t/l" } else { "s" };
            let items = text.list(&path(list));
            let item = if list == "s" {
                json!({"k": 9})
            } else {
                json!("new")
            };
            if list == "s" {
                // Blank lines at the end of a file can't be told from the one that a new block brings.
                let end = before.trim_end_matches(['\r', '\n']);
                let newlines = before[end.len()..].matches('\n').count();
                if newlines != 1 && !(items.is_empty() && before.is_empty()) {
                    continue;
                }
                if !items.is_empty() {
                    // Behind the last one, and not at the end of the file.
                    continue;
                }
            } else {
                // Lists with one entry per line and a comma at the end.
                let source = before.replace('\r', "");
                let Some(at) = source.find("l = [") else {
                    continue;
                };
                let rest = &source[at..];
                let lines: Vec<&str> = rest[..rest.find("\n]").unwrap_or(0)]
                    .lines()
                    .skip(1)
                    .collect();
                let entries: Vec<&&str> = lines
                    .iter()
                    .filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
                    .collect();
                let plain = entries.len() == items.len()
                    && !items.is_empty()
                    && rest.starts_with("l = [\n")
                    && entries.iter().all(|l| l.trim_end().ends_with(','));
                if !plain {
                    continue;
                }
            }
            tried += 1;
            text.insert(&path(list), usize::MAX, &item, None).unwrap();
            assert_ne!(text.as_str(), before);
            text.remove(&below(&path(list), Step::Item(items.len())))
                .unwrap();
            assert_eq!(text.as_str(), before, "seed {seed}");
        }
        assert!(tried > 200, "only {tried} documents fit");
    }

    #[test]
    fn random_text_never_panics() {
        let note = Along::Comment("# c".into());
        const PIECES: &[&str] = &[
            "a", "=", "1", "[", "]", "[[", "]]", "{", "}", ",", "\n", "\r\n", "#", "'", "\"", ".",
            " ", "\"\"\"", "é", "\u{feff}", "s", "k", "true", "\t",
        ];
        let mut read = 0;
        for seed in 0..60_000 {
            let dice = &mut Dice(seed);
            let source: String = (0..dice.roll(14)).map(|_| dice.pick(PIECES)).collect();
            let Ok(text) = Text::new(source.as_str()) else {
                continue;
            };
            read += 1;
            for key in ["a", "s", "a/k", "s/k"] {
                let path = path(key);
                for value in [
                    json!(1),
                    json!("x"),
                    json!(["y"]),
                    json!({"k": 2}),
                    json!([{"k": 3}]),
                ] {
                    // Any answer will do, as long as a failure changes nothing.
                    let mut edited = text.clone();
                    if edited.set(&path, &value).is_err() {
                        assert_eq!(edited, text);
                    }
                    let mut edited = text.clone();
                    if edited.insert(&path, 1, &value, Some(&note)).is_err() {
                        assert_eq!(edited, text);
                    }
                }
                let mut edited = text.clone();
                if edited.remove(&path).is_err() {
                    assert_eq!(edited, text);
                }
                let _ = text.along(&below(&path, Step::Item(0)));
                let _ = text.line(&path);
            }
        }
        assert!(read > 1000, "only {read} texts were valid");
    }
}
