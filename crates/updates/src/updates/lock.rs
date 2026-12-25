//! `flake.lock`: which Doma build a profile uses, and the exact version of everything else.
//!
//! The lock file of a profile has one input, the Doma build, and that one brings all others. Only an update writes it, and
//! only this module puts one together. It never makes up a version: whatever is in here was pinned by Nix.

use super::Error;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The name of the only input of a profile.
const BUILD: &str = "doma";
/// What a Doma build calls its package set.
const PACKAGES: &str = "nixpkgs";
/// More than any lock file needs to say where an input is.
const STEPS: usize = 200;

fn odd(why: &str) -> Error {
    Error::Refused(format!(
        "The flake.lock of your profile {why}. Restore it from an earlier version, or delete it to use the versions \
         that Doma was released with."
    ))
}

/// A lock file. Keeps the order of what it has read, so that an update changes few lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Lock {
    whole: Map<String, Value>,
    root: String,
}

/// One pinned input.
#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    /// Its name inside the lock file.
    node: String,
    /// The address someone wrote, such as a branch.
    pub original: Value,
    /// What it stood for.
    pub locked: Value,
}

impl Input {
    /// The commit. A shorter form of it, if the input is an archive whose name says no more.
    pub fn revision(&self) -> Option<&str> {
        let known = self.locked["rev"].as_str();
        known.or_else(|| {
            // https://releases.nixos.org/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/nixexprs.tar.xz
            let folder = self.locked["url"].as_str()?.rsplit('/').nth(1)?;
            let commit = folder.rsplit('.').next()?;
            let fine = commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit());
            fine.then_some(commit)
        })
    }

    /// When the commit was made, in seconds since 1970.
    pub fn time(&self) -> i64 {
        self.locked["lastModified"].as_i64().unwrap_or(0)
    }

    /// Whether both hold the same files, wherever they come from. Nix compares what it downloads with this hash.
    fn is_same_content(&self, other: &Input) -> bool {
        let is_known = self.locked["narHash"].is_string() || self.locked["type"] == "path";
        is_known
            && ["narHash", "dir", "path"].map(|key| &self.locked[key])
                == ["narHash", "dir", "path"].map(|key| &other.locked[key])
    }

    /// Where it comes from, apart from the version.
    pub(super) fn place(&self) -> Map<String, Value> {
        let mut place = self.locked.as_object().cloned().unwrap_or_default();
        place.retain(|key, _| !["rev", "narHash", "lastModified"].contains(&key.as_str()));
        place
    }

    pub fn is_at(&self, revision: &str) -> bool {
        self.revision()
            .is_some_and(|own| revision.starts_with(own) || own.starts_with(revision))
    }
}

impl Lock {
    /// Reads the lock file of a profile.
    pub fn parse(text: &[u8]) -> Result<Lock, Error> {
        let lock = Lock::read(text).map_err(odd)?;
        match lock.build() {
            Some(_) => Ok(lock),
            None => Err(odd("doesn't say which Doma build it is for")),
        }
    }

