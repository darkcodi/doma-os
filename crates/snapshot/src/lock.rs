//! `flake.lock`: the exact version of every input. Nix evaluates what it names, so a lock file from someone else
//! may pin the inputs of a Doma build, but not swap them for others.

use crate::address::Remote;
use doma_profile::{Problem, Problems};
use serde_json::{Map, Value};

pub(crate) const FILE: &str = "flake.lock";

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
        let lock = Lock { nodes, root };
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

    /// The commit this lock pins a Doma build to, if it is about that build and that branch.
    pub fn doma(&self, remote: &Remote, revision: Option<&str>) -> Option<String> {
        let name = text(self.nodes.get(&self.root)?.get("inputs")?, "doma")?;
        let node = self.nodes.get(name)?;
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
}

/// Where an input comes from, as an address of a repository.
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
        _ => None,
    }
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
        // Part of the flake that names it, and pinned together with it.
        "path" => {
            let path = text(locked, "path").unwrap_or("/");
            let nested = node.get("parent").is_some_and(|parent| !parent.is_null());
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
    // Nix compares `original` with what the build asks for and then fetches `locked`. If the two disagreed, a lock
    // file could replace nixpkgs with code of its author.
    if let (Some(asked), Some(got)) = (address(original), address(locked)) {
        let same = match (Remote::parse(&asked), Remote::parse(&got)) {
            (Ok(asked), Ok(got)) => asked.same_as(&got),
            _ => asked == got,
        };
        if !same {
            return Err(problem(
                "unsafe-lock",
                format!("the input \"{name}\" should come from {asked}, but is pinned to {got}."),
            ));
        }
    } else if address(original).is_some() {
        return Err(problem(
            "unsafe-lock",
            format!("the input \"{name}\" is pinned to something other than what it asks for."),
        ));
    }
    Ok(())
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
            json!({ "locked": { "type": "path", "path": "./part" }, "original": { "type": "path", "path": "./part" }, "parent": [] }),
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
                json!({ "locked": input, "original": input, "parent": [] }),
            )
        };
        assert!(nested("../../private").is_err());
        assert!(nested("/home/ada").is_err());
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
}
