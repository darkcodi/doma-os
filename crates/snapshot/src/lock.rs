//! `flake.lock`: the exact version of every input. Nix evaluates what it names, so a lock file from someone else
//! may pin the inputs of a Doma build, but not swap them for others.
//!
//! In a lock file, `original` is the address someone wrote and `locked` is what it stood for. Nix fetches `locked`. It
//! compares `original` with what the build asks for only at the top: below that, it takes the lock file's word. So two
//! things are checked here: that both say the same place, and that the build really has such an input.

use crate::address::Remote;
use doma_profile::{Problem, Problems};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use url::Url;

pub(crate) const FILE: &str = "flake.lock";

/// What a lock file calls the Doma build.
const DOMA: &str = "doma";
/// Where official releases come from. The second one is what a build of Doma writes into its own lock file
/// (nix/lock.nix). Both belong to the project.
const OFFICIAL: [&str; 2] = ["github.com/darkcodi/doma-os", "github.com/darkcodi/doma"];
/// What an official release is made of. A new input in Doma's `flake.nix` has to be added here, and a test says so.
const OFFICIAL_INPUTS: [(&str, &str); 6] = [
    ("agenix", "github.com/ryantm/agenix"),
    ("crane", "github.com/ipetkov/crane"),
    ("disko", "github.com/nix-community/disko"),
    ("home-manager", "github.com/nix-community/home-manager"),
    ("impermanence", "github.com/nix-community/impermanence"),
    ("nixpkgs", "github.com/nixos/nixpkgs"),
];

#[derive(Debug)]
pub(crate) struct Lock {
    nodes: Map<String, Value>,
    root: String,
}

fn problem(code: &str, message: String) -> Problem {
    Problem {
        code: code.into(),
        file: Some(FILE.into()),
        line: None,
        message,
    }
}

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

impl Lock {
    pub fn parse(bytes: &[u8]) -> Result<Lock, Problems> {
        let lock = Lock::read(bytes)?;
        let problems: Vec<Problem> = lock
            .nodes
            .iter()
            .filter(|(name, _)| **name != lock.root)
            .filter_map(|(name, node)| check(name, node).err())
            .collect();
        match problems.is_empty() {
            true => Ok(lock),
            false => Err(Problems(problems)),
        }
    }

    /// Only the format, for the lock file of a Doma build.
    pub fn read(bytes: &[u8]) -> Result<Lock, Problems> {
        let invalid = |message: String| problem("invalid-lock", message);
        let mut value: Value = serde_json::from_slice(bytes).map_err(|error| Problem {
            line: Some(error.line()),
            ..invalid(
                "this isn't a lock file. Restore it from an earlier version, or delete it to use the versions of the Doma build.".into(),
            )
        })?;
        let version = value.get("version").and_then(Value::as_u64);
        if !matches!(version, Some(5..=7)) {
            return Err(invalid(match version {
                Some(version) => {
                    format!(
                        "version {version} of the lock file format is unknown. Update Doma first."
                    )
                }
                None => "the version of the lock file format is missing.".into(),
            })
            .into());
        }
        let root = text(&value, "root").unwrap_or("root").to_owned();
        let Some(Value::Object(nodes)) = value.get_mut("nodes").map(Value::take) else {
            return Err(invalid("the list of inputs is missing.".into()).into());
        };
        Ok(Lock { nodes, root })
    }

    /// The node that stands for the Doma build.
    fn build(&self) -> Option<&str> {
        text(self.nodes.get(&self.root)?.get("inputs")?, DOMA)
    }

    /// The inputs of a node that have a version of their own: their names, and their nodes. The others follow one of
    /// these.
    fn inputs(&self, node: &str) -> impl Iterator<Item = (&str, &str)> {
        let inputs = self.nodes.get(node).and_then(|node| node.get("inputs"));
        let inputs = inputs.and_then(Value::as_object).into_iter().flatten();
        inputs.filter_map(|(name, node)| Some((name.as_str(), node.as_str()?)))
    }

