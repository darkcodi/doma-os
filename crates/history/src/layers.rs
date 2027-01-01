//! Which settings file belongs to whom: what all computers have in common, and what is different on one of them.

use crate::error::Result;
use crate::parts::{self, Address, Parts};
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const ENTRY: &str = "doma.toml";
pub(crate) const LOCK: &str = "flake.lock";
pub(crate) const KEYS: &str = "secrets/keys.toml";

/// A group of files that count as one: a setting may move from one to the other without having changed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Layer {
    /// `doma.toml` and what it imports.
    All,
    /// `hosts/<name>/doma.toml` and what it imports.
    Computer(String),
    /// `hosts/<name>/hardware.toml`.
    Hardware(String),
    LocalHardware(String),
}

impl Layer {
    /// The file that new settings go into.
    pub(crate) fn entry(&self) -> Name {
        let path = match self {
            Layer::All => ENTRY.into(),
            Layer::Computer(name) => format!("hosts/{name}/{ENTRY}"),
            Layer::LocalHardware(_) => "hardware.toml".into(),
            Layer::Hardware(name) => format!("hosts/{name}/hardware.toml"),
        };
        Name::from(path.as_str())
    }

    pub(crate) fn computer(&self) -> Option<&str> {
        match self {
            Layer::All => None,
            Layer::Computer(name) | Layer::Hardware(name) | Layer::LocalHardware(name) => {
                Some(name)
            }
        }
    }
}

/// The settings files of one version, in the order in which they are read.
#[derive(Debug, Default)]
pub(crate) struct Layers {
    pub files: BTreeMap<Layer, Vec<Name>>,
    pub texts: BTreeMap<Name, String>,
    parts: BTreeMap<Name, Parts>,
    /// Files that aren't TOML at the moment. They can only be taken as a whole.
    pub unreadable: BTreeSet<Name>,
    /// Files of the owner's own that are called like [one of Firefox](is_firefox), whether they are there or not. A settings file imports them, so
    /// they are settings files, too. **What somebody has chosen in Firefox is never in one of these.**
    pub own: BTreeSet<Name>,
}

/// A setting and the file it is in.
pub(crate) type Place<'l> = (&'l Name, &'l Json);

impl Layers {
    pub(crate) fn of(store: &Store, tree: &Tree) -> Result<Layers> {
        let mut own = BTreeSet::new();
        loop {
            let layers = Layers::with(store, tree, &own)?;
            // Nearly always at once. An own one can import another one.
            if layers.own == own {
                return Ok(layers);
            }
            own = layers.own;
        }
    }

    /// `own` are those that are known so far. What is chosen in Firefox can be long, so nobody reads it for nothing.
    fn with(store: &Store, tree: &Tree, own: &BTreeSet<Name>) -> Result<Layers> {
        let toml: Vec<(&Name, &Entry)> = tree
            .iter()
            .filter(|(name, entry)| {
                name.bytes().ends_with(b".toml")
                    && entry.kind != Kind::Link
                    && may_be_settings(name)
                    && (!is_firefox(name) || own.contains(name))
            })
            .collect();
        let ids: Vec<&Id> = toml.iter().map(|(_, e)| &e.id).collect();
        let mut all: BTreeMap<&Name, String> = BTreeMap::new();
        let mut layers = Layers {
            own: own.clone(),
            ..Layers::default()
        };
        for ((name, _), bytes) in toml.iter().zip(store.read(&ids)?) {
            match String::from_utf8(bytes) {
                Ok(text) => {
                    all.insert(name, text);
                }
                Err(_) => {
                    layers.unreadable.insert((*name).clone());
                }
            }
        }

        let computers: BTreeSet<String> = tree.keys().filter_map(computer_of).collect();
        layers.follow(Layer::All, &all);
        if let Some((_, name)) = doma_profile::host_of(&store.git.work) {
            layers.follow(Layer::LocalHardware(name.into()), &all);
        }
        for computer in computers {
            layers.follow(Layer::Computer(computer.clone()), &all);
            layers.follow(Layer::Hardware(computer), &all);
        }
        Ok(layers)
    }

