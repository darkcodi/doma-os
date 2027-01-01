//! What isn't committed: the differences between two states of the profile, one for every click, and putting some of
//! them into a version.

use crate::answers::{self, Both};
use crate::disk::Disk;
use crate::error::{Error, Result};
use crate::firefox::{self, Moved};
use crate::layers::{self, KEYS, LOCK, Layer, Layers, beside, home_path};
use crate::merge::label;
use crate::parts::{Address, take};
use crate::protected;
use crate::repository::{Repository, Turn};
use crate::step::Step;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree, differing};
use doma_bus::types::Uncommitted;
use doma_firefox::Switch;
use doma_profile::Setup;
use doma_profile::{
    Activation, Difference, PICTURE_KEY, Setups, activation_of, app_title, differences_everywhere,
};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The smallest thing that can go into a version by itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Piece {
    Setting(Layer, Address),
    /// What one app may do, in this file.
    Answers(Name, String),
    /// One choice in Firefox, in this file.
    Firefox(Name, firefox::Choice),
    /// A file as a whole, contents and all.
    File(Name),
}

/// What the owner sees as one change.
#[derive(Debug)]
struct Change {
    id: String,
    pieces: BTreeSet<Piece>,
    difference: Difference,
}

/// A click still waiting for the quiet period. Its ID alone would also match
/// a later edit by hand to the same setting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Edit {
    pub id: String,
    pub key: String,
    files: BTreeSet<String>,
    contents: [u8; 32],
}

impl Edit {
    /// A file changed by hand can become part of a setting when that setting
    /// starts naming it. Its change then has a different ID.
    pub fn takes_file_from(&self, before: &[Edit]) -> bool {
        before
            .iter()
            .any(|other| other.id != self.id && !self.files.is_disjoint(&other.files))
    }
}

/// All differences between two states.
pub(crate) struct Changes<'t> {
    old: &'t Tree,
    new: &'t Tree,
    before: Layers,
    after: Layers,
    changes: Vec<Change>,
    answers: BTreeMap<Name, Both>,
    firefox: BTreeMap<Name, firefox::Both>,
    /// Files that count as a whole and have words of their own: which files are protected, and the bookmarks of Firefox.
    whole: BTreeMap<Name, Difference>,
}

/// What every profile needs.
const FIRST: &[&str] = &["schema", "name", "build"];