    /// Every input that is reached from a node, by its name and node. The names are those that Nix goes by. What a node
    /// itself is called means nothing.
    fn below<'l>(&'l self, node: &'l str) -> BTreeSet<(&'l str, &'l str)> {
        let mut found = BTreeSet::new();
        let mut ahead = vec![node];
        while let Some(node) = ahead.pop() {
            for input in self.inputs(node) {
                if found.insert(input) {
                    ahead.push(input.1);
                }
            }
        }
        found
    }

    /// Where a node is fetched from. `None` if it is a part of the input that names it.
    fn place_of(&self, node: &str) -> Option<String> {
        place(self.nodes.get(node)?.get("locked")?)
    }

    fn is_part(&self, node: &str) -> bool {
        let locked = self.nodes.get(node).and_then(|node| node.get("locked"));
        locked.and_then(|locked| text(locked, "type")) == Some("path")
    }

    /// Refuses a lock file that brings something into the official release `version` that isn't in one, or that is for
    /// another release. Otherwise a profile could say `build = "1.0"`, be reviewed as that, and still be made from code
    /// of its author.
    pub fn check_release(&self, version: &str) -> Result<(), Problems> {
        let mut problems = Vec::new();
        for (name, node) in self.below(&self.root) {
            let place = self.place_of(node).unwrap_or_default();
            let official = match name {
                DOMA => OFFICIAL.contains(&place.as_str()),
                _ => self.is_part(node) || OFFICIAL_INPUTS.contains(&(name, place.as_str())),
            };
            if official {
                continue;
            }
            let from = self.shown(node);
            problems.push(problem(
                "unsafe-lock",
                match name {
                    DOMA => format!(
                        "the Doma build comes from {from}, which isn't where official releases are. To use it, write build = \"{from}\"."
                    ),
                    _ => format!(
                        "the input \"{name}\" comes from {from}, and no official release that this Doma knows has that. Delete the file to use the versions of the release, or name the address of the Doma build that has this input."
                    ),
                },
            ));
        }
        let build = self.build().and_then(|build| self.nodes.get(build));
        let asked = build.and_then(|build| text(build.get("original")?, "ref"));
        if problems.is_empty()
            && let Some(other) = asked.filter(|asked| !is_same_release(asked, version))
        {
            problems.push(problem(
                "other-build",
                format!(
                    "this file is for Doma {other}, and not for Doma {version}. To change the build, choose it in System Properties, which also replaces this file."
                ),
            ));
        }
        match problems.is_empty() {
            true => Ok(()),
            false => Err(Problems(problems)),
        }
    }

    /// Refuses a lock file that brings something into a Doma build that isn't in the build's own lock file, `own`.
    /// Other versions of the same things are fine.
    pub fn check_against(&self, own: &[u8]) -> Result<(), Problems> {
        // Whoever builds it reads that file, too, and says what is wrong with it.
        let (Ok(own), Some(build)) = (Lock::read(own), self.build()) else {
            return Ok(());
        };
        // Written for a build that asks for other things. It isn't used then, and the build's own versions count.
        let asked = |lock: &Lock, node: &str| {
            let asked = |node: &str| lock.nodes.get(node)?.get("original").cloned();
            lock.inputs(node)
                .map(|(name, node)| (name.to_owned(), asked(node)))
                .collect::<Vec<_>>()
        };
        if asked(self, build) != asked(&own, &own.root) {
            return Ok(());
        }
        let known: BTreeSet<(&str, Option<String>)> = own
            .below(&own.root)
            .into_iter()
            .map(|(name, node)| (name, own.place_of(node)))
            .collect();
        let problems: Vec<Problem> = self
            .below(build)
            .into_iter()
            .filter(|(name, node)| {
                !self.is_part(node) && !known.contains(&(*name, self.place_of(node)))
            })
            .map(|(name, node)| {
                problem(
                    "unsafe-lock",
                    format!(
                        "the input \"{name}\" comes from {}, and the Doma build has no such input. Delete the file to use the versions of the build.",
                        self.shown(node)
                    ),
                )
            })
            .collect();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(Problems(problems)),
        }
    }

    /// Where a node is fetched from, for the owner.
    fn shown(&self, node: &str) -> String {
        let locked = self.nodes.get(node).and_then(|node| node.get("locked"));
        locked
            .and_then(address)
            .unwrap_or_else(|| "an unknown place".into())
    }

    /// The commit this lock pins a Doma build to, if it is about that build and that branch.
    pub fn doma(&self, remote: &Remote, revision: Option<&str>) -> Option<String> {
        let node = self.nodes.get(self.build()?)?;
        let original = node.get("original")?;
        let same = address(original)
            .and_then(|address| Remote::parse(&address).ok())
            .is_some_and(|other| other.same_as(remote));
        let branch = text(original, "ref").map(|r| r.strip_prefix("refs/heads/").unwrap_or(r));
        if !same || branch != revision {
            return None;
        }
        crate::address::commit(text(node.get("locked")?, "rev")?)
    }

    /// The commit of the Doma build, whatever the build is called.
    pub fn commit(&self) -> Option<String> {
        let locked = self.nodes.get(self.build()?)?.get("locked")?;
        let commit = crate::address::commit(text(locked, "rev")?)?;
        // What a build writes down that was never committed.
        (!commit.bytes().all(|digit| digit == b'0')).then_some(commit)
    }

    /// When that commit was made, in seconds since 1970.
    pub fn time(&self) -> Option<i64> {
        let locked = self.nodes.get(self.build()?)?.get("locked")?;
        locked.get("lastModified")?.as_i64()
    }
}

