//! The small flake that Nix evaluates (docs/DECISIONS.md, "No code in a profile").
//!
//! A flake is a program, and a profile may come from anyone. So **no text of a profile ever becomes Nix code**: the
//! `flake.nix` written here is a constant, the same for every profile. What differs is data beside it, which the Doma
//! build reads with `builtins.fromJSON`:
//!
//! ```text
//! flake.nix       always the same
//! flake.lock      which Doma build it is, and every other version, each pinned
//! setup.json      the checked profile for one computer
//! snapshot.json   the list of everything the snapshot's ID covers
//! hardware.json   {"computer": its name, "hardware": its hardware settings}
//! assets/ …       files the setup names, at the paths it names
//! secrets/ …      encrypted passwords for services, with a list in secrets.json. Only if there are any
//! apps-apart      empty. Only if the system is made without the set of its apps
//! ```
//!
//! Even the address of the Doma build isn't in the code. The flake has one input with a fixed name, and only the lock
//! file says what that name stands for.
//!
//! Everyone who builds a system uses this folder. The same snapshot and hardware settings give the same bytes, and so
//! the same system: what the profile service has built is what the activation helper finds, as long as both say the same
//! about the [`Apps`].

use crate::error::{Error, Result};
use crate::{files, nar};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use doma_profile::Hardware;
use doma_snapshot::DOMA_SOURCE;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The whole program. Nothing is ever put into it.
pub const FLAKE_NIX: &str = include_str!("flake.nix");

/// Where the flake has the complete system.
pub const SYSTEM: &str = "nixosConfigurations.doma.config.system.build.toplevel";

/// The name of the only input.
const INPUT: &str = "doma";
const LOCK: &str = "flake.lock";
const SECRETS: &str = "secrets";
/// The list in the folder with the passwords, as `doma_secrets::Secrets::for_agenix` names it.
const SECRETS_LIST: &str = "secrets.json";
/// Says that the set of apps is made beside the system.
const APART: &str = "apps-apart";
/// Names in the folder that are the generator's own.
pub(crate) const SERVER: &str = "folder-server";
const OWN: [&str; 8] = [
    "flake.nix",
    LOCK,
    "hardware.json",
    SECRETS,
    APART,
    SERVER,
    crate::folder::PROGRAM_DIR,
    crate::folder::BOOT_INPUTS,
];
/// Where a lock file says that the frozen source of a Doma build is. Nobody looks there: it is in the store by then.
const FROZEN: &str = "/doma-source";

/// The computer a system is for. Approved together with the snapshot, and not part of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Machine {
    /// Its name in the profile, which is also its name in the network.
    pub computer: String,
    pub hardware: Hardware,
}

impl Machine {
    /// Reads what [`Machine::to_json`] wrote, and checks what would otherwise fail much later.
    pub fn from_json(text: &[u8]) -> Result<Machine> {
        let odd =
            |why: String| Error::refused(format!("The hardware settings can't be used: {why}"));
        let machine: Machine = serde_json::from_slice(text).map_err(|e| odd(e.to_string()))?;
        let name = machine.computer.as_bytes();
        let fine = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-';
        if name.is_empty()
            || name.len() > 63
            || !name.iter().all(fine)
            || name.starts_with(b"-")
            || name.ends_with(b"-")
        {
            return Err(odd(format!(
                "{:?} can't be the name of a computer. Use small letters, digits and dashes.",
                machine.computer
            )));
        }
        let platform = &machine.hardware.platform;
        if !matches!(platform.as_str(), "x86_64-linux" | "aarch64-linux") {
            return Err(odd(format!(
                "platform is {platform:?}. Doma runs on \"x86_64-linux\" and \"aarch64-linux\"."
            )));
        }
        Ok(machine)
    }

    /// As the Doma build reads it, and as the activation helper takes it. The same settings give the same bytes.
    ///
    /// Only the main display is needed before the session starts.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        let mut machine = self.clone();
        machine.hardware.for_startup();
        serde_json::to_vec(&machine).map_err(|error| Error::failed(error.to_string()))
    }
}

/// Passwords for services, such as those of Wi-Fi networks, encrypted for this computer. agenix opens them when the
/// system starts.
///
/// They aren't in the snapshot, because an older version of the profile works with the passwords of today. But the system
/// has them, so they are approved together with it and count in the ID of what was prepared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Passwords {
    /// Where root finds this computer's key while the system starts.
    identity: String,
    /// The encrypted content of each, by its name, in base64.
    secrets: BTreeMap<String, String>,
}

impl Passwords {
    /// Reads the folder that `doma_secrets::Secrets::for_agenix` has filled.
    pub fn read(folder: &Path) -> Result<Passwords> {
        #[derive(Deserialize)]
        struct List {
            identity: String,
            secrets: BTreeMap<String, String>,
        }
        let place = folder.join(SECRETS_LIST);
        let text = std::fs::read(&place).map_err(|error| Error::io(&place, error))?;
        let list: List = serde_json::from_slice(&text)
            .map_err(|error| Error::failed(format!("{}: {error}", place.display())))?;
        let mut secrets = BTreeMap::new();
        for (name, file) in list.secrets {
            let place = folder.join(file);
            let bytes = std::fs::read(&place).map_err(|error| Error::io(&place, error))?;
            secrets.insert(name, BASE64.encode(bytes));
        }
        let passwords = Passwords {
            identity: list.identity,
            secrets,
        };
        passwords.contents()?;
        Ok(passwords)
    }