    fn read(text: &[u8]) -> Result<Lock, &'static str> {
        let whole: Map<String, Value> =
            serde_json::from_slice(text).map_err(|_| "can't be read")?;
        if whole.get("version") != Some(&json!(7)) {
            return Err("has a format that this Doma doesn't know");
        }
        let root = whole.get("root").and_then(Value::as_str).unwrap_or("root");
        let root = root.to_owned();
        let has_root = whole
            .get("nodes")
            .and_then(|nodes| nodes.get(&root))
            .is_some_and(Value::is_object);
        match has_root {
            true => Ok(Lock { whole, root }),
            false => Err("names no versions"),
        }
    }

    /// Turns the lock file of a Doma build into one for a profile that uses this build. `original` and `locked` say which
    /// build it is, `own` is the file from its source.
    pub fn of_build(own: &[u8], original: Value, locked: Value) -> Result<Lock, Error> {
        let not_doma = |why: &str| {
            Error::Refused(format!(
                "This Doma build can't be used: its flake.lock {why}."
            ))
        };
        let own = Lock::read(own).map_err(not_doma)?;
        let Some(Value::Object(mut nodes)) = own.whole.get("nodes").cloned() else {
            return Err(not_doma("names no versions"));
        };
        let mut build = match nodes.remove(&own.root) {
            Some(Value::Object(build)) => build,
            _ => return Err(not_doma("names no versions")),
        };
        if nodes.contains_key(BUILD) {
            return Err(not_doma("has an input that is called like Doma itself"));
        }
        // An input that follows another one names it by a path from the root. The root is one step further away now.
        let longer = |node: &mut Map<String, Value>| {
            let inputs = node.get_mut("inputs").and_then(Value::as_object_mut);
            let paths = inputs.into_iter().flat_map(Map::values_mut);
            for path in paths.filter_map(Value::as_array_mut) {
                path.insert(0, BUILD.into());
            }
            if let Some(parent) = node.get_mut("parent").and_then(Value::as_array_mut) {
                parent.insert(0, BUILD.into());
            }
        };
        longer(&mut build);
        nodes
            .values_mut()
            .filter_map(Value::as_object_mut)
            .for_each(longer);
        build.insert("original".into(), sorted(&original));
        build.insert("locked".into(), sorted(&locked));
        nodes.insert(BUILD.into(), Value::Object(build));
        let root = match nodes.contains_key("root") {
            true => "root_",
            false => "root",
        };
        nodes.insert(root.into(), json!({ "inputs": { BUILD: BUILD } }));
        let whole = json!({ "nodes": nodes, "root": root, "version": 7 });
        let Value::Object(whole) = sorted(&whole) else {
            return Err(not_doma("names no versions"));
        };
        Ok(Lock {
            whole,
            root: root.into(),
        })
    }

    fn node(&self, name: &str) -> Option<&Value> {
        self.whole.get("nodes")?.get(name)
    }

    fn input(&self, name: &str) -> Option<Input> {
        let node = self.node(name)?;
        Some(Input {
            node: name.into(),
            original: node.get("original")?.clone(),
            locked: node.get("locked")?.clone(),
        })
    }

    /// Follows a path of input names from the root to a node, in at most `steps`. A stranger's lock file can lead in circles.
    fn follow(&self, path: &[&str], steps: &mut usize) -> Option<&str> {
        let mut at = self.root.as_str();
        for name in path {
            at = self.step(at, name, steps)?;
        }
        Some(at)
    }

    /// The node that is an input of another one. An input can say that it is the same as one elsewhere.
    fn step(&self, node: &str, input: &str, steps: &mut usize) -> Option<&str> {
        *steps = steps.checked_sub(1)?;
        match self.node(node)?.get("inputs")?.get(input)? {
            Value::String(node) => Some(node),
            Value::Array(path) => {
                let path: Option<Vec<&str>> = path.iter().map(Value::as_str).collect();
                self.follow(&path?, steps)
            }
            _ => None,
        }
    }

    /// The Doma build.
    pub fn build(&self) -> Option<Input> {
        self.input(self.follow(&[BUILD], &mut STEPS.clone())?)
    }

    /// The package set that the Doma build uses, and with it all apps.
    pub fn packages(&self) -> Option<Input> {
        self.input(self.follow(&[BUILD, PACKAGES], &mut STEPS.clone())?)
    }

    /// The inputs that have another content here than in `other`. `None` if the two aren't made of the same inputs.
    pub(super) fn unlike(&self, other: &Lock) -> Option<Vec<Input>> {
        let names = |lock: &Lock, node: &str| -> BTreeSet<String> {
            let inputs = lock.node(node).and_then(|node| node.get("inputs"));
            let inputs = inputs.and_then(Value::as_object);
            inputs.into_iter().flat_map(Map::keys).cloned().collect()
        };
        let mut unlike = Vec::new();
        let mut seen = BTreeSet::new();
        let mut open = vec![(self.root.clone(), other.root.clone())];
        while let Some((here, there)) = open.pop() {
            let inputs = names(self, &here);
            if inputs != names(other, &there) {
                return None;
            }
            for name in &inputs {
                let pair = (
                    self.step(&here, name, &mut STEPS.clone())?.to_owned(),
                    other.step(&there, name, &mut STEPS.clone())?.to_owned(),
                );
                // An input that was switched off leads back to the root.
                match (pair.0 == self.root, pair.1 == other.root) {
                    (true, true) => continue,
                    (false, false) if seen.insert(pair.clone()) => {}
                    (false, false) => continue,
                    _ => return None,
                }
                let (own, theirs) = (self.input(&pair.0)?, other.input(&pair.1)?);
                if !own.is_same_content(&theirs) {
                    unlike.push(own);
                }
                open.push(pair);
            }
        }
        Some(unlike)
    }

    /// Pins an input to something else. What it asks for stays.
    pub fn pin(&mut self, input: &Input, locked: &Value) {
        let node = self
            .whole
            .get_mut("nodes")
            .and_then(|nodes| nodes.get_mut(&input.node));
        if let Some(Value::Object(node)) = node {
            node.insert("locked".into(), sorted(locked));
        }
    }

    /// The file, laid out the way Nix writes one.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut text = serde_json::to_vec_pretty(&self.whole).unwrap_or_default();
        text.push(b'\n');
        text
    }
}