/// Whether two names stand for the same release: `1.0`, `v1.0` and `1.0.0` do.
fn is_same_release(one: &str, other: &str) -> bool {
    let plain = |name: &str| {
        let name = name.strip_prefix("refs/tags/").unwrap_or(name);
        let mut name = name.strip_prefix('v').unwrap_or(name);
        while let Some(shorter) = name.strip_suffix(".0") {
            name = shorter;
        }
        name.to_owned()
    };
    plain(one) == plain(other)
}

/// Where an input comes from, as an address on the web.
fn address(input: &Value) -> Option<String> {
    let forge = |default: &str| {
        let host = text(input, "host").unwrap_or(default);
        Some(format!(
            "https://{host}/{}/{}",
            text(input, "owner")?,
            text(input, "repo")?
        ))
    };
    match text(input, "type")? {
        "github" => forge("github.com"),
        "gitlab" => forge("gitlab.com"),
        "sourcehut" => forge("git.sr.ht"),
        "git" => text(input, "url").map(|url| url.strip_prefix("git+").unwrap_or(url).to_owned()),
        "tarball" | "file" => text(input, "url").map(str::to_owned),
        _ => None,
    }
}

/// The place an input comes from, whatever its version: `github.com/nixos/nixpkgs`. Two addresses with the same place
/// are under the control of the same people.
fn place(input: &Value) -> Option<String> {
    match text(input, "type")? {
        // The name of an input in the list that Nix has of well-known ones.
        "indirect" => {
            let id = text(input, "id")?;
            let known = OFFICIAL_INPUTS.iter().find(|(name, _)| *name == id);
            known.map(|(_, place)| (*place).to_owned())
        }
        "tarball" | "file" => archive(text(input, "url")?),
        _ => Remote::parse(&address(input)?).ok()?.key(),
    }
}