    /// Reads what [`Passwords::to_json`] wrote, and checks all of it.
    pub fn from_json(text: &[u8]) -> Result<Passwords> {
        let passwords: Passwords =
            serde_json::from_slice(text).map_err(|error| odd_passwords(&error.to_string()))?;
        passwords.contents()?;
        Ok(passwords)
    }

    /// As the activation helper takes them. The same passwords give the same bytes.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|error| Error::failed(error.to_string()))
    }

    /// Without any, a system is the same as if nobody had mentioned passwords.
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    pub fn has(&self, name: &str) -> bool {
        self.secrets.contains_key(name)
    }

    /// The encrypted files by their names, all of them checked.
    ///
    /// agenix puts the name of a password and the place of the key into a script that root runs, just as they are. So
    /// both may only hold characters that mean nothing there. And whatever is written here can be read by everyone
    /// later, so it has to be encrypted.
    fn contents(&self) -> Result<Vec<(&str, Vec<u8>)>> {
        let plain = |text: &str, also: &[u8]| {
            let fine = |byte: u8| byte.is_ascii_alphanumeric() || also.contains(&byte);
            !text.is_empty() && text.bytes().all(fine)
        };
        if self.is_empty() {
            return Ok(Vec::new());
        }
        let place = Path::new(&self.identity);
        let straight = place
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
        if !(place.is_absolute() && straight && plain(&self.identity, b"/._-")) {
            return Err(odd_passwords(&format!(
                "{:?} can't be the place of a key",
                self.identity
            )));
        }
        let mut contents = Vec::new();
        for (name, encrypted) in &self.secrets {
            if !plain(name, b"._-") || name.starts_with(['.', '-']) || name.len() > 100 {
                return Err(odd_passwords(&format!(
                    "{name:?} can't be the name of one. Use letters, digits, dots, dashes and underscores"
                )));
            }
            let bytes = BASE64
                .decode(encrypted)
                .map_err(|error| odd_passwords(&format!("{name}: {error}")))?;
            if !bytes.starts_with(b"age-encryption.org/v1\n") {
                return Err(odd_passwords(&format!("{name} isn't encrypted")));
            }
            contents.push((name.as_str(), bytes));
        }
        Ok(contents)
    }

    /// Writes them as the Doma build reads them.
    fn write(&self, into: &Path) -> Result<()> {
        files::new_folder(into)?;
        let mut names = Map::new();
        for (name, bytes) in self.contents()? {
            let file = format!("{name}.age");
            files::write_new(&into.join(&file), &bytes)?;
            names.insert(name.to_owned(), file.into());
        }
        let list = json!({"identity": self.identity, "secrets": names, "locked": []});
        files::write_new(&into.join(SECRETS_LIST), list.to_string().as_bytes())?;
        files::settle(into)
    }
}

fn odd_passwords(why: &str) -> Error {
    Error::refused(format!("The stored passwords can't be used: {why}."))
}

/// Where the set of apps of a system is: all apps of the profile that aren't a part of the system itself.
///
/// An older Doma build doesn't know the difference. Its systems have all apps in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apps {
    /// In the system, which works by itself: for an installation and an image.
    Inside,
    /// Beside it. The system stays the same whatever apps there are, and the profile service makes the set. For every
    /// system that this computer switches to.
    Apart,
}

/// A folder that Nix can evaluate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flake {
    folder: PathBuf,
    source: Option<PathBuf>,
}

impl Flake {
    /// Writes the flake for a snapshot into the new folder `into`. `snapshot` is the folder of one that was checked,
    /// as [`doma_snapshot::Snapshot::open`] does.
    ///
    /// Without a `machine`, there is no `hardware.json`. That is for a preview, which runs on hardware of its own.
    pub fn write(
        snapshot: &Path,
        machine: Option<&Machine>,
        apps: Apps,
        into: &Path,
    ) -> Result<Flake> {
        Flake::write_with(snapshot, machine, None, apps, into)
    }