/// 16 digits that stay the same for as long as the change is there, whatever else changes.
fn id(parts: &[&str]) -> String {
    let hash = Sha256::digest(parts.join("\0"));
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn difference(
    key: impl Into<String>,
    text: impl Into<String>,
    activation: Activation,
) -> Difference {
    Difference {
        key: key.into(),
        text: text.into(),
        activation,
        sensitive: false,
        computers: Vec::new(),
    }
}

impl<'t> Changes<'t> {
    /// `setups` are what the two states say, where they can be read.
    pub(crate) fn between(
        store: &Store,
        old: &'t Tree,
        new: &'t Tree,
        setups: Option<(&Setups, &Setups)>,
    ) -> Result<Changes<'t>> {
        let mut changes = Changes {
            old,
            new,
            before: Layers::of(store, old)?,
            after: Layers::of(store, new)?,
            changes: Vec::new(),
            answers: BTreeMap::new(),
            firefox: BTreeMap::new(),
            whole: BTreeMap::new(),
        };
        for (name, _, _) in differing(old, new).filter(|(name, _, _)| layers::is_protected(name)) {
            let difference = protected::difference(store, name, old, new);
            let difference = difference.map(|difference| (name.clone(), difference));
            changes.whole.extend(difference);
        }
        for (name, _, _) in differing(old, new).filter(|(name, _, _)| layers::is_firefox(name)) {
            if changes.before.own.contains(name) || changes.after.own.contains(name) {
                continue;
            }
            match firefox::news(store, name, old, new) {
                Some(firefox::News::Rows(both)) => _ = changes.firefox.insert(name.clone(), *both),
                Some(firefox::News::Whole(row)) => _ = changes.whole.insert(name.clone(), row),
                None => {}
            }
        }
        for (name, _, _) in differing(old, new).filter(|(name, _, _)| layers::is_answers(name)) {
            let both = Both::of(store, name, old, new).filter(|both| !both.is_unsure());
            changes
                .answers
                .extend(both.map(|both| (name.clone(), both)));
        }
        changes.find(setups);
        Ok(changes)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    fn find(&mut self, setups: Option<(&Setups, &Setups)>) {
        let mut files: BTreeSet<&Name> = differing(self.old, self.new)
            .map(|(name, _, _)| name)
            .collect();
        let mut found = self.computers(&mut files);
        let computers: BTreeSet<String> = found
            .iter()
            .flat_map(|c| c.difference.computers.clone())
            .collect();
        let mut settings = self.settings(&computers);

        // Files whose settings are all the same: comments, order, or a setting that moved to another file.
        let mut only_text: BTreeMap<Layer, BTreeSet<Name>> = BTreeMap::new();
        for layer in self.layers() {
            if self.is_unreadable(&layer) {
                continue;
            }
            let in_layer = |layers: &Layers| layers.files.get(&layer).cloned().unwrap_or_default();
            for name in in_layer(&self.before)
                .into_iter()
                .chain(in_layer(&self.after))
            {
                if !files.remove(&name) {
                    continue;
                }
                let holds_a_change = settings.iter().any(|(pieces, _)| {
                    pieces.iter().any(|(l, address)| {
                        *l == layer
                            && [&self.before, &self.after].iter().any(|layers| {
                                let parts = layers.parts(l);
                                parts.get(address).is_some_and(|(file, _)| **file == name)
                            })
                    })
                });
                if !holds_a_change {
                    only_text.entry(layer.clone()).or_default().insert(name);
                }
            }
        }

        // An asset, a password or an included file goes along with the setting that names it.
        let mut attached = BTreeSet::new();
        let mut with: Vec<BTreeSet<Name>> = Vec::new();
        for (pieces, _) in &settings {
            let named: BTreeSet<Name> = files
                .iter()
                .filter(|file| pieces.iter().any(|(l, a)| self.names(l, a, file)))
                .map(|file| (*file).clone())
                .collect();
            attached.extend(named.iter().cloned());
            with.push(named);
        }
        files.retain(|file| !attached.contains(*file));

        let said = setups.map(|(old, new)| differences_everywhere(old, new, &app_title));
        let said = said.unwrap_or_default();
        for ((pieces, id), files) in settings.drain(..).zip(with) {
            let mut difference = self.words(&pieces, &said, setups);
            // A photo stands in front of a drawing that was chosen before, or since.
            if let Some(photo) = files.iter().find(|file| layers::is_photo(file))
                && self.new.contains_key(photo)
            {
                difference.text = self.photo(photo, setups);
            }
            let mut all: BTreeSet<Piece> = files.into_iter().map(Piece::File).collect();
            all.extend(pieces.into_iter().map(|(l, a)| Piece::Setting(l, a)));
            found.push(Change {
                id,
                pieces: all,
                difference,
            });
        }
        // In the order of the sentences: what matters most comes first.
        found.sort_by_key(|change| {
            said.iter()
                .position(|d| *d == change.difference)
                .unwrap_or(usize::MAX)
        });

        for (layer, names) in only_text {
            let list: Vec<String> = names.iter().map(Name::to_string).collect();
            let text = format!("Comments and order in {}", list.join(", "));
            let layer = layer.entry().to_string();
            found.push(Change {
                id: id(&["text", &layer]),
                difference: difference(format!("text.{layer}"), text, Activation::Immediate),
                pieces: names.into_iter().map(Piece::File).collect(),
            });
        }
        found.extend(self.what_apps_may(&mut files, setups));
        found.extend(self.in_firefox(&mut files, setups));
        found.extend(self.others(files, setups));
        // What could do harm comes first. The others keep their order.
        found.sort_by_key(|change| !change.difference.sensitive);
        self.changes = found;
    }

    fn layers(&self) -> BTreeSet<Layer> {
        let layers = self.before.files.keys().chain(self.after.files.keys());
        layers.cloned().collect()
    }

    /// Somebody is in the middle of editing one of the files. Which settings changed can't be said then, so its files
    /// count as a whole.
    fn is_unreadable(&self, layer: &Layer) -> bool {
        let entry = layer.entry();
        [&self.before, &self.after].iter().any(|layers| {
            let files = layers.files.get(layer).into_iter().flatten();
            files.chain([&entry]).any(|name| {
                self.before.unreadable.contains(name) || self.after.unreadable.contains(name)
            })
        })
    }

    /// A computer that is new or gone is one change, with all its files.
    fn computers(&self, files: &mut BTreeSet<&'t Name>) -> Vec<Change> {
        let of = |tree: &Tree| -> BTreeSet<String> {
            tree.keys().filter_map(layers::computer_of).collect()
        };
        let (before, after) = (of(self.old), of(self.new));
        // The first version of a profile brings its computers along with everything else.
        if self.old.is_empty() || self.new.is_empty() {
            return Vec::new();
        }
        before
            .symmetric_difference(&after)
            .map(|name| {
                let folder = format!("hosts/{name}");
                let own: Vec<&Name> = files.iter().filter(|f| f.is_in(&folder)).copied().collect();
                files.retain(|file| !file.is_in(&folder));
                let what = if after.contains(name) {
                    "is new in your setup"
                } else {
                    "isn't in your setup any more"
                };
                Change {
                    id: id(&["computer", name]),
                    pieces: own.into_iter().cloned().map(Piece::File).collect(),
                    difference: Difference {
                        computers: vec![name.clone()],
                        ..difference(
                            format!("computers.{name}"),
                            format!("{name} {what}"),
                            Activation::Live,
                        )
                    },
                }
            })
            .collect()
    }

    /// Settings that differ, those that belong together in one group: an app that moves from all computers to one is
    /// one change, and so is a new arrangement of several displays.
    fn settings(&self, except: &BTreeSet<String>) -> Vec<(Vec<(Layer, Address)>, String)> {
        let mut groups: BTreeMap<String, Vec<(Layer, Address)>> = BTreeMap::new();
        for layer in self.layers() {
            if layer.computer().is_some_and(|name| except.contains(name))
                || self.is_unreadable(&layer)
            {
                continue;
            }
            let (before, after) = (self.before.parts(&layer), self.after.parts(&layer));
            let addresses: BTreeSet<&&Address> = before.keys().chain(after.keys()).collect();
            for address in addresses {
                let value = |parts: &BTreeMap<&Address, layers::Place>| {
                    parts.get(*address).map(|(_, value)| (*value).clone())
                };
                if value(&before) == value(&after) {
                    continue;
                }
                let key = address.key();
                let id = match (&layer, &address.item) {
                    // Without these, there is no profile yet.
                    _ if !(has_profile(self.old) && has_profile(self.new))
                        && FIRST.contains(&key.as_str()) =>
                    {
                        id(&["new"])
                    }
                    (Layer::Hardware(name) | Layer::LocalHardware(name), _) if key == "display" => {
                        id(&["display", name])
                    }
                    (Layer::Hardware(name) | Layer::LocalHardware(name), _) => {
                        id(&["hardware", name])
                    }
                    (_, Some(item)) => id(&["item", &key, item]),
                    (Layer::All, None) => id(&["all", &key]),
                    (Layer::Computer(name), None) => id(&["on", name, &key]),
                };
                let piece = (layer.clone(), (*address).clone());
                groups.entry(id).or_default().push(piece);
            }
        }
        groups
            .into_iter()
            .map(|(id, pieces)| (pieces, id))
            .collect()
    }

    /// Whether a setting, as it was or as it is now, needs this file.
    fn names(&self, layer: &Layer, address: &Address, file: &Name) -> bool {
        let places = [&self.before, &self.after].map(|layers| {
            let parts = layers.parts(layer);
            parts
                .get(address)
                .map(|(n, v)| ((*n).clone(), (*v).clone()))
        });
        let folder = match layer.computer() {
            Some(name) => format!("hosts/{name}/"),
            None => String::new(),
        };
        match (address.key().as_str(), &address.item) {
            ("files", Some(path)) => {
                // Only files that come or go. One that was edited is a change of its own.
                let edited = self.old.contains_key(file) && self.new.contains_key(file);
                let path = path.trim_start_matches("~/").trim_end_matches('/');
                !edited
                    && (file.is_or_is_in(&format!("{folder}home/{path}"))
                        || file.is_in(&format!("{folder}secrets/home/{path}"))
                        || file.as_str() == Some(&format!("{folder}secrets/home/{path}.age"))
                        || file.is_in(&format!("{folder}secrets/links/{path}"))
                        || file.as_str() == Some(&format!("{folder}secrets/links/{path}.age")))
            }
            ("wifi", _) => places.iter().flatten().any(|(_, value)| {
                let password = value.get("password").and_then(Json::as_str);
                password.is_some_and(|p| file.as_str() == Some(&format!("{folder}secrets/{p}.age")))
            }),
            // A photo is a picture that no setting names.
            (PICTURE_KEY, _) if layers::is_photo(file) => {
                file.as_str() == Some(&doma_profile::photo_place(layer.computer()))
            }
            _ => places
                .iter()
                .flatten()
                .any(|(from, value)| names_file(value, from, file)),
        }
    }

    fn words(
        &self,
        pieces: &[(Layer, Address)],
        said: &[Difference],
        setups: Option<(&Setups, &Setups)>,
    ) -> Difference {
        let Some((layer, address)) = pieces.first() else {
            return difference("", "", Activation::Immediate);
        };
        let several =
            setups.is_some_and(|(old, new)| old.computers.len().max(new.computers.len()) > 1);
        let on = |name: &str| {
            if several {
                format!(" on {name}")
            } else {
                String::new()
            }
        };
        if let Layer::Hardware(name) | Layer::LocalHardware(name) = layer {
            let (key, what, activation) = if address.key() == "display" {
                ("display", "Display layout", Activation::Live)
            } else {
                ("hardware", "Hardware settings", Activation::Reboot)
            };
            return Difference {
                computers: vec![name.clone()],
                ..difference(key, format!("{what}{}", on(name)), activation)
            };
        }
        let key = address.to_string();
        if !has_profile(self.old) && FIRST.contains(&key.as_str()) {
            return difference("name", "A new profile", Activation::Live);
        }
        let same: Vec<&Difference> = said.iter().filter(|d| d.key == key).collect();
        let fits = |d: &&&Difference| match layer {
            // A computer's own value, and the others follow the shared one.
            Layer::Computer(name) => d.computers.is_empty() || d.computers.contains(name),
            _ => !pieces.iter().any(|(l, _)| {
                l.computer()
                    .is_some_and(|c| d.computers.contains(&c.into()))
            }),
        };
        let found = match same.as_slice() {
            [] => None,
            [one] => Some(*one),
            several => several
                .iter()
                .find(fits)
                .copied()
                .or(several.first().copied()),
        };
        if let Some(found) = found {
            return found.clone();
        }
        // It makes no difference on any computer, or the profile can't be read at the moment.
        let activation = activation_of(&key).unwrap_or(Activation::Live);
        let computers: Vec<String> = pieces
            .iter()
            .filter_map(|(l, _)| l.computer().map(str::to_owned))
            .collect();
        let on = computers.first().map(|name| on(name)).unwrap_or_default();
        let name = label(address);
        let text = match setups {
            // Such as a switch that somebody turned on and off again: the file says now what was so anyway.
            Some(_) => format!("{name}{on}: the same as before"),
            None => format!("{name} changed{on}"),
        };
        Difference {
            computers,
            ..difference(&key, text, activation)
        }
    }

    /// One change for each app that may do something else than before.
    fn what_apps_may(
        &self,
        files: &mut BTreeSet<&Name>,
        setups: Option<(&Setups, &Setups)>,
    ) -> Vec<Change> {
        let several = setups.is_some_and(|(_, new)| new.computers.len() > 1);
        let mut found = Vec::new();
        for (name, both) in &self.answers {
            // A computer that is new or gone is one change already.
            if !files.contains(name) {
                continue;
            }
            let computers: Vec<String> = layers::computer_of(name).into_iter().collect();
            for (app, mut difference) in both.differences() {
                if let Some(computer) = computers.first().filter(|_| several) {
                    difference.text = format!("{} (on {computer})", difference.text);
                }
                difference.computers.clone_from(&computers);
                files.remove(name);
                found.push(Change {
                    id: id(&["answers", &name.escaped(), &app]),
                    pieces: [Piece::Answers(name.clone(), app)].into(),
                    difference,
                });
            }
        }
        found
    }

    /// What somebody has chosen in Firefox, one change for each row that `firefox.rs` makes of it.
    fn in_firefox(
        &self,
        files: &mut BTreeSet<&Name>,
        setups: Option<(&Setups, &Setups)>,
    ) -> Vec<Change> {
        let several = setups.is_some_and(|(_, new)| new.computers.len() > 1);
        let mut found = Vec::new();
        for (name, both) in &self.firefox {
            // A computer that is new or gone is one change already.
            if !files.contains(name) {
                continue;
            }
            if let Some(what) = both.only {
                files.remove(name);
                found.push(Change {
                    id: id(&["text", &name.escaped()]),
                    pieces: [Piece::File(name.clone())].into(),
                    difference: difference(
                        format!("text.{name}"),
                        format!("{what} in {name}"),
                        Activation::Immediate,
                    ),
                });
            }
            let computers: Vec<String> = layers::computer_of(name).into_iter().collect();
            for row in &both.rows {
                let mut difference = row.difference.clone();
                if let Some(computer) = computers.first().filter(|_| several) {
                    difference.text = format!("{} (on {computer})", difference.text);
                }
                difference.computers.clone_from(&computers);
                files.remove(name);
                let choices = row.choices.iter().cloned();
                let pieces = choices.map(|choice| Piece::Firefox(name.clone(), choice));
                found.push(Change {
                    id: id(&["firefox", &name.escaped(), &difference.key]),
                    pieces: pieces.collect(),
                    difference,
                });
            }
        }
        found
    }

    /// Changes in files that aren't settings.
    fn others(&self, files: BTreeSet<&Name>, setups: Option<(&Setups, &Setups)>) -> Vec<Change> {
        let mut found = Vec::new();
        // Letting a computer in, or taking it out, encrypts every secret again. None of that makes sense alone.
        let keys_changed = files.iter().any(|f| f.as_str() == Some(KEYS));
        let mut keys = BTreeSet::new();
        for file in files {
            let (old, new) = (self.old.get(file), self.new.get(file));
            let edited = old.is_some() && new.is_some();
            if keys_changed && layers::is_secret(file) && (edited || file.as_str() == Some(KEYS)) {
                keys.insert(Piece::File(file.clone()));
                continue;
            }
            let how = match (old, new) {
                (None, _) => "added",
                (_, None) => "removed",
                _ => "changed",
            };
            let computers: Vec<String> = layers::computer_of(file).into_iter().collect();
            let on = match (computers.first(), setups) {
                (Some(name), Some((_, new))) if new.computers.len() > 1 => format!(" on {name}"),
                _ => String::new(),
            };
            let shown = file.to_string();
            let mut said = if shown == LOCK {
                difference("lock", "System update", Activation::Rebuild)
            } else if let Some(path) = home_path(file) {
                difference(
                    format!("files.{path}"),
                    format!("{path} {how}{on}"),
                    Activation::Live,
                )
            } else if layers::is_secret(file) {
                let name = shown.rsplit('/').next().unwrap_or(&shown);
                let name = name.strip_suffix(".age").unwrap_or(name);
                let what = self.password_of(name).map_or_else(
                    || format!("The password {name}"),
                    |wifi| format!("The Wi-Fi password for {wifi}"),
                );
                let key = format!("secrets.{name}");
                difference(key, format!("{what} {how}{on}"), Activation::Rebuild)
            } else if layers::is_photo(file) {
                difference(PICTURE_KEY, self.photo(file, setups), Activation::Live)
            } else if let Some(known) = self.whole.get(file) {
                known.clone()
            } else {
                difference(
                    format!("file.{shown}"),
                    format!("{shown} {how}"),
                    Activation::Live,
                )
            };
            said.computers = computers;
            found.push(Change {
                id: id(&["file", &file.escaped()]),
                pieces: [Piece::File(file.clone())].into(),
                difference: said,
            });
        }
        if !keys.is_empty() {
            found.push(Change {
                id: id(&["keys"]),
                pieces: keys,
                difference: difference("secrets", "Who can read your secrets", Activation::Rebuild),
            });
        }
        found
    }

    /// What happened to a photo, in the words of the setting beside it.
    fn photo(&self, file: &Name, setups: Option<(&Setups, &Setups)>) -> String {
        let several = setups.is_some_and(|(_, new)| new.computers.len() > 1);
        let on = layers::computer_of(file).filter(|_| several);
        let on = on.map(|name| format!(" on {name}")).unwrap_or_default();
        let what = match (self.old.contains_key(file), self.new.contains_key(file)) {
            (true, true) => "another photo of your own",
            (true, false) => "no photo of your own any more",
            _ => "a photo of your own",
        };
        format!("Your picture{on}: {what}")
    }

    /// The network whose password is in this file.
    fn password_of(&self, file: &str) -> Option<String> {
        self.layers().iter().find_map(|layer| {
            let parts = self.after.parts(layer);
            parts.iter().find_map(|(address, (_, value))| {
                let password = value.get("password").and_then(Json::as_str);
                (address.key() == "wifi" && password == Some(file))
                    .then(|| address.item.clone())
                    .flatten()
            })
        })
    }

    pub(crate) fn listed(&self) -> Vec<Uncommitted> {
        self.changes
            .iter()
            .map(|change| Uncommitted {
                id: change.id.clone(),
                difference: change.difference.clone(),
                files: self.files_of(change),
                when: None,
            })
            .collect()
    }

    fn files_of(&self, change: &Change) -> Vec<String> {
        let mut files = BTreeSet::new();
        for piece in &change.pieces {
            match piece {
                Piece::File(name) | Piece::Answers(name, _) | Piece::Firefox(name, _) => {
                    files.insert(name.to_string());
                }
                Piece::Setting(layer, address) => {
                    for layers in [&self.before, &self.after] {
                        if let Some((name, _)) = layers.parts(layer).get(address) {
                            files.insert(name.to_string());
                        }
                    }
                }
            }
        }
        files.into_iter().collect()
    }

    pub(crate) fn differences(&self) -> Vec<Difference> {
        self.changes.iter().map(|c| c.difference.clone()).collect()
    }

    /// The old state with these changes, or with all of them if none is named.
    pub(crate) fn with(&self, store: &Store, ids: &[String]) -> Result<Tree> {
        if let Some(gone) = ids
            .iter()
            .find(|id| !self.changes.iter().any(|c| c.id == **id))
        {
            return Err(Error::NoSuchChange(gone.clone()));
        }
        if ids.is_empty() || self.changes.iter().all(|c| ids.contains(&c.id)) {
            return Ok(self.new.clone());
        }
        self.compose(store, &self.pieces_of(ids), true)
    }

    fn pieces_of(&self, ids: &[String]) -> BTreeSet<&Piece> {
        let picked = self.changes.iter().filter(|c| ids.contains(&c.id));
        picked.flat_map(|c| &c.pieces).collect()
    }

    fn edit(&self, change: &Change) -> Edit {
        let mut hash = Sha256::new();
        let mut files = BTreeSet::new();
        for piece in &change.pieces {
            match piece {
                Piece::Setting(layer, address) => {
                    for (parts, tree) in [(&self.before, self.old), (&self.after, self.new)] {
                        let all = parts.parts(layer);
                        hash.update(format!("{:?}", all.get(address)));
                        if let Some((name, _)) = all.get(address) {
                            // take() moves the decoration of a value too. Fingerprint
                            // what it copies, including any comments and the file mode.
                            let text = parts.text(name);
                            let raw = take("", text, [address]);
                            hash.update(raw.as_deref().unwrap_or(text));
                            hash.update(format!("{:?}", tree.get(*name).map(|entry| entry.kind)));
                        }
                    }
                }
                Piece::Answers(name, app) => {
                    // Another app can get an answer in the same file meanwhile.
                    hash.update(name.bytes());
                    let both = self.answers.get(name).map(|both| [&both.old, &both.new]);
                    let lines = both.map(|both| both.map(|answers| answers.apps.get(app)));
                    hash.update(format!("{app:?}{lines:?}"));
                }
                Piece::Firefox(name, choice) => {
                    hash.update(name.bytes());
                    let both = self.firefox.get(name).map(|both| both.about(choice));
                    hash.update(both.unwrap_or_default());
                }
                Piece::File(name) => {
                    files.insert(name.to_string());
                    hash.update(name.bytes());
                    hash.update(format!("{:?}{:?}", self.old.get(name), self.new.get(name)));
                }
            }
        }
        Edit {
            id: change.id.clone(),
            key: change.difference.key.clone(),
            files,
            contents: hash.finalize().into(),
        }
    }

    fn compose(&self, store: &Store, picked: &BTreeSet<&Piece>, take_whole: bool) -> Result<Tree> {
        let mut tree = self.old.clone();
        let put = |tree: &mut Tree, name: &Name, entry: Option<&Entry>| {
            match entry {
                Some(entry) => tree.insert(name.clone(), entry.clone()),
                None => tree.remove(name),
            };
        };
        for piece in picked {
            if let Piece::File(name) = piece {
                put(&mut tree, name, self.new.get(name));
            }
        }
        for (name, both) in &self.answers {
            let apps = picked.iter().filter_map(|piece| match piece {
                Piece::Answers(file, app) if file == name => Some(app.as_str()),
                _ => None,
            });
            let apps: BTreeSet<&str> = apps.collect();
            if apps.is_empty() {
                continue;
            }
            // If nothing in it waits, it goes along to the last byte.
            if take_whole && apps.len() == both.differences().len() {
                put(&mut tree, name, self.new.get(name));
                continue;
            }
            let entry = self.entry_with(store, name, &both.with(&apps))?;
            put(&mut tree, name, entry.as_ref());
        }
        for (name, both) in &self.firefox {
            let choices = picked.iter().filter_map(|piece| match piece {
                Piece::Firefox(file, choice) if file == name => Some(choice),
                _ => None,
            });
            let choices: BTreeSet<&firefox::Choice> = choices.collect();
            if choices.is_empty() {
                continue;
            }
            if take_whole && both.is_all(&choices) {
                put(&mut tree, name, self.new.get(name));
                continue;
            }
            let entry = self.entry_with(store, name, &both.with(name, &choices)?)?;
            put(&mut tree, name, entry.as_ref());
        }
        for layer in self.layers() {
            let (before, after) = (self.before.parts(&layer), self.after.parts(&layer));
            let mine: Vec<&Address> = picked
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Setting(l, address) if *l == layer => Some(address),
                    _ => None,
                })
                .collect();
            if mine.is_empty() {
                continue;
            }
            // Which settings stay behind, by the files they are in.
            let mut waits = BTreeSet::new();
            for change in &self.changes {
                for piece in &change.pieces {
                    if let Piece::Setting(l, address) = piece
                        && *l == layer
                        && !picked.contains(piece)
                    {
                        waits.extend(before.get(address).map(|(name, _)| *name));
                        waits.extend(after.get(address).map(|(name, _)| *name));
                    }
                }
            }
            // From one file into the other, for as many settings as possible at once.
            let mut moves: BTreeMap<(Name, Option<Name>), Vec<&Address>> = BTreeMap::new();
            for address in mine {
                let there = after.get(address).map(|(name, _)| (*name).clone());
                let here = match (before.get(address), &there) {
                    (Some((name, _)), _) => (*name).clone(),
                    (None, Some(name)) if self.old.contains_key(name) => name.clone(),
                    _ => layer.entry(),
                };
                let from = there.or_else(|| Some(here.clone()));
                moves.entry((here, from)).or_default().push(address);
            }
            let mut texts: BTreeMap<Name, String> = BTreeMap::new();
            for ((here, from), addresses) in moves {
                let whole = from.as_ref() == Some(&here) && !waits.contains(&here);
                if take_whole && whole && self.after.is_settings(&here) {
                    // Nothing in this file waits, so it goes along to the last byte.
                    texts.insert(here.clone(), self.after.text(&here).into());
                    continue;
                }
                let old = texts
                    .get(&here)
                    .map_or_else(|| self.before.text(&here), String::as_str);
                let new = from.as_ref().map_or("", |name| self.after.text(name));
                let text =
                    take(old, new, addresses).ok_or_else(|| Error::NotAlone(here.to_string()))?;
                texts.insert(here, text);
            }
            for (name, text) in texts {
                let kind = if take_whole {
                    self.new.get(&name)
                } else {
                    None
                }
                .or(self.old.get(&name))
                .map(|e| e.kind);
                if self.new.get(&name).is_none() && text.trim().is_empty() {
                    tree.remove(&name);
                    continue;
                }
                let entry = Entry {
                    kind: kind.unwrap_or(Kind::File),
                    id: store.write(text.as_bytes())?,
                };
                tree.insert(name, entry);
            }
        }
        Ok(tree)
    }

    /// A file with this text. One without any isn't there.
    fn entry_with(&self, store: &Store, name: &Name, text: &str) -> Result<Option<Entry>> {
        if text.is_empty() {
            return Ok(None);
        }
        let there = self.new.get(name).or(self.old.get(name));
        Ok(Some(Entry {
            kind: there.map_or(Kind::File, |entry| entry.kind),
            id: store.write(text.as_bytes())?,
        }))
    }

    /// The new state without these changes, or without all if none is named.
    fn without(&self, store: &Store, ids: &[String]) -> Result<Tree> {
        if ids.is_empty() || self.changes.iter().all(|c| ids.contains(&c.id)) {
            return Ok(self.old.clone());
        }
        // The same differences, seen from the other side. The pieces are the same there, and the rows needn't be: what opens something in
        // Firefox on the way here has a row of its own, and goes with others on the way back.
        let back = Changes::between(store, self.new, self.old, None)?;
        back.compose(store, &self.pieces_of(ids), true)
    }

    /// Turns off the part of Firefox whose file goes away with these changes, although no version has it yet. **Without that, the next look at Firefox
    /// would bring the same file again.** Firefox itself keeps everything.
    fn leave_firefox_alone(
        &self,
        store: &Store,
        ids: &[String],
        computer: Option<&str>,
        tree: &mut Tree,
    ) -> Result<()> {
        for change in &self.changes {
            let which = match change.difference.key.as_str() {
                firefox::FIRST_SETTINGS => Switch::Settings,
                firefox::FIRST_BOOKMARKS => Switch::Bookmarks,
                _ => continue,
            };
            let Some(Piece::File(file)) = change.pieces.first() else {
                continue;
            };
            // Another computer looks at its own Firefox.
            let is_here = layers::computer_of(file).is_none_or(|of| Some(of.as_str()) == computer);
            let settings = beside(file, doma_firefox::SETTINGS);
            let Some(settings) = settings.filter(|_| is_here) else {
                continue;
            };
            let is_own = self.before.own.contains(&settings) || self.after.own.contains(&settings);
            if is_own || !ids.is_empty() && !ids.contains(&change.id) {
                continue;
            }
            let old = tree.get(&settings);
            let text = match old {
                Some(entry) => store.text(&settings, entry)?,
                None => String::new(),
            };
            let text = doma_firefox::turn(&text, which, false)
                .map_err(|_| Error::NotAlone(settings.to_string()))?;
            let entry = Entry {
                kind: old.map_or(Kind::File, |entry| entry.kind),
                id: store.write(text.as_bytes())?,
            };
            tree.insert(settings, entry);
        }
        Ok(())
    }
}