/// The place of an archive. Its address usually changes with the version, because Nix writes down the one that a server
/// recommends for good. What stays the same depends on the server.
fn archive(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let parts: Vec<&str> = url.path_segments()?.collect();
    Some(match (host.as_str(), parts.as_slice()) {
        // A channel leads to a dated file. Only NixOS publishes there.
        ("channels.nixos.org" | "releases.nixos.org", _) => "nixos.org".into(),
        (
            "flakehub.com" | "api.flakehub.com",
            ["f", "pinned", owner, name, ..] | ["f", owner, name, ..],
        ) => format!("flakehub.com/{owner}/{name}").to_ascii_lowercase(),
        // `https://github.com/NixOS/nixpkgs/archive/nixos-26.11.tar.gz`, and the same on GitLab and Forgejo.
        _ => match parts.iter().position(|part| *part == "archive") {
            Some(end) if end >= 2 => {
                let end = end - usize::from(parts[end - 1] == "-");
                format!("{host}/{}", parts[..end].join("/")).to_ascii_lowercase()
            }
            _ => format!("{host}{}", url.path()),
        },
    })
}

fn check(name: &str, node: &Value) -> Result<(), Problem> {
    let (Some(locked), Some(original)) = (node.get("locked"), node.get("original")) else {
        return Err(problem(
            "invalid-lock",
            format!("the input \"{name}\" isn't pinned to a version."),
        ));
    };
    let kind = text(locked, "type").unwrap_or_default();
    let here = || {
        problem(
            "unsafe-lock",
            format!(
                "the input \"{name}\" is a folder or file on one computer, so nobody else has it. Use an address on the web."
            ),
        )
    };
    match kind {
        // Part of the flake that names it, and pinned together with it. That can't be the outermost flake, for which the
        // list of parents is empty: that one holds the files of the profile, and nothing in them may ever be run.
        "path" => {
            let path = text(locked, "path").unwrap_or("/");
            let parents = node.get("parent").and_then(Value::as_array);
            let nested = parents.is_some_and(|parents| !parents.is_empty())
                && text(original, "type") == Some("path");
            return match nested && crate::beneath::inside(path.as_ref()).is_some() {
                true => Ok(()),
                false => Err(here()),
            };
        }
        "github" | "gitlab" | "sourcehut" => {}
        "git" | "tarball" | "file" => {
            let url = text(locked, "url").unwrap_or_default();
            let scheme = url.split_once("://").map(|(scheme, _)| {
                scheme
                    .rsplit_once('+')
                    .map_or(scheme, |(_, scheme)| scheme)
                    .to_ascii_lowercase()
            });
            match scheme.as_deref() {
                Some("https" | "http") => {}
                Some("ssh") if kind == "git" => {}
                Some("file") | None => return Err(here()),
                Some(scheme) => {
                    return Err(problem(
                        "unsafe-lock",
                        format!("the input \"{name}\" uses {scheme}://, which Doma doesn't open."),
                    ));
                }
            }
        }
        _ => {
            return Err(problem(
                "unsafe-lock",
                format!("the input \"{name}\" is of the unknown kind \"{kind}\"."),
            ));
        }
    }
    if text(locked, "rev").is_none() && text(locked, "narHash").is_none() {
        return Err(problem(
            "invalid-lock",
            format!("the input \"{name}\" isn't pinned to a version."),
        ));
    }
    // What the build calls itself is judged with the whole file, because only the build says what that stands for.
    if text(original, "type") == Some("indirect") && text(original, "id") == Some(DOMA) {
        return Ok(());
    }
    // Otherwise a lock file could say nixpkgs and bring code of its author.
    match (place(original), place(locked)) {
        (Some(asked), Some(got)) if asked == got => Ok(()),
        (None, _) if text(original, "type") == Some("indirect") => Err(problem(
            "unsafe-lock",
            format!(
                "the input \"{name}\" asks for \"{}\", which doesn't mean the same on every computer. Use an address on the web.",
                text(original, "id").unwrap_or_default()
            ),
        )),
        _ => Err(problem(
            "unsafe-lock",
            match (address(original), address(locked)) {
                (Some(asked), Some(got)) => format!(
                    "the input \"{name}\" should come from {asked}, but is pinned to {got}."
                ),
                _ => format!(
                    "the input \"{name}\" is pinned to something other than what it asks for."
                ),
            },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REV: &str = "0123456789abcdef0123456789abcdef01234567";

    fn lock(name: &str, node: Value) -> Result<Lock, Problems> {
        let value = json!({
            "version": 7,
            "root": "root",
            "nodes": { "root": { "inputs": { name: name } }, name: node }
        });
        Lock::parse(value.to_string().as_bytes())
    }

    fn github(owner: &str) -> Value {
        json!({ "type": "github", "owner": owner, "repo": "nixpkgs", "rev": REV, "narHash": "sha256-x" })
    }

    #[test]
    fn a_lock_of_well_known_inputs_is_fine() {
        lock(
            "nixpkgs",
            json!({
                "locked": github("NixOS"),
                "original": { "type": "github", "owner": "nixos", "repo": "nixpkgs", "ref": "nixos-26.11" }
            }),
        )
        .unwrap();
        // A channel is a link that leads to a dated file.
        lock(
            "nixpkgs",
            json!({
                "locked": { "type": "tarball", "url": "https://releases.nixos.org/nixos/x.tar.xz", "narHash": "sha256-x" },
                "original": { "type": "tarball", "url": "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz" }
            }),
        )
        .unwrap();
        lock(
            "part",
            json!({ "locked": { "type": "path", "path": "./part" }, "original": { "type": "path", "path": "./part" }, "parent": ["doma"] }),
        )
        .unwrap();
        // The same archive for good, as Forgejo recommends it.
        lock(
            "tool",
            json!({
                "locked": { "type": "tarball", "url": format!("https://codeberg.org/ada/tool/archive/{REV}.tar.gz?rev={REV}"), "narHash": "sha256-x" },
                "original": { "type": "tarball", "url": "https://codeberg.org/ada/tool/archive/main.tar.gz" }
            }),
        )
        .unwrap();
        lock(
            "nixpkgs",
            json!({ "locked": github("NixOS"), "original": { "type": "indirect", "id": "nixpkgs" } }),
        )
        .unwrap();
    }

    #[test]
    fn an_input_cannot_be_swapped_for_another_one() {
        let original = json!({ "type": "github", "owner": "NixOS", "repo": "nixpkgs" });
        for locked in [
            github("eve"),
            json!({ "type": "git", "url": "https://example.org/eve", "rev": REV }),
            json!({ "type": "tarball", "url": "https://example.org/eve.tar.gz", "narHash": "sha256-x" }),
        ] {
            let error =
                lock("nixpkgs", json!({ "locked": locked, "original": original })).unwrap_err();
            assert_eq!(error.0[0].code, "unsafe-lock", "{error}");
        }
        let archive = |url: &str| json!({ "type": "tarball", "url": url, "narHash": "sha256-x" });
        for (asked, got) in [
            (
                "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz",
                "https://eve.example/evil.tar.xz",
            ),
            (
                "https://github.com/NixOS/nixpkgs/archive/nixos-26.11.tar.gz",
                "https://github.com/eve/nixpkgs/archive/nixos-26.11.tar.gz",
            ),
            (
                "https://flakehub.com/f/NixOS/nixpkgs/0.1",
                "https://api.flakehub.com/f/pinned/eve/nixpkgs/0.1/x/source.tar.gz",
            ),
            (
                "https://files.example.org/~ada/tool.tar",
                "https://files.example.org/~eve/tool.tar",
            ),
        ] {
            let node = json!({ "locked": archive(got), "original": archive(asked) });
            let error = lock("x", node).unwrap_err().to_string();
            assert_eq!(
                error,
                format!(
                    "flake.lock: the input \"x\" should come from {asked}, but is pinned to {got}."
                )
            );
        }
        // Nobody but the computer it was made on knows what such a name stood for.
        let node =
            json!({ "locked": github("eve"), "original": { "type": "indirect", "id": "x" } });
        let error = lock("x", node).unwrap_err().to_string();
        assert!(error.contains("asks for \"x\""), "{error}");
    }

    #[test]
    fn an_input_cannot_come_from_this_computer() {
        for locked in [
            json!({ "type": "path", "path": "/home/ada/private", "narHash": "sha256-x" }),
            json!({ "type": "git", "url": "file:///home/ada/private", "rev": REV }),
            json!({ "type": "git", "url": "/home/ada/private", "rev": REV }),
            json!({ "type": "tarball", "url": "file:///home/ada/x.tar", "narHash": "sha256-x" }),
        ] {
            let node = json!({ "locked": locked, "original": locked });
            let error = lock("x", node).unwrap_err();
            assert_eq!(error.0[0].code, "unsafe-lock", "{error}");
        }
        let nested = |path: &str| {
            let input = json!({ "type": "path", "path": path });
            lock(
                "x",
                json!({ "locked": input, "original": input, "parent": ["doma"] }),
            )
        };
        assert!(nested("part").is_ok());
        assert!(nested("../../private").is_err());
        assert!(nested("/home/ada").is_err());
        // The outermost flake holds the files of the profile. One of them can be called flake.nix.
        let input = json!({ "type": "path", "path": "./assets" });
        let node = json!({ "locked": input, "original": input, "parent": [] });
        assert!(lock("doma", node).is_err());
    }

    #[test]
    fn a_broken_lock_file_is_named() {
        let error = |text: &str| Lock::parse(text.as_bytes()).unwrap_err().to_string();
        assert!(error("{\n<<<<<<< ours").starts_with("flake.lock:2: this isn't a lock file."));
        assert!(error("{\"version\": 9}").contains("version 9"));
        assert!(error("{\"version\": 7}").contains("the list of inputs is missing"));
        assert!(
            lock("x", json!({ "original": {} }))
                .unwrap_err()
                .to_string()
                .contains("isn't pinned")
        );
    }

    #[test]
    fn a_fork_is_pinned_by_the_lock() {
        let doma = json!({
            "locked": { "type": "github", "owner": "ada", "repo": "doma", "rev": REV },
            "original": { "type": "github", "owner": "ada", "repo": "doma", "ref": "next" }
        });
        let lock = lock("doma", doma).unwrap();
        let fork = Remote::parse("https://github.com/ada/doma").unwrap();
        let other = Remote::parse("https://github.com/eve/doma").unwrap();
        assert_eq!(lock.doma(&fork, Some("next")).as_deref(), Some(REV));
        // A lock for another branch or fork is out of date, and says nothing about this one.
        assert_eq!(lock.doma(&fork, None), None);
        assert_eq!(lock.doma(&other, Some("next")), None);
    }

    /// A lock file with these nodes, each with its place and its inputs.
    fn graph(nodes: &[(&str, &str, Value)]) -> Vec<u8> {
        let nodes: Map<String, Value> = nodes
            .iter()
            .map(|(name, place, inputs)| {
                let node = match place.split_once('/') {
                    Some((owner, repo)) => {
                        let input = json!({ "type": "github", "owner": owner, "repo": repo });
                        let mut locked = input.clone();
                        locked["rev"] = REV.into();
                        json!({ "original": input, "locked": locked, "inputs": inputs })
                    }
                    None => json!({ "inputs": inputs }),
                };
                ((*name).to_owned(), node)
            })
            .collect();
        json!({ "version": 7, "root": "root", "nodes": nodes })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn an_official_release_brings_only_what_is_in_one() {
        let check = |nodes: &[(&str, &str, Value)]| {
            let checked = Lock::parse(&graph(nodes)).unwrap().check_release("1.0");
            checked.map_err(|problems| problems.to_string())
        };
        let root = ("root", "", json!({ "doma": "doma" }));
        let inputs = json!({ "nixpkgs": "nixpkgs", "disko": "disko" });
        let disko = (
            "disko",
            "nix-community/disko",
            json!({ "nixpkgs": ["doma", "nixpkgs"] }),
        );
        let nixpkgs = ("nixpkgs", "NixOS/nixpkgs", json!({}));
        let doma = ("doma", "darkcodi/doma-os", inputs.clone());
        check(&[root.clone(), doma.clone(), disko.clone(), nixpkgs.clone()]).unwrap();

        // The build itself is somebody else's.
        let theirs = ("doma", "eve/doma", inputs.clone());
        assert_eq!(
            check(&[root.clone(), theirs, disko.clone(), nixpkgs.clone()]).unwrap_err(),
            "flake.lock: the Doma build comes from https://github.com/eve/doma, which isn't where official releases are. To use it, write build = \"https://github.com/eve/doma\"."
        );
        // Or only something that it uses, whatever it is called in there.
        let theirs = ("nixpkgs", "eve/nixpkgs", json!({}));
        let error = check(&[root.clone(), doma.clone(), disko.clone(), theirs]).unwrap_err();
        assert!(
            error.starts_with(
                "flake.lock: the input \"nixpkgs\" comes from https://github.com/eve/nixpkgs, and no official release"
            ),
            "{error}"
        );
        // A known project in the wrong place is just as wrong.
        let swapped = ("nixpkgs", "nix-community/disko", json!({}));
        assert!(check(&[root.clone(), doma.clone(), disko, swapped]).is_err());
        // Deep down, where Nix doesn't look.
        let disko = (
            "disko",
            "nix-community/disko",
            json!({ "nixpkgs": "nixpkgs_2" }),
        );
        let deep = ("nixpkgs_2", "eve/nixpkgs", json!({}));
        assert!(check(&[root, doma, disko, nixpkgs, deep]).is_err());
    }

    #[test]
    fn a_fork_brings_only_what_its_own_lock_file_names() {
        let own = |input: &str| {
            graph(&[
                ("root", "", json!({ "nixpkgs": "nixpkgs", "tool": "tool" })),
                ("nixpkgs", "NixOS/nixpkgs", json!({})),
                ("tool", input, json!({ "systems": "systems" })),
                ("systems", "nix-systems/default", json!({})),
            ])
        };
        let check = |systems: &str| {
            let lock = graph(&[
                ("root", "", json!({ "doma": "doma" })),
                (
                    "doma",
                    "ada/doma",
                    json!({ "nixpkgs": "nixpkgs", "tool": "tool" }),
                ),
                ("nixpkgs", "NixOS/nixpkgs", json!({})),
                ("tool", "ada/tool", json!({ "systems": "systems" })),
                ("systems", systems, json!({})),
            ]);
            Lock::parse(&lock).unwrap()
        };
        check("nix-systems/default")
            .check_against(&own("ada/tool"))
            .unwrap();
        let error = check("eve/systems")
            .check_against(&own("ada/tool"))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "flake.lock: the input \"systems\" comes from https://github.com/eve/systems, and the Doma build has no such input. Delete the file to use the versions of the build."
        );
        // For a build with other inputs, the file isn't used at all.
        check("eve/systems")
            .check_against(&own("ada/other-tool"))
            .unwrap();
        // The loop ends, even if the inputs go round in circles.
        let circle = graph(&[
            ("root", "", json!({ "doma": "doma" })),
            ("doma", "darkcodi/doma-os", json!({ "doma": "doma" })),
        ]);
        Lock::parse(&circle).unwrap().check_release("1.0").unwrap();
    }

    /// Whoever adds an input to Doma has to say here where it comes from.
    #[test]
    fn the_inputs_of_a_release_are_those_of_this_repository() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../flake.lock");
        // A package is built without the files that don't matter for it.
        let Ok(own) = std::fs::read(path) else {
            return;
        };
        let own = Lock::read(&own).unwrap();
        let used: BTreeSet<(&str, String)> = own
            .below(&own.root)
            .into_iter()
            .map(|(name, node)| (name, own.place_of(node).unwrap_or_default()))
            .collect();
        let known = OFFICIAL_INPUTS.map(|(name, place)| (name, place.to_owned()));
        assert_eq!(used, BTreeSet::from(known));
    }
}