    /// Reads the first file of a layer and everything it imports.
    fn follow(&mut self, layer: Layer, all: &BTreeMap<&Name, String>) {
        let mut waiting = vec![layer.entry()];
        let mut files = Vec::new();
        while let Some(name) = waiting.pop() {
            let Some(text) = all.get(&name).filter(|_| !files.contains(&name)) else {
                continue;
            };
            match parts::parts(text) {
                Some(parts) => {
                    self.parts.insert(name.clone(), parts);
                    self.texts.insert(name.clone(), text.clone());
                    // The last one is taken first, so they wait in the opposite order.
                    let imports = parts::imports(text).into_iter().rev();
                    let imports = imports.filter_map(|path| beside(&name, &path));
                    let imports: Vec<Name> = imports.collect();
                    let own = imports.iter().filter(|name| is_firefox(name));
                    self.own.extend(own.cloned());
                    waiting.extend(imports);
                    files.push(name);
                }
                None => {
                    self.unreadable.insert(name);
                }
            }
        }
        if !files.is_empty() {
            self.files.insert(layer, files);
        }
    }

    /// Every setting of a layer. If two files hold the same one, the first counts.
    pub(crate) fn parts(&self, layer: &Layer) -> BTreeMap<&Address, Place<'_>> {
        let mut found = BTreeMap::new();
        for name in self.files.get(layer).into_iter().flatten() {
            for (address, value) in self.parts.get(name).into_iter().flatten() {
                found.entry(address).or_insert((name, value));
            }
        }
        found
    }

    pub(crate) fn is_settings(&self, name: &Name) -> bool {
        self.texts.contains_key(name)
    }

    pub(crate) fn text(&self, name: &Name) -> &str {
        self.texts.get(name).map_or("", String::as_str)
    }
}

/// `path`, as a file names it, seen from the root. `None` if it leads out of the profile.
pub(crate) fn beside(file: &Name, path: &str) -> Option<Name> {
    let folder = file.above().next();
    let mut whole: Vec<&str> = match &folder {
        Some(folder) => folder.as_str()?.split('/').collect(),
        None => Vec::new(),
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                whole.pop()?;
            }
            part => whole.push(part),
        }
    }
    Name::new(whole.join("/"))
}

/// The computer that a file under `hosts/` belongs to.
pub(crate) fn computer_of(name: &Name) -> Option<String> {
    let mut parts = name.as_str()?.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("hosts"), Some(computer), Some(_)) => Some(computer.into()),
        _ => None,
    }
}

/// The path inside a computer's own folder, or the whole one for a file that all have in common.
fn inside(name: &Name) -> &[u8] {
    match name.bytes().strip_prefix(b"hosts/") {
        Some(rest) => {
            let slash = rest.iter().position(|&b| b == b'/');
            slash.map_or(rest, |slash| &rest[slash + 1..])
        }
        None => name.bytes(),
    }
}

/// `secrets/keys.toml` says who can read the secrets, which is no setting of the desktop.
fn may_be_settings(name: &Name) -> bool {
    !is_file_of_owner(name) && !is_secret(name)
}

/// A file from the home folder, as it is.
pub(crate) fn is_file_of_owner(name: &Name) -> bool {
    inside(name).starts_with(b"home/")
}

/// A photo of the owner's own, for all computers or for one. No setting names it: see `doma_profile::PHOTO`.
pub(crate) fn is_photo(name: &Name) -> bool {
    inside(name) == doma_profile::PHOTO.as_bytes()
}

/// What each app may do on a computer. No setting names it: see `answers.rs`.
pub(crate) fn is_answers(name: &Name) -> bool {
    inside(name) == crate::answers::ANSWERS.as_bytes()
}

/// Which files only some programs may open on a computer. No setting names it: see `protected.rs`.
pub(crate) fn is_protected(name: &Name) -> bool {
    inside(name) == crate::protected::PROTECTED.as_bytes()
}

/// What somebody has chosen in Firefox, or the bookmarks there: see `firefox.rs`. It goes by the name alone, so look at [`Layers::own`], too.
pub(crate) fn is_firefox(name: &Name) -> bool {
    inside(name) == doma_firefox::SETTINGS.as_bytes() || is_bookmarks(name)
}

pub(crate) fn is_bookmarks(name: &Name) -> bool {
    inside(name) == doma_firefox::BOOKMARKS.as_bytes()
}

/// Everything in a `secrets/`, encrypted files from the home folder included.
pub(crate) fn is_secret(name: &Name) -> bool {
    inside(name).starts_with(b"secrets/")
}

