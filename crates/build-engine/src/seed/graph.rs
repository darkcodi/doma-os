//! The dependency cache follows what Cargo resolved from outside the checkout.
//! Local package changes still invalidate the exact command and fetch records.

use super::{PUBLIC, hex, package};
use crate::request::read;
use crate::{Job, Lockfile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    version: u8,
    package: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

pub(super) struct Graph {
    pub key: [u8; 32],
    pub registry: BTreeSet<PathBuf>,
}

fn version(value: &str) -> bool {
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let leading_zero = |s: &str| s.len() > 1 && s.starts_with('0');
    let mut core = value;
    for separator in ['+', '-'] {
        if let Some((left, suffix)) = core.split_once(separator) {
            if suffix.split('.').any(|s| {
                s.is_empty()
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || (separator == '-' && numeric(s) && leading_zero(s))
            }) {
                return false;
            }
            core = left;
        }
    }
    let mut parts = core.split('.');
    (0..3).all(|_| parts.next().is_some_and(|s| numeric(s) && !leading_zero(s)))
        && parts.next().is_none()
}

pub(super) fn resolve(job: &Job, changes: &[Lockfile]) -> Option<Graph> {
    let lock = read(&job.workspace, Path::new("Cargo.lock"), 16 * 1024 * 1024)?;
    let manifest = read(&job.workspace, Path::new("Cargo.toml"), 4 * 1024 * 1024)?;
    let graph = parse(&manifest, &lock)?;
    match changes {
        [] => Some(graph),
        [updated] if updated.relative == Path::new("Cargo.lock") => {
            let resolved = parse(&manifest, &updated.contents)?;
            (resolved.key == graph.key).then_some(resolved)
        }
        _ => None,
    }
}

fn parse(manifest: &[u8], lock: &[u8]) -> Option<Graph> {
    let doc: toml::Value = toml::from_str(std::str::from_utf8(manifest).ok()?).ok()?;
    let lock: Lock = toml::from_str(std::str::from_utf8(lock).ok()?).ok()?;
    if !matches!(lock.version, 3 | 4)
        || lock.package.len() > 16_384
        || doc.get("patch").is_some()
        || doc.get("replace").is_some()
    {
        return None;
    }
    let mut registry = BTreeSet::new();
    let mut local = BTreeSet::new();
    let mut external = BTreeMap::new();
    let mut names = BTreeMap::new();
    for entry in &lock.package {
        if !package(&entry.name) || !version(&entry.version) {
            return None;
        }
        let Some(origin) = entry.source.as_deref() else {
            if entry.checksum.is_some() || !local.insert(entry.name.as_str()) {
                return None;
            }
            continue;
        };
        // The entire Git URL, query and revision remain in the digest. Git
        // packages can affect registry builds but never donate a unit.
        if origin == PUBLIC && hex(entry.checksum.as_deref()?, 64) {
            registry.insert(PathBuf::from(&entry.name));
        } else if !origin.strip_prefix("git+https://").is_some_and(|git| {
            git.rsplit_once('#').is_some_and(|(url, rev)| {
                !url.is_empty() && !url.contains('#') && (hex(rev, 40) || hex(rev, 64))
            })
        }) || entry.checksum.is_some()
        {
            return None;
        }
        let key = (entry.name.as_str(), entry.version.as_str());
        if external.insert(key, entry).is_some() {
            return None;
        }
        let origins = names.entry(entry.name.as_str()).or_insert((origin, 0usize));
        if origins.0 != origin {
            return None;
        }
        origins.1 += 1;
    }
    if registry.is_empty() || local.iter().any(|name| names.contains_key(*name)) {
        return None;
    }
    for entry in external.values() {
        // An edge into a path package would make the external outputs depend
        // on local files that were deliberately omitted from this key.
        for dependency in &entry.dependencies {
            if let Some((name, version)) = dependency.split_once(' ') {
                if !external.contains_key(&(name, version)) {
                    return None;
                }
            } else if names
                .get(dependency.as_str())
                .is_none_or(|(_, count)| *count != 1)
            {
                return None;
            }
        }
    }
    // Only Cargo's root manifest can supply these settings. Workspace
    // membership, local dependency declarations and version bumps do not
    // by themselves change the externally resolved graph.
    let controls = [
        "profile",
        "cargo-features",
        "workspace.resolver",
        "package.resolver",
        "package.edition",
        "workspace.package.edition",
        "package.rust-version",
        "workspace.package.rust-version",
        "workspace.metadata.doma",
        "package.metadata.doma",
    ]
    .map(|path| path.split('.').try_fold(&doc, |value, key| value.get(key)));
    let packages: Vec<_> = external.into_values().collect();
    let bytes = serde_json::to_vec(&(lock.version, controls, packages)).ok()?;
    Some(Graph {
        key: Sha256::digest(bytes).into(),
        registry,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domas_dependency_graph_includes_the_pinned_git_packages() {
        let root = include_bytes!("../../../../Cargo.toml");
        let lock = include_str!("../../../../Cargo.lock");
        let first = parse(root, lock.as_bytes()).unwrap();
        assert!(first.registry.contains(Path::new("anyhow")));
        assert!(!first.registry.contains(Path::new("doma-build-engine")));
        assert!(!first.registry.contains(Path::new("smithay")));
        let Some((_, after)) = lock.split_once("source = \"git+https://") else {
            panic!("Expected a pinned Git dependency");
        };
        let pin = after.split_once('#').unwrap().1.split('"').next().unwrap();
        let changed = lock.replace(&format!("#{pin}"), &format!("#{}", "0".repeat(pin.len())));
        assert_ne!(first.key, parse(root, changed.as_bytes()).unwrap().key);
    }

    #[test]
    fn only_local_members_can_change_without_invalidating_the_external_graph() {
        let root = "[workspace]\nresolver='3'\nmembers=['app']\n[profile.dev]\nopt-level=1";
        let external = format!(
            "\n[[package]]\nname='dep'\nversion='1.0.0'\nsource='{PUBLIC}'\nchecksum='{}'",
            "f".repeat(64)
        );
        let api = "\n[[package]]\nname='api'\nversion='1.0.0'\nsource='git+https://example.org/api#0123456789abcdef0123456789abcdef01234567'\ndependencies=['dep']";
        let lock = format!("version=4{external}{api}");
        let hash =
            |doc: &str, lock: &str| parse(doc.as_bytes(), lock.as_bytes()).map(|graph| graph.key);
        let original = hash(root, &lock).unwrap();
        let local =
            format!("{lock}\n[[package]]\nname='app'\nversion='1.1.0'\ndependencies=['api']");
        assert_eq!(hash(&root.replace("app", "new"), &local), Some(original));
        for doc in [
            root.replace("level=1", "level=2"),
            root.replace("'3'", "'2'"),
        ] {
            assert_ne!(hash(&doc, &lock).unwrap(), original);
        }
        for changed in [
            lock.replace(&"f".repeat(64), &"e".repeat(64)),
            lock.replace("dependencies=['dep']", "dependencies=[]"),
            lock.replace("example.org", "other.org"),
            lock.replace("1.0.0", "1.0.1"),
        ] {
            assert_ne!(hash(root, &changed).unwrap(), original);
        }
        for bad in [
            format!("{lock}{external}"),
            format!("{lock}\n[[package]]\nname='dep'\nversion='1.1.0'"),
            local.replace("dependencies=['dep']", "dependencies=['app']"),
            lock.replace(&"f".repeat(64), "broken"),
            lock.replace("0123456789abcdef0123456789abcdef01234567", "HEAD"),
            lock.replace(PUBLIC, "path+file:///workspace/dep"),
        ] {
            assert!(hash(root, &bad).is_none(), "{bad}");
        }
        assert!(hash(&format!("{root}\n[patch.crates-io]"), &lock).is_none());
    }
}