    /// The same with the passwords of this computer. A preview never gets any.
    pub fn write_with(
        snapshot: &Path,
        machine: Option<&Machine>,
        passwords: Option<&Passwords>,
        apps: Apps,
        into: &Path,
    ) -> Result<Flake> {
        let source = snapshot.join(DOMA_SOURCE);
        let source = source.is_dir().then_some(source);
        let lock = lock(snapshot, source.as_deref())?;
        files::new_folder(into)?;
        for entry in std::fs::read_dir(snapshot).map_err(|error| Error::io(snapshot, error))? {
            let name = entry
                .map_err(|error| Error::io(snapshot, error))?
                .file_name();
            // The source of the Doma build goes into the Nix store by itself. Otherwise every change of the profile
            // would be a change of that source as well, and compile Doma again.
            if name != DOMA_SOURCE && !OWN.iter().any(|own| name == *own) {
                files::copy_new(&snapshot.join(&name), &into.join(&name))?;
            }
        }
        if let Some(machine) = machine {
            files::write_new(&into.join("hardware.json"), &machine.to_json()?)?;
        }
        if let Some(passwords) = passwords.filter(|passwords| !passwords.is_empty()) {
            passwords.write(&into.join(SECRETS))?;
        }
        if apps == Apps::Apart {
            files::write_new(&into.join(APART), b"")?;
        }
        files::write_new(&into.join(LOCK), &lock)?;
        files::write_new(&into.join("flake.nix"), FLAKE_NIX.as_bytes())?;
        files::settle(into)?;
        Ok(Flake {
            folder: into.to_owned(),
            source,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The source of the Doma build, if the snapshot brings it. It has to be in the Nix store before the flake is
    /// evaluated, under the name `source`. [`crate::nix::Nix`] takes care of that.
    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }
}

/// `path:` and the folder, with everything escaped that means something in an address.
pub(crate) fn address(folder: &Path) -> Result<String> {
    let text = folder.to_str().filter(|text| text.starts_with('/'));
    let text = text
        .ok_or_else(|| Error::failed(format!("Nix can't use the folder {}.", folder.display())))?;
    let mut address = String::from("path:");
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                address.push(byte as char);
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    Ok(address)
}

/// Puts the lock file together, so that it fits the constant flake and leaves nothing to look up.
///
/// In a lock file, `original` is the address someone once wrote, and `locked` is what it stood for. Only `locked`
/// decides what is built. `original` has to be the address in the flake, or Nix would look the input up again.
fn lock(snapshot: &Path, source: Option<&Path>) -> Result<Vec<u8>> {
    let profile = Lock::read(&snapshot.join(LOCK))?;
    let lock = match source {
        None => profile.ok_or_else(|| {
            Error::refused(
                "This version has no flake.lock, so nothing says which packages it uses. Look for updates once, and \
                 Doma writes one.",
            )
        })?,
        Some(source) => {
            let own = Lock::read(&source.join(LOCK))?;
            // The profile pins the versions, unless its lock file was written for a build with other inputs. Then the
            // versions count that the build itself brings.
            let mut lock = match (profile, own) {
                (Some(profile), Some(own)) if profile.fits(&own) => profile,
                (_, Some(own)) => own.into_input(),
                (Some(profile), None) => profile,
                (None, None) => {
                    return Err(Error::refused(
                        "Neither this version nor its Doma build has a flake.lock, so nothing says which packages it \
                         uses.",
                    ));
                }
            };
            // The frozen source is in the store by the time Nix needs it, and is found by its hash.
            let hash = nar::hash(source)?;
            lock.build_mut()?.insert(
                "locked".into(),
                json!({"lastModified": 1, "narHash": hash, "path": FROZEN, "type": "path"}),
            );
            lock
        }
    };
    let lock = lock.finish(source.is_some())?;
    // What was reviewed is the build that the snapshot says it is for.
    doma_snapshot::check_build(snapshot).map_err(|error| Error::refused(error.to_string()))?;
    Ok(lock)
}

/// The profile can move to newer packages independently of Doma. The helper
/// itself wrote both frozen source pins, hashing the whole tree, including
/// Doma's own flake.lock and all Cargo inputs.
pub(crate) fn same_frozen_source(installed: &[u8], next: &[u8]) -> bool {
    fn pin(bytes: &[u8]) -> Option<Value> {
        let lock = Lock::parse(bytes).ok()?;
        let locked = &lock.nodes.get(lock.build().ok()?)?["locked"];
        let hash = locked["narHash"].as_str()?.strip_prefix("sha256-")?;
        (locked["type"] == "path"
            && locked["path"] == FROZEN
            && BASE64.decode(hash).ok()?.len() == 32)
            .then(|| locked.clone())
    }
    pin(installed).is_some_and(|source| pin(next).as_ref() == Some(&source))
}

/// A lock file in the format of Nix: a graph of inputs, each a node with a name.
struct Lock {
    nodes: Map<String, Value>,
    root: String,
}

fn odd_lock(why: &str) -> Error {
    Error::refused(format!("The flake.lock of this version {why}."))
}

impl Lock {
    fn read(place: &Path) -> Result<Option<Lock>> {
        match std::fs::read(place) {
            Ok(text) => Lock::parse(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::io(place, error)),
        }
    }

    fn parse(text: &[u8]) -> Result<Lock> {
        let mut lock: Value = serde_json::from_slice(text)
            .map_err(|error| odd_lock(&format!("can't be read: {error}")))?;
        if lock["version"] != 7 {
            return Err(odd_lock("has a format that this Doma doesn't know"));
        }
        let root = lock["root"].as_str().unwrap_or_default().to_owned();
        match lock["nodes"].take() {
            Value::Object(nodes) if nodes.contains_key(&root) => Ok(Lock { nodes, root }),
            _ => Err(odd_lock("names no versions")),
        }
    }

    /// The name of the node that stands for the Doma build.
    fn build(&self) -> Result<&str> {
        self.nodes[&self.root]["inputs"][INPUT]
            .as_str()
            .ok_or_else(|| odd_lock("doesn't say which Doma build it is for"))
    }

    fn build_mut(&mut self) -> Result<&mut Map<String, Value>> {
        let build = self.build()?.to_owned();
        let node = self.nodes.get_mut(&build).and_then(Value::as_object_mut);
        node.ok_or_else(|| odd_lock("doesn't say which Doma build it is for"))
    }

    /// Whether this lock file of a profile pins just what a Doma build with the lock file `own` asks for.
    fn fits(&self, own: &Lock) -> bool {
        let Ok(build) = self.build() else {
            return false;
        };
        let (Some(here), Some(there)) = (self.nodes.get(build), own.nodes.get(&own.root)) else {
            return false;
        };
        let none = Map::new();
        let here = here["inputs"].as_object().unwrap_or(&none);
        let there = there["inputs"].as_object().unwrap_or(&none);
        let asked = |lock: &Lock, input: &Value| {
            let node = input.as_str().and_then(|name| lock.nodes.get(name));
            node.map(|node| node["original"].clone())
        };
        here.len() == there.len()
            && there.iter().all(|(name, input)| {
                here.get(name)
                    .is_some_and(|other| asked(self, other) == asked(own, input))
            })
    }

    /// The lock file of a Doma build, turned into one for a flake that has this build as its only input.
    fn into_input(mut self) -> Lock {
        let free = |wanted: &str| {
            let mut name = wanted.to_owned();
            while self.nodes.contains_key(&name) {
                name.push('_');
            }
            name
        };
        let root = free("root");
        // Its former root becomes the build. Paths of inputs start at the root, so they get one step longer.
        for node in self.nodes.values_mut() {
            let inputs = node.get_mut("inputs").and_then(Value::as_object_mut);
            let paths = inputs.into_iter().flat_map(Map::values_mut);
            for path in paths.filter_map(Value::as_array_mut) {
                path.insert(0, INPUT.into());
            }
            if let Some(parent) = node.get_mut("parent").and_then(Value::as_array_mut) {
                parent.insert(0, INPUT.into());
            }
        }
        self.nodes
            .insert(root.clone(), json!({"inputs": {INPUT: self.root}}));
        Lock {
            nodes: self.nodes,
            root,
        }
    }

    /// `frozen` says that the Doma build comes from the snapshot, and that its node was written here.
    fn finish(mut self, frozen: bool) -> Result<Vec<u8>> {
        let build = self.build()?.to_owned();
        self.build_mut()?
            .insert("original".into(), json!({"id": INPUT, "type": "indirect"}));
        self.nodes
            .insert(self.root.clone(), json!({"inputs": {INPUT: &build}}));
        for (name, node) in &self.nodes {
            if *name == self.root {
                continue;
            }
            if !(frozen && *name == build) && is_on_this_computer(node) {
                return Err(odd_lock(&format!(
                    "takes {name:?} from a folder or file on this computer. Use an address on the web"
                )));
            }
            // Nix refuses this as well. But it means that the content could still change after the review, and that is
            // worth its own sentence.
            if !is_pinned(node) {
                return Err(odd_lock(&format!("doesn't pin {name:?} to its content")));
            }
            let inputs = node["inputs"].as_object().into_iter().flat_map(Map::values);
            for path in inputs.filter_map(Value::as_array) {
                if path.first().is_some_and(|first| first != INPUT) {
                    return Err(odd_lock(&format!(
                        "lets {name:?} depend on more than the Doma build"
                    )));
                }
            }
        }
        let lock = json!({"nodes": self.nodes, "root": self.root, "version": 7});
        serde_json::to_vec_pretty(&lock).map_err(|error| Error::failed(error.to_string()))
    }
}

/// Whether an input is anything else than an address on the web, or a folder inside the input that names it.
///
/// Nix copies a folder first and compares its hash afterwards. So a lock file from someone else that names `~/.ssh`, with
/// any hash at all, would put a copy of the keys into the store, where every program on the computer can read it. The
/// helper asks Nix as a user who can't read them, but a program in a session is the owner.
fn is_on_this_computer(node: &Value) -> bool {
    let locked = &node["locked"];
    let text = |key: &str| locked[key].as_str().unwrap_or_default();
    match text("type") {
        "github" | "gitlab" | "sourcehut" => false,
        kind @ ("git" | "tarball" | "file") => {
            let scheme = text("url")
                .split_once("://")
                .map_or("", |(scheme, _)| scheme);
            let scheme = scheme.rsplit('+').next().unwrap_or_default();
            !(matches!(scheme, "https" | "http") || (scheme == "ssh" && kind == "git"))
        }
        "path" => {
            let mut depth = 0i32;
            let inside = Path::new(text("path")).components().all(|part| {
                depth += match part {
                    Component::Normal(_) => 1,
                    Component::CurDir => 0,
                    Component::ParentDir => -1,
                    Component::RootDir | Component::Prefix(_) => return false,
                };
                depth >= 0
            });
            !(inside && node["parent"].is_array())
        }
        _ => true,
    }
}

/// By a hash of its content, by a commit, or as a part of the input that names it.
fn is_pinned(node: &Value) -> bool {
    let locked = &node["locked"];
    let text = |key: &str| locked[key].as_str().unwrap_or_default();
    let commit = text("rev");
    let part = node["parent"].is_array() && text("type") == "path";
    text("narHash").starts_with("sha256-")
        || (commit.len() >= 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || part
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HASH: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn github(owner: &str, repo: &str) -> Value {
        json!({
            "locked": {"narHash": HASH, "owner": owner, "repo": repo, "rev": "1".repeat(40), "type": "github"},
            "original": {"owner": owner, "repo": repo, "type": "github"},
        })
    }

    /// The lock file of a profile.
    fn profile_lock() -> Value {
        let mut doma = github("darkcodi", "doma");
        doma["inputs"] = json!({"nixpkgs": "nixpkgs"});
        json!({
            "nodes": {
                "doma": doma,
                "nixpkgs": github("NixOS", "nixpkgs"),
                "root": {"inputs": {"doma": "doma"}},
            },
            "root": "root",
            "version": 7,
        })
    }

    /// The lock file in the source of a Doma build.
    fn build_lock() -> Value {
        let mut manager = github("nix-community", "home-manager");
        manager["inputs"] = json!({"nixpkgs": ["nixpkgs"]});
        json!({
            "nodes": {
                "home-manager": manager,
                "nixpkgs": github("NixOS", "nixpkgs"),
                "root": {"inputs": {"home-manager": "home-manager", "nixpkgs": "nixpkgs"}},
            },
            "root": "root",
            "version": 7,
        })
    }

    struct Try(tempfile::TempDir);

    impl Try {
        /// A snapshot that tries to become code everywhere it can.
        fn new() -> Try {
            let folder = Try(tempfile::tempdir().unwrap());
            let snapshot = folder.snapshot();
            fs::create_dir_all(snapshot.join("assets")).unwrap();
            let setup = json!({"name": CODE, "build": CODE, "software": {"apps": [CODE]}});
            fs::write(snapshot.join("setup.json"), setup.to_string()).unwrap();
            folder.is_for(json!({"from": "release", "version": "1.0"}));
            for name in ["assets/default.nix", "flake.nix", "hardware.json"] {
                fs::write(snapshot.join(name), CODE).unwrap();
            }
            folder.set("flake.lock", Some(&profile_lock()));
            folder
        }

        fn snapshot(&self) -> PathBuf {
            self.0.path().join("snapshot")
        }

        fn set(&self, name: &str, contents: Option<&Value>) {
            let place = self.snapshot().join(name);
            match contents {
                Some(contents) => fs::write(place, contents.to_string()).unwrap(),
                None => fs::remove_file(place).unwrap(),
            }
        }

        /// Says which Doma build the snapshot is for.
        fn is_for(&self, build: Value) {
            let manifest = json!({
                "id": CODE, "format": 1, "schema": 1, "entry": "doma.toml", "build": build, "files": {},
            });
            self.set("snapshot.json", Some(&manifest));
        }

        /// Makes room for the source of a build from a folder.
        fn source(&self) -> PathBuf {
            let source = self.snapshot().join(DOMA_SOURCE);
            fs::create_dir(&source).unwrap();
            self.is_for(json!({"from": "folder"}));
            source
        }

        fn write(&self) -> Result<Flake> {
            let into = self.0.path().join("flake");
            let _ = fs::remove_dir_all(&into);
            Flake::write(&self.snapshot(), Some(&machine()), Apps::Inside, &into)
        }

        fn lock(&self) -> Result<Value> {
            let flake = self.write()?;
            Ok(serde_json::from_slice(&fs::read(flake.folder().join(LOCK)).unwrap()).unwrap())
        }
    }

    const CODE: &str = r#"${builtins.abort "x"} '' "; evil = 1; # \${x}"#;

    fn machine() -> Machine {
        Machine {
            computer: "thinkpad".into(),
            hardware: Hardware {
                platform: "x86_64-linux".into(),
                graphics: vec![CODE.into()],
                ..Hardware::default()
            },
        }
    }

    #[test]
    fn a_snapshot_cannot_supply_the_folder_programs_or_the_boot_fingerprint() {
        let folder = Try::new();
        for name in [
            SERVER,
            crate::folder::PROGRAM_DIR,
            crate::folder::BOOT_INPUTS,
        ] {
            fs::write(folder.snapshot().join(name), CODE).unwrap();
        }
        let flake = folder.write().unwrap();
        for name in [
            SERVER,
            crate::folder::PROGRAM_DIR,
            crate::folder::BOOT_INPUTS,
        ] {
            assert!(!flake.folder().join(name).exists());
        }
    }

    #[test]
    fn no_text_of_a_profile_becomes_code() {
        let folder = Try::new();
        let mut lock = profile_lock();
        lock["nodes"]["doma"]["original"]["dir"] = json!(CODE);
        folder.set("flake.lock", Some(&lock));
        let flake = folder.write().unwrap();
        let read = |name: &str| fs::read_to_string(flake.folder().join(name)).unwrap();
        // The one file that Nix runs is the constant, whatever the snapshot brought under that name.
        assert_eq!(read("flake.nix"), FLAKE_NIX);
        assert!(!FLAKE_NIX.contains("${"));
        // The rest is data, unchanged.
        for name in ["setup.json", "snapshot.json", "assets/default.nix"] {
            assert_eq!(
                read(name),
                fs::read_to_string(folder.snapshot().join(name)).unwrap()
            );
        }
        let hardware = Machine::from_json(read("hardware.json").as_bytes()).unwrap();
        assert_eq!(hardware, machine());
        assert!(!read("flake.lock").contains("evil"));
    }

    #[test]
    fn same_input_same_bytes() {
        let folder = Try::new();
        let one = folder.write().unwrap();
        let first = nar::hash(one.folder()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let setup = folder.snapshot().join("setup.json");
        fs::set_permissions(&setup, fs::Permissions::from_mode(0o700)).unwrap();
        let two = folder.write().unwrap();
        assert_eq!(first, nar::hash(two.folder()).unwrap());
        let time = |name: &str| {
            fs::metadata(two.folder().join(name))
                .unwrap()
                .modified()
                .unwrap()
        };
        let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        assert_eq!(
            [time("."), time("setup.json"), time("flake.nix")],
            [then; 3]
        );
        folder.set("setup.json", Some(&json!({"name": "other"})));
        assert_ne!(first, nar::hash(folder.write().unwrap().folder()).unwrap());
    }

    #[test]
    fn a_display_layout_leads_to_the_same_system() {
        let mut other = machine();
        other.hardware.displays = vec![doma_profile::Display {
            main: false,
            name: "Dell U4025QW".into(),
            on: true,
            x: 0,
            y: 0,
            width: 5120,
            height: 2160,
            refresh: 120_000,
            scale: 1.25,
            rotation: 0,
        }];
        other.hardware.projection =
            [("one + two".into(), doma_profile::Projection::Duplicate)].into();
        assert_eq!(other.to_json().unwrap(), machine().to_json().unwrap());
        other.hardware.displays[0].main = true;
        other.hardware.displays[0].scale = 2.0;
        let boot = other.to_json().unwrap();
        assert_ne!(boot, machine().to_json().unwrap());
        other.hardware.displays[0].x = 1920;
        assert_eq!(boot, other.to_json().unwrap());
        assert_eq!(
            Machine::from_json(&boot).unwrap().hardware.displays[0].scale,
            2.0
        );
    }

    #[test]
    fn a_machine_that_makes_no_sense_is_refused() {
        let good = String::from_utf8(machine().to_json().unwrap()).unwrap();
        assert!(Machine::from_json(good.as_bytes()).is_ok());
        for (from, to) in [
            ("thinkpad", ""),
            ("thinkpad", "Think Pad"),
            ("thinkpad", "-x"),
            ("thinkpad", "../x"),
            ("x86_64-linux", "riscv64-linux"),
            ("\"platform\"", "\"platfrom\""),
            ("{\"computer\"", "\"computer\""),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good);
            assert!(Machine::from_json(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_lock_file_of_the_profile_pins_a_release() {
        let folder = Try::new();
        let lock = folder.lock().unwrap();
        let mut expected = profile_lock();
        expected["nodes"]["doma"]["original"] = json!({"id": "doma", "type": "indirect"});
        assert_eq!(lock, expected);
        folder.set("flake.lock", None);
        assert!(
            folder
                .lock()
                .unwrap_err()
                .text
                .contains("has no flake.lock")
        );
    }

    #[test]
    fn a_lock_file_has_to_pin_everything() {
        for (place, value) in [
            ("/version", json!(8)),
            ("/root", json!("elsewhere")),
            ("/nodes", json!([])),
            ("/nodes/root/inputs", json!({})),
            ("/nodes/root/inputs/doma", json!("missing")),
            (
                "/nodes/nixpkgs/locked",
                json!({"type": "github", "owner": "NixOS"}),
            ),
            (
                "/nodes/nixpkgs/locked",
                json!({"type": "path", "path": "/home/anna/x"}),
            ),
            ("/nodes/doma/inputs/nixpkgs", json!(["nixpkgs"])),
        ] {
            let folder = Try::new();
            let mut lock = profile_lock();
            *lock.pointer_mut(place).unwrap() = value;
            folder.set("flake.lock", Some(&lock));
            let error = folder.lock().unwrap_err();
            assert_eq!(error.kind, crate::error::Kind::Refused, "{place}: {error}");
        }
    }

    #[test]
    fn a_lock_file_names_nothing_on_this_computer() {
        let private = "/home/anna/.ssh";
        // Each with a hash or a commit, so that nothing else is wrong with it.
        let pinned = |mut locked: Value| {
            locked["narHash"] = json!(HASH);
            locked["rev"] = json!("1".repeat(40));
            json!({"locked": locked, "original": {"id": "x", "type": "indirect"}})
        };
        let mut above = pinned(json!({"type": "path", "path": "nix/../../../x"}));
        above["parent"] = json!([]);
        let bad = [
            pinned(json!({"type": "path", "path": private})),
            pinned(json!({"type": "path", "path": "/doma-source"})),
            pinned(json!({"type": "path", "path": "x"})),
            above,
            pinned(json!({"type": "git", "url": format!("file://{private}")})),
            pinned(json!({"type": "git", "url": format!("git+file://{private}")})),
            pinned(json!({"type": "git", "url": private})),
            pinned(json!({"type": "file", "url": format!("file://{private}/id_ed25519")})),
            pinned(json!({"type": "tarball", "url": format!("file://{private}/x.tar")})),
            pinned(json!({"type": "indirect", "id": "nixpkgs"})),
            pinned(json!({"path": private})),
        ];
        let mut inside = pinned(json!({"type": "path", "path": "./nix/part"}));
        inside["parent"] = json!([]);
        let good = [
            inside,
            pinned(json!({"type": "git", "url": "https://example.org/x"})),
            pinned(json!({"type": "git", "url": "ssh://git@example.org/x"})),
            pinned(json!({"type": "tarball", "url": "https://example.org/x.tar.gz"})),
        ];
        // The lock file of somebody's Doma build, and that of a profile.
        for with_source in [true, false] {
            let folder = Try::new();
            let name = if with_source {
                folder.source();
                folder.set("flake.lock", None);
                "doma-source/flake.lock"
            } else {
                "flake.lock"
            };
            let with = |node: &Value| {
                let mut lock = if with_source {
                    build_lock()
                } else {
                    profile_lock()
                };
                lock["nodes"]["nixpkgs"] = node.clone();
                folder.set(name, Some(&lock));
                folder.lock()
            };
            for node in &bad {
                let error = with(node).unwrap_err();
                assert_eq!(error.kind, crate::error::Kind::Refused);
                assert!(error.text.contains("on this computer"), "{node}: {error}");
            }
            // A build may be made of anything on the web. A release is made of what is in one.
            for node in &good {
                assert_eq!(with(node).is_ok(), with_source, "{node}");
            }
        }
    }

    const AGE: &[u8] = b"age-encryption.org/v1\n-> X25519 abc\n\x00\xff";

    /// A folder as `Secrets::for_agenix` writes it.
    fn for_agenix(folder: &Path, content: &[u8]) -> PathBuf {
        let passwords = folder.join("passwords");
        fs::create_dir_all(&passwords).unwrap();
        fs::write(passwords.join("wifi-home.age"), content).unwrap();
        let list = json!({
            "identity": "/persistent/home/anna/.local/state/doma/key",
            "secrets": {"wifi-home": "wifi-home.age"},
            "locked": ["vpn"],
        });
        fs::write(passwords.join("secrets.json"), list.to_string()).unwrap();
        passwords
    }

    #[test]
    fn passwords_reach_nix_as_the_doma_build_reads_them() {
        let folder = Try::new();
        let passwords = Passwords::read(&for_agenix(folder.0.path(), AGE)).unwrap();
        // The way to the helper changes nothing.
        let passwords = Passwords::from_json(&passwords.to_json().unwrap()).unwrap();
        // A snapshot can't bring any: its list would name the place of the key.
        fs::create_dir(folder.snapshot().join("secrets")).unwrap();
        fs::write(folder.snapshot().join("secrets/secrets.json"), CODE).unwrap();
        fs::write(folder.snapshot().join("secrets/more.age"), CODE).unwrap();

        let into = folder.0.path().join("flake");
        let write = |passwords: Option<&Passwords>| {
            let _ = fs::remove_dir_all(&into);
            let (snapshot, machine) = (folder.snapshot(), machine());
            Flake::write_with(&snapshot, Some(&machine), passwords, Apps::Apart, &into).unwrap();
            nar::hash(&into).unwrap()
        };
        let with = write(Some(&passwords));
        let secrets = into.join("secrets");
        assert_eq!(fs::read_dir(&secrets).unwrap().count(), 2);
        let list: Value =
            serde_json::from_slice(&fs::read(secrets.join("secrets.json")).unwrap()).unwrap();
        assert_eq!(
            list["identity"],
            "/persistent/home/anna/.local/state/doma/key"
        );
        let file = list["secrets"]["wifi-home"].as_str().unwrap();
        assert_eq!(fs::read(secrets.join(file)).unwrap(), AGE);
        assert_eq!(with, write(Some(&passwords)));

        let without = write(None);
        assert!(!secrets.exists());
        assert_ne!(with, without);
        assert_eq!(write(Some(&Passwords::default())), without);
    }

    /// Whoever builds decides that, and not the profile.
    #[test]
    fn a_system_has_its_apps_inside_unless_somebody_says_otherwise() {
        let folder = Try::new();
        let into = folder.0.path().join("flake");
        let write = |apps| {
            let _ = fs::remove_dir_all(&into);
            Flake::write(&folder.snapshot(), Some(&machine()), apps, &into).unwrap();
            nar::hash(&into).unwrap()
        };
        let mark = into.join("apps-apart");
        let inside = write(Apps::Inside);
        assert!(!mark.exists());
        let apart = write(Apps::Apart);
        assert_eq!(fs::read(&mark).unwrap(), b"");
        assert_ne!(inside, apart);

        // A snapshot can't bring the mark, whatever is in it.
        fs::write(folder.snapshot().join("apps-apart"), CODE).unwrap();
        assert_eq!(write(Apps::Inside), inside);
        assert!(!mark.exists());
        assert_eq!(write(Apps::Apart), apart);
        assert_eq!(fs::read(&mark).unwrap(), b"");
    }

    #[test]
    fn only_encrypted_passwords_with_harmless_names_are_taken() {
        let folder = tempfile::tempdir().unwrap();
        // Everyone can read the Nix store.
        let error = Passwords::read(&for_agenix(folder.path(), b"correct horse")).unwrap_err();
        assert_eq!(
            error.text,
            "The stored passwords can't be used: wifi-home isn't encrypted."
        );
        let good = Passwords::read(&for_agenix(folder.path(), AGE)).unwrap();
        let text = String::from_utf8(good.to_json().unwrap()).unwrap();
        for (from, to) in [
            ("wifi-home", "../x"),
            ("wifi-home", ".x"),
            ("wifi-home", "-x"),
            ("wifi-home", ""),
            ("wifi-home", "$(reboot)"),
            ("/persistent/home/anna", "$(reboot)"),
            ("/persistent/home/anna", "/$(reboot)"),
            ("/persistent/home/anna", "/a b"),
            ("/persistent/home/anna", "/a/../../b"),
            ("\"identity\"", "\"place\""),
            ("YWdl", "!"),
        ] {
            let bad = text.replacen(from, to, 1);
            assert_ne!(bad, text, "{from}");
            assert!(Passwords::from_json(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_profile_package_set_can_move_without_another_folder_build() {
        let folder = Try::new();
        let source = folder.source();
        fs::write(source.join("flake.nix"), "{ }").unwrap();
        let bytes = || serde_json::to_vec(&folder.lock().unwrap()).unwrap();
        let original = bytes();
        let mut profile = profile_lock();
        profile["nodes"]["nixpkgs"]["locked"]["rev"] = json!("2".repeat(40));
        folder.set("flake.lock", Some(&profile));
        let updated = bytes();
        assert_ne!(original, updated);
        assert!(same_frozen_source(&original, &updated));
        fs::write(source.join("other.rs"), "changed").unwrap();
        assert!(!same_frozen_source(&original, &bytes()));
        fs::remove_file(source.join("other.rs")).unwrap();
        folder.set("doma-source/flake.lock", Some(&build_lock()));
        assert!(!same_frozen_source(&original, &bytes()));
        assert!(!same_frozen_source(b"broken", b"broken"));
        let mut wrong: Value = serde_json::from_slice(&original).unwrap();
        wrong["nodes"]["doma"]["locked"]["path"] = json!("/another-folder");
        assert!(!same_frozen_source(
            &serde_json::to_vec(&wrong).unwrap(),
            &updated
        ));
    }

    #[test]
    fn a_frozen_build_is_pinned_by_its_content() {
        let folder = Try::new();
        let source = folder.source();
        fs::write(source.join("flake.nix"), "{ }").unwrap();
        folder.set("doma-source/flake.lock", Some(&build_lock()));
        // The profile's lock file knows no home-manager, so it is for another build.
        let lock = folder.lock().unwrap();
        let hash = nar::hash(&source).unwrap();
        assert_eq!(lock["nodes"]["root"]["locked"]["narHash"], hash);
        assert_eq!(lock["root"], "root_");
        assert_eq!(lock["nodes"]["root_"], json!({"inputs": {"doma": "root"}}));
        assert_eq!(
            lock["nodes"]["home-manager"]["inputs"]["nixpkgs"],
            json!(["doma", "nixpkgs"])
        );
        // The source isn't in the folder with the profile.
        let flake = folder.write().unwrap();
        assert_eq!(flake.source(), Some(&*source));
        assert!(!flake.folder().join(DOMA_SOURCE).exists());

        // One that fits wins, also with other versions.
        let mut own = build_lock();
        own["nodes"]["root"]["inputs"] = json!({"nixpkgs": "nixpkgs"});
        own["nodes"]["nixpkgs"]["locked"]["rev"] = json!("2".repeat(40));
        folder.set("doma-source/flake.lock", Some(&own));
        let lock = folder.lock().unwrap();
        assert_eq!(lock["nodes"]["nixpkgs"]["locked"]["rev"], "1".repeat(40));
        assert_eq!(lock["nodes"]["doma"]["locked"]["path"], "/doma-source");

        folder.set("doma-source/flake.lock", None);
        assert!(folder.lock().is_ok());
        folder.set("flake.lock", None);
        assert!(folder.lock().is_err());
    }

    /// docs/SECURITY.md, rule 6. What the review says about a build comes from the snapshot, and what Nix builds from the
    /// lock file.
    #[test]
    fn a_snapshot_that_leads_to_another_build_than_it_says_is_refused() {
        let refused = |folder: &Try, why: &str| {
            let error = folder.lock().unwrap_err();
            assert_eq!(error.kind, crate::error::Kind::Refused);
            assert!(error.text.contains(why), "{error}");
        };
        // A fork, and another release.
        let folder = Try::new();
        let mut fork = github("mira", "doma");
        fork["inputs"] = json!({"nixpkgs": "nixpkgs"});
        let mut lock = profile_lock();
        lock["nodes"]["doma"] = fork;
        folder.set("flake.lock", Some(&lock));
        refused(&folder, "https://github.com/mira/doma");
        let mut lock = profile_lock();
        lock["nodes"]["doma"]["original"]["ref"] = json!("0.9");
        folder.set("flake.lock", Some(&lock));
        refused(&folder, "for Doma 0.9");
        for same in ["1.0", "v1.0", "1.0.0"] {
            lock["nodes"]["doma"]["original"]["ref"] = json!(same);
            folder.set("flake.lock", Some(&lock));
            assert!(folder.lock().is_ok(), "{same}");
        }

        // A fork or folder whose source isn't there, so that the lock file would decide.
        let repository =
            json!({"from": "repository", "url": "https://example.org/x", "commit": "1".repeat(40)});
        for build in [repository, json!({"from": "folder"})] {
            folder.is_for(build);
            refused(&folder, "is missing");
        }
        // A release that brings a source.
        folder.source();
        folder.is_for(json!({"from": "release", "version": "1.0"}));
        refused(&folder, "another build");
    }

    #[test]
    fn addresses_are_escaped() {
        assert_eq!(
            address(Path::new("/a b#c?d%")).unwrap(),
            "path:/a%20b%23c%3Fd%25"
        );
        assert_eq!(
            address(Path::new("/var/lib/x-1_2~")).unwrap(),
            "path:/var/lib/x-1_2~"
        );
        assert!(address(Path::new("relative")).is_err());
    }
}