pub(crate) fn has_profile(tree: &Tree) -> bool {
    tree.contains_key(&Name::from(layers::ENTRY))
}

/// What a new profile is compared with: the same computers with nothing set up.
fn nothing(new: &Setups) -> Option<Setups> {
    let empty = serde_json::json!({
        "schema": new.common.schema,
        "name": new.common.name,
        "build": new.common.build,
    });
    let empty: Setup = serde_json::from_value(empty).ok()?;
    let computers = new.computers.keys();
    Some(Setups {
        computers: computers
            .map(|name| (name.clone(), empty.clone()))
            .collect(),
        common: empty,
    })
}

/// Whether a value names this file, seen from the file that the value is in.
fn names_file(value: &Json, from: &Name, file: &Name) -> bool {
    match value {
        Json::String(path) => beside(from, path).is_some_and(|name| name == *file),
        Json::Array(values) => values.iter().any(|v| names_file(v, from, file)),
        Json::Object(fields) => fields.values().any(|v| names_file(v, from, file)),
        _ => false,
    }
}

impl Turn<'_> {
    /// What the folder is compared with: the last version, or the one on a visit as it was put here.
    pub(crate) fn base(&self, store: &Store) -> Result<Tree> {
        match self.resolve(crate::repository::refs::PLACED)? {
            Some(placed) => store.tree(&placed),
            None => {
                let head = self.head()?;
                self.tree(store, head.as_ref())
            }
        }
    }

    /// What both trees say, if both can be read.
    pub(crate) fn between<'t>(
        &self,
        store: &Store,
        old: &'t Tree,
        new: &'t Tree,
    ) -> Result<Changes<'t>> {
        let after = self.load(store, new)?;
        if let (false, Ok(after)) = (has_profile(old), &after)
            && let Some(nothing) = nothing(&after.setups)
        {
            return Changes::between(store, old, new, Some((&nothing, &after.setups)));
        }
        let before = self.load(store, old)?;
        match (&before, &after) {
            (Ok(before), Ok(after)) => {
                Changes::between(store, old, new, Some((&before.setups, &after.setups)))
            }
            _ => Changes::between(store, old, new, None),
        }
    }

    /// Files that a setting still names stay, even if the change that removes them was picked.
    pub(crate) fn keep_named(
        &self,
        store: &Store,
        tree: &mut Tree,
        others: &[&Tree],
    ) -> Result<()> {
        // Which files are missing is only known once they are all there.
        let mut whole = tree.clone();
        for other in others {
            for (name, entry) in other.iter() {
                if !layers::is_file_of_owner(name) && !name.bytes().ends_with(b".toml") {
                    whole.entry(name.clone()).or_insert_with(|| entry.clone());
                }
            }
        }
        if whole.len() == tree.len() || crate::tree::file_and_folder(&whole).is_some() {
            return Ok(());
        }
        if let Ok(loaded) = self.load(store, &whole)? {
            for name in &loaded.assets {
                if let Some(entry) = whole.get(name) {
                    tree.entry(name.clone()).or_insert_with(|| entry.clone());
                }
            }
        }
        Ok(())
    }
}