/// Where a file from the home folder can be: as it is, encrypted, or as a symbolic link whose target is encrypted.
const FORMS: [(&[u8], &[u8]); 3] = [
    (b"home/", b""),
    (b"secrets/home/", b".age"),
    (b"secrets/links/", b".age"),
];

/// The path in the home folder, encrypted or not.
pub(crate) fn home_bytes(name: &Name) -> Option<&[u8]> {
    let inside = inside(name);
    FORMS
        .iter()
        .find_map(|(before, after)| inside.strip_prefix(*before)?.strip_suffix(*after))
}

/// `~/test.txt` for a file from the home folder, encrypted or not.
pub(crate) fn home_path(name: &Name) -> Option<String> {
    Some(format!("~/{}", Name::new(home_bytes(name)?)?))
}

/// An encrypted file that says where a symbolic link leads.
pub(crate) fn is_encrypted_link(name: &Name) -> bool {
    inside(name).starts_with(FORMS[2].0)
}

/// The other places where the same file from the home folder can be: encrypted or not, for all computers or only for
/// `computer`.
pub(crate) fn other_places(name: &Name, computer: Option<&str>) -> Vec<Name> {
    let Some(path) = home_bytes(name) else {
        return Vec::new();
    };
    let folder = |of: Option<&str>| of.map_or(String::new(), |of| format!("hosts/{of}/"));
    let of = computer_of(name);
    let mut folders = vec![folder(of.as_deref())];
    match (&of, computer) {
        (None, Some(_)) => folders.push(folder(computer)),
        (Some(of), Some(computer)) if of == computer => folders.push(folder(None)),
        _ => {}
    }
    folders
        .iter()
        .flat_map(|folder| {
            FORMS.map(|(before, after)| [folder.as_bytes(), before, path, after].concat())
        })
        .filter_map(Name::new)
        .filter(|other| other != name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_seen_from_the_file_that_names_them() {
        let from = |file: &str, path: &str| beside(&Name::from(file), path).map(|n| n.to_string());
        assert_eq!(from("doma.toml", "a.toml").as_deref(), Some("a.toml"));
        assert_eq!(
            from("hosts/x/doma.toml", "assets/b.jpg").as_deref(),
            Some("hosts/x/assets/b.jpg")
        );
        assert_eq!(
            from("hosts/x/doma.toml", "../../assets/./b.jpg").as_deref(),
            Some("assets/b.jpg")
        );
        for out in ["../a.toml", "a/../../b", "", "."] {
            assert_eq!(from("doma.toml", out), None, "{out}");
        }
    }

    #[test]
    fn files_know_where_they_come_from() {
        let home = |name: &str| home_path(&Name::from(name));
        assert_eq!(home("home/a/b.txt").as_deref(), Some("~/a/b.txt"));
        assert_eq!(home("hosts/x/home/a").as_deref(), Some("~/a"));
        assert_eq!(
            home("secrets/home/.aws/credentials.age").as_deref(),
            Some("~/.aws/credentials")
        );
        assert_eq!(home("hosts/x/secrets/home/a.age").as_deref(), Some("~/a"));
        assert_eq!(home("secrets/links/a.age").as_deref(), Some("~/a"));
        for other in [
            "secrets/wifi.age",
            "assets/home/a",
            "hosts/home/doma.toml",
            "homes/a",
        ] {
            assert_eq!(home(other), None, "{other}");
        }
        assert!(!may_be_settings(&Name::from("home/doma.toml")));
        assert!(!may_be_settings(&Name::from("secrets/keys.toml")));
        assert!(may_be_settings(&Name::from("hosts/x/doma.toml")));
    }

    #[test]
    fn one_file_can_be_in_several_places() {
        let others = |name: &str, computer: Option<&str>| -> Vec<String> {
            let others = other_places(&Name::from(name), computer);
            others.iter().map(Name::to_string).collect()
        };
        assert_eq!(
            others("home/a", Some("x")),
            [
                "secrets/home/a.age",
                "secrets/links/a.age",
                "hosts/x/home/a",
                "hosts/x/secrets/home/a.age",
                "hosts/x/secrets/links/a.age"
            ]
        );
        assert_eq!(others("hosts/x/home/a", Some("x")).len(), 5);
        assert_eq!(
            others("hosts/y/secrets/home/a.age", Some("x")),
            ["hosts/y/home/a", "hosts/y/secrets/links/a.age"]
        );
        assert!(others("assets/a", Some("x")).is_empty());
    }
}