/// With all keys in the order of the alphabet, as Nix writes them.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut entries: Vec<(&String, &Value)> = object.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            let entries = entries.into_iter();
            Value::Object(entries.map(|(k, v)| (k.clone(), sorted(v))).collect())
        }
        Value::Array(list) => Value::Array(list.iter().map(sorted).collect()),
        value => value.clone(),
    }
}

/// The channel of NixOS that an input follows, such as `nixos-26.11`. Only for a channel does NixOS publish what is in it.
pub(super) fn channel(original: &Value) -> Option<String> {
    let text = |key: &str| original[key].as_str().unwrap_or_default();
    let name = match text("type") {
        "github"
            if text("owner").eq_ignore_ascii_case("NixOS")
                && text("repo").eq_ignore_ascii_case("nixpkgs") =>
        {
            let branch = text("ref");
            branch.strip_prefix("refs/heads/").unwrap_or(branch)
        }
        "tarball" | "file" => {
            let place = text("url").strip_prefix("https://channels.nixos.org/")?;
            place.split('/').next()?
        }
        _ => return None,
    };
    let fine = name.starts_with("nixos-") || name.starts_with("nixpkgs-");
    let plain = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
    (fine && plain).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    /// The one in this repository has every form there is: inputs that follow others, and ones that follow nothing.
    fn own() -> Vec<u8> {
        let node = |owner: &str, repo: &str| {
            json!({
                "locked": {"lastModified": 5, "narHash": HASH, "owner": owner, "repo": repo, "rev": "1".repeat(40), "type": "github"},
                "original": {"owner": owner, "repo": repo, "type": "github"},
            })
        };
        let mut packages = node("NixOS", "nixpkgs");
        packages["original"]["ref"] = json!("nixos-26.11");
        let mut disko = node("nix-community", "disko");
        disko["inputs"] = json!({"nixpkgs": ["nixpkgs"]});
        let mut impermanence = node("nix-community", "impermanence");
        impermanence["inputs"] = json!({"home-manager": [], "nixpkgs": []});
        let lock = json!({
            "nodes": {
                "disko": disko, "impermanence": impermanence, "nixpkgs": packages,
                "root": {"inputs": {"disko": "disko", "impermanence": "impermanence", "nixpkgs": "nixpkgs"}},
            },
            "root": "root", "version": 7,
        });
        lock.to_string().into_bytes()
    }

    fn doma(rev: &str) -> (Value, Value) {
        let original = json!({"type": "github", "owner": "ada", "repo": "doma", "ref": "main"});
        let locked = json!({"type": "github", "rev": rev, "owner": "ada", "repo": "doma", "narHash": HASH, "lastModified": 9});
        (original, locked)
    }

    fn lock() -> Lock {
        let (original, locked) = doma(&"2".repeat(40));
        Lock::of_build(&own(), original, locked).unwrap()
    }

    #[test]
    fn a_build_brings_its_versions() {
        let lock = lock();
        let build = lock.build().unwrap();
        assert_eq!(build.revision(), Some("2".repeat(40).as_str()));
        assert_eq!(build.time(), 9);
        assert_eq!(build.original["ref"], "main");
        let packages = lock.packages().unwrap();
        assert_eq!(packages.revision(), Some("1".repeat(40).as_str()));
        assert_eq!(channel(&packages.original).as_deref(), Some("nixos-26.11"));
        // Paths start one step earlier, and an empty one still means the build itself.
        assert_eq!(
            lock.node("disko").unwrap()["inputs"]["nixpkgs"],
            json!(["doma", "nixpkgs"])
        );
        assert_eq!(
            lock.node("impermanence").unwrap()["inputs"]["nixpkgs"],
            json!(["doma"])
        );
        assert_eq!(
            lock.node("root").unwrap(),
            &json!({"inputs": {"doma": "doma"}})
        );
        assert_eq!(Lock::parse(&lock.to_bytes()).unwrap(), lock);
    }

    #[test]
    fn an_update_changes_only_the_lines_it_has_to() {
        let before = lock();
        let mut after = before.clone();
        let packages = after.packages().unwrap();
        let mut locked = packages.locked.clone();
        locked["rev"] = json!("3".repeat(40));
        locked["lastModified"] = json!(6);
        after.pin(&packages, &locked);
        let (before, after) = (before.to_bytes(), after.to_bytes());
        let lines = |bytes: &[u8]| -> Vec<String> {
            String::from_utf8_lossy(bytes)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        let (before, after) = (lines(&before), lines(&after));
        assert_eq!(before.len(), after.len());
        assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 2);
        assert!(
            after.iter().any(|line| line == "    \"disko\": {"),
            "like Nix writes it"
        );
    }

    #[test]
    fn a_lock_file_that_makes_no_sense_is_refused() {
        for (text, why) in [
            ("", "can't be read"),
            ("<<<<<<< ours", "can't be read"),
            ("[]", "can't be read"),
            (r#"{"version": 9}"#, "a format that this Doma doesn't know"),
            (r#"{"version": 7}"#, "names no versions"),
            (
                r#"{"version": 7, "root": "root", "nodes": {"root": {}}}"#,
                "which Doma build",
            ),
            (
                r#"{"version": 7, "root": "root", "nodes": {"root": {"inputs": {"doma": ["doma"]}}}}"#,
                "which Doma build",
            ),
            (
                r#"{"version": 7, "root": "root", "nodes": {"root": {"inputs": {"doma": 1}}}}"#,
                "which Doma build",
            ),
        ] {
            let error = Lock::parse(text.as_bytes()).unwrap_err().to_string();
            assert!(error.contains(why), "{text}: {error}");
        }
        let (original, locked) = doma("2");
        assert!(Lock::of_build(b"{}", original, locked).is_err());
    }

    #[test]
    fn only_a_channel_has_a_list_of_what_is_in_it() {
        let github = |owner: &str, repo: &str, branch: &str| {
            channel(&json!({"type": "github", "owner": owner, "repo": repo, "ref": branch}))
        };
        assert_eq!(
            github("NixOS", "nixpkgs", "nixos-26.11").as_deref(),
            Some("nixos-26.11")
        );
        assert_eq!(
            github("nixos", "nixpkgs", "refs/heads/nixos-unstable").as_deref(),
            Some("nixos-unstable")
        );
        assert_eq!(github("NixOS", "nixpkgs", "master"), None);
        assert_eq!(github("ada", "nixpkgs", "nixos-26.11"), None);
        assert_eq!(github("NixOS", "nixpkgs", "nixos-../../x"), None);
        let archive = json!({"type": "tarball", "url": "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz"});
        assert_eq!(channel(&archive).as_deref(), Some("nixos-26.11"));
        let input = Input {
            node: "nixpkgs".into(),
            original: archive,
            locked: json!({"type": "tarball", "url": "https://releases.nixos.org/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/nixexprs.tar.xz"}),
        };
        assert!(input.is_at("a70507a5bf7d2cf17e49402ec3da4471a4d2867d"));
        assert!(!input.is_at("b70507a5bf7d2cf17e49402ec3da4471a4d2867d"));
    }

    #[test]
    fn a_lock_that_leads_in_circles_ends() {
        let long: Vec<&str> = std::iter::repeat_n("doma", 500).collect();
        let lock = json!({
            "nodes": {"root": {"inputs": {"doma": long}}},
            "root": "root", "version": 7,
        });
        assert!(Lock::parse(lock.to_string().as_bytes()).is_err());
    }
}