impl Repository {
    /// What isn't committed, one entry for every click, in plain words.
    ///
    /// On a visit, these are the changes since it began. If the profile can't be read at the moment, for example because
    /// somebody is in the middle of editing it, the changes are still listed, by the names of their settings.
    pub fn uncommitted(&self) -> Result<Vec<Uncommitted>> {
        self.outstanding(|all| all.listed())
    }

    /// The two sides of each edit, including attached pictures.
    pub fn edits(&self) -> Result<Vec<Edit>> {
        self.outstanding(|all| all.changes.iter().map(|c| all.edit(c)).collect())
    }

    fn outstanding<T>(&self, list: impl FnOnce(&Changes<'_>) -> Vec<T>) -> Result<Vec<T>> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let old = turn.base(&store)?;
        let mut disk = turn.disk(&old)?;
        // Only settings are read. Everything else counts as a whole, however large it is.
        let settings: Vec<Name> = differing(&old, &disk.tree)
            .filter(|(name, _, new)| {
                name.bytes().ends_with(b".toml") || new.is_some_and(|e| e.kind == Kind::Link)
            })
            .map(|(name, _, _)| name.clone())
            .collect();
        disk.store(&store, settings.iter())?;
        let new = disk.tree;
        if old == new {
            return Ok(Vec::new());
        }
        Ok(list(&turn.between(&store, &old, &new)?))
    }

    /// These changes, or all of them, as a unified diff. Secrets are named, but their contents aren't shown: they are
    /// encrypted anyway.
    pub fn diff(&self, changes: &[String]) -> Result<String> {
        const DOING: &str = "compare your changes";
        let turn = self.turn()?;
        let store = turn.passing()?;
        let old = turn.base(&store)?;
        let mut disk = turn.disk(&old)?;
        let differing: Vec<Name> = differing(&old, &disk.tree)
            .map(|(n, _, _)| n.clone())
            .collect();
        disk.store(&store, differing.iter())?;
        let new = if changes.is_empty() {
            disk.tree
        } else {
            turn.between(&store, &old, &disk.tree)?
                .with(&store, changes)?
        };
        let (old, new) = (store.write_tree(&old)?, store.write_tree(&new)?);
        let diff = store
            .call(DOING)
            .args(["diff-tree", "-p", "-r", "--no-ext-diff", "--no-textconv"])
            .args([
                "--full-index",
                "--end-of-options",
                old.as_str(),
                new.as_str(),
            ])
            .run()?;
        Ok(String::from_utf8_lossy(&diff.stdout).into_owned())
    }

    /// Makes a version of these changes, or of all. The others stay where they are, uncommitted. Returns the version.
    ///
    /// Two changes in the same file can go into different versions. Without a message, the version is named after its
    /// changes. Files that change while this runs count as they were at the beginning.
    pub fn commit(&self, message: &str, changes: &[String]) -> Result<String> {
        self.make_commit(message, changes, None)
    }

    /// Recheck each value against the very snapshot that is committed. A staged
    /// file belongs to whoever staged it, even if only one setting overlaps.
    pub fn commit_edits(&self, edits: &[Edit]) -> Result<String> {
        self.make_commit("", &[], Some(edits))
    }

    fn make_commit(
        &self,
        message: &str,
        changes: &[String],
        edits: Option<&[Edit]>,
    ) -> Result<String> {
        let turn = self.turn()?;
        turn.not_visiting()?;
        turn.nothing_under_way()?;
        let branch = turn.branch()?;
        let head = turn.head()?;
        let store = turn.lasting()?;
        let old = turn.tree(&store, head.as_ref())?;
        let mut disk = turn.disk(&old)?;
        // Contents first, so that everything below is about the same moment.
        let differing: Vec<Name> = differing(&old, &disk.tree)
            .map(|(n, _, _)| n.clone())
            .collect();
        disk.store(&store, differing.iter())?;
        if disk.tree == old {
            return Err(Error::NothingToCommit);
        }
        // A broken version would be broken on every computer.
        turn.load(&store, &disk.tree)?.map_err(Error::broken)?;
        let all = turn.between(&store, &old, &disk.tree)?;
        let selected;
        let (changes, mut new) = if let Some(edits) = edits {
            let staged = turn.git().selected(crate::step::staged(turn.git())?);
            let mut pieces = BTreeSet::new();
            let mut ids = Vec::new();
            for change in &all.changes {
                if edits.contains(&all.edit(change))
                    && all.files_of(change).iter().all(|path| {
                        Name::new(path.as_bytes()).is_some_and(|n| staged.get(&n) == old.get(&n))
                    })
                {
                    pieces.extend(&change.pieces);
                    ids.push(change.id.clone());
                }
            }
            if ids.is_empty() {
                return Err(Error::NothingToCommit);
            }
            selected = ids;
            (selected.as_slice(), all.compose(&store, &pieces, false)?)
        } else {
            (changes, all.with(&store, changes)?)
        };
        if self.git.prefix.is_some() {
            let marker = Name::from("installation");
            if old.get(&marker) != disk.tree.get(&marker)
                && (!disk.tree.contains_key(&marker)
                    || ["installation", "hardware.toml", "secrets/keys.toml"]
                        .iter()
                        .map(|n| Name::from(*n))
                        .any(|n| new.get(&n) != disk.tree.get(&n)))
            {
                return Err(Error::PushRefused(
                    "Commit this installation, its hardware and its keys together.".into(),
                ));
            }
        }
        if new != disk.tree {
            turn.keep_named(&store, &mut new, &[&old])?;
            if let Err(problems) = turn.load(&store, &new)? {
                return Err(Error::Needs(problems));
            }
        }
        if new == old {
            return Err(Error::NothingToCommit);
        }
        let message = match message.trim() {
            "" => {
                let picked = all.listed().into_iter();
                let picked = picked.filter(|c| changes.is_empty() || changes.contains(&c.id));
                suggested(&picked.map(|c| c.difference).collect::<Vec<_>>())
            }
            message => message.into(),
        };
        let tree = store.write_in(&new, head.as_ref())?;
        let commit = turn.write_commit(&store, &tree, head.iter(), &message)?;
        let step = Step::default().advance(&branch, head, commit.clone());
        turn.run(&store, &disk, &step)?;
        Ok(commit.to_string())
    }

    /// Takes these uncommitted changes back out of the profile. The state before stays on the timeline as a version of
    /// its own, so nothing is lost. Returns that version.
    ///
    /// If one of them is a file about Firefox that no version has yet, `firefox.toml` says afterwards that Doma leaves this part of it alone.
    pub fn undo(&self, changes: &[String]) -> Result<String> {
        let turn = self.turn()?;
        let store = turn.lasting()?;
        let (head, disk, new, undone) = self.undone(&turn, &store, changes)?;
        let message = format!("Before you undid \"{undone}\"");
        let (saved, step) = turn.save_local(&store, &disk.tree, head.as_ref(), &message)?;
        turn.run(&store, &disk, &step.files(&disk.tree, &new))?;
        Ok(saved.to_string())
    }

    /// What [`Repository::undo`] would make of the files about Firefox. Changes nothing.
    pub fn if_undone(&self, changes: &[String]) -> Result<Moved> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let (_, disk, new, _) = self.undone(&turn, &store, changes)?;
        Ok(Moved::between(&store, &disk.tree, &new, turn.computer()))
    }

    /// The last version, the folder as it is, the same without these changes, and what they are called.
    fn undone(
        &self,
        turn: &Turn,
        store: &Store,
        changes: &[String],
    ) -> Result<(Option<Id>, Disk, Tree, String)> {
        turn.not_visiting()?;
        turn.nothing_under_way()?;
        let head = turn.head()?;
        let old = turn.tree(store, head.as_ref())?;
        let mut disk = turn.disk(&old)?;
        let differing: Vec<Name> = differing(&old, &disk.tree)
            .map(|(n, _, _)| n.clone())
            .collect();
        disk.store(store, differing.iter())?;
        let all = turn.between(store, &old, &disk.tree)?;
        if all.is_empty() {
            return Err(Error::NothingToCommit);
        }
        // An unknown change is noticed here, with the right words.
        all.with(store, changes)?;
        let mut new = all.without(store, changes)?;
        all.leave_firefox_alone(store, changes, turn.computer(), &mut new)?;
        if self.git.prefix.is_some()
            && old.get(&Name::from("installation")) != disk.tree.get(&Name::from("installation"))
            && ["installation", "hardware.toml", "secrets/keys.toml"]
                .iter()
                .map(|n| Name::from(*n))
                .any(|n| new.get(&n) != disk.tree.get(&n))
        {
            return Err(Error::PushRefused("The installation ID, hardware and keys belong to this installation. They cannot be undone.".into()));
        }
        turn.keep_named(store, &mut new, &[&old, &disk.tree])?;
        if let (Ok(_), Err(problems)) = (turn.load(store, &disk.tree)?, turn.load(store, &new)?) {
            return Err(Error::Needs(problems));
        }
        // By its name, the owner knows which state this is. There can be many.
        let listed = all.listed().into_iter();
        let undone = listed.filter(|c| changes.is_empty() || changes.contains(&c.id));
        let undone = suggested(&undone.map(|c| c.difference).collect::<Vec<_>>());
        Ok((head, disk, new, undone))
    }
}

/// A message made of the changes themselves: "Blender installed" or "Blender installed and 2 more".
/// Without the folders and the apps in it, because others can read the names of versions.
fn for_a_message(change: &Difference) -> &str {
    match change.key == protected::KEY {
        true => protected::NAME,
        false => firefox::for_a_message(change).unwrap_or_else(|| answers::for_a_message(change)),
    }
}

fn suggested(changes: &[Difference]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for change in changes {
        let name = for_a_message(change);
        // All settings of Firefox have one name, so they count once.
        if firefox::for_a_message(change).is_none() || !names.contains(&name) {
            names.push(name);
        }
    }
    match &names[..] {
        [] => "Changes".into(),
        [one] => one.to_string(),
        [one, more @ ..] => format!("{one} and {} more", more.len()),
    }
}
