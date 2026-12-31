//! A scheduling hint for empty targets. Only the seed store and Cargo decide
//! which files can actually be reused.

use crate::request::Request;
use crate::{Job, ToolProject, seed};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    settings: [u8; 32],
    // One bit per registry package in the server's sorted lockfile catalog.
    dependencies: Arc<[u64]>,
}

impl Key {
    pub fn benefits_from(&self, running: &Self) -> bool {
        if self.settings != running.settings
            || self.dependencies.len() != running.dependencies.len()
        {
            return false;
        }
        // Don't delay a large build for a small one which happens to share
        // one ubiquitous crate. The running job should cover at least half.
        let mut wanted = 0;
        let mut shared = 0;
        for (want, building) in self.dependencies.iter().zip(running.dependencies.iter()) {
            wanted += want.count_ones();
            shared += (want & building).count_ones();
        }
        shared * 2 >= wanted
    }

    #[cfg(test)]
    pub fn example(n: u8, dependencies: u64) -> Self {
        Self {
            settings: [n; 32],
            dependencies: Arc::from([dependencies]),
        }
    }
}

// The catalog already records the reverse edges of Cargo.lock. Follow them
// from -p to the registry packages reachable through all local libraries.
// Features and target conditions make this an estimate, never a cache key.
fn dependencies<'a>(project: &'a ToolProject, packages: &[&'a str]) -> Option<Arc<[u64]>> {
    if packages.is_empty() || project.packages.len() > 16_384 {
        return None;
    }
    let mut edges = HashMap::<_, Vec<_>>::new();
    let mut count = 0usize;
    for package in &project.packages {
        // A newly added workspace member must not shift any registry bit.
        let index = package.source.starts_with("registry+").then(|| {
            let index = count;
            count += 1;
            index
        });
        for user in &package.used_by {
            edges
                .entry(user.as_str())
                .or_default()
                .push((package.name.as_str(), index));
        }
    }
    let mut bits = vec![0u64; count.div_ceil(64)];
    let mut pending = packages.to_vec();
    let mut seen = HashSet::new();
    while let Some(name) = pending.pop() {
        if !seen.insert(name) {
            continue;
        }
        for &(child, index) in edges.get(name).into_iter().flatten() {
            pending.push(child);
            if let Some(index) = index {
                bits[index / 64] |= 1 << (index % 64);
            }
        }
    }
    bits.iter().any(|&word| word != 0).then(|| bits.into())
}

pub(crate) fn key(job: &Job, request: &Request) -> Option<Key> {
    // Keep the usual warm path cheap, even if a new dependency would benefit.
    if job.target.read_dir().ok()?.next().is_some() {
        return None;
    }
    let args = seed::eligible(job, request)?;
    let packages: Vec<_> = args
        .iter()
        .filter_map(|arg| arg.strip_prefix("--package="))
        .collect();
    // Without a usable graph, match only identical normalized invocations.
    let dependencies = job
        .tools
        .catalog
        .as_ref()
        .and_then(|p| dependencies(p, &packages));
    let flags: Vec<_> = args
        .iter()
        .filter(|arg| {
            dependencies.is_none()
                || !matches!(
                    arg.split('=').next(),
                    Some("--package" | "--lib" | "--test" | "--bin" | "--example" | "--bench")
                )
        })
        .collect();
    let options = serde_json::to_vec(&(
        &job.project_key,
        seed::graph(job)?,
        flags,
        &job.env,
        &request.channel,
        job.explicit_toolchain,
        &request.overrides.one,
        &job.tools.defaults,
        &job.tools.project,
        job.permissions,
    ))
    .ok()?;
    Some(Key {
        settings: Sha256::digest(options).into(),
        dependencies: dependencies.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cold_hint_matches_related_packages_only_and_skips_warm_targets() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let make = |name: &str| -> anyhow::Result<Job> {
            let workspace = dir.path().join(name);
            let target = workspace.join("target");
            fs::create_dir_all(&target)?;
            fs::write(workspace.join("Cargo.toml"), "[workspace]\nmembers=[]")?;
            fs::write(
                workspace.join("Cargo.lock"),
                r#"
                version = 4
                [[package]]
                name = "app"
                version = "0.1.0"
                dependencies = ["shared"]
                [[package]]
                name = "other"
                version = "0.1.0"
                dependencies = ["shared", "extra"]
                [[package]]
                name = "unrelated"
                version = "0.1.0"
                dependencies = ["extra"]
                [[package]]
                name = "shared"
                version = "0.1.0"
                dependencies = ["library"]
                [[package]]
                name = "library"
                version = "1.0.0"
                source = "registry+https://github.com/rust-lang/crates.io-index"
                checksum = "0000000000000000000000000000000000000000000000000000000000000000"
                [[package]]
                name = "extra"
                version = "1.0.0"
                source = "registry+https://github.com/rust-lang/crates.io-index"
                checksum = "1111111111111111111111111111111111111111111111111111111111111111"
                "#,
            )?;
            let mut job = Job {
                project_key: "client/workspace".into(),
                workspace,
                target,
                args: ["test", "-p", "app", "--", name].map(String::from).into(),
                ..Job::default()
            };
            job.tools.catalog = Some(ToolProject::inspect(&job, "", "", false)?);
            Ok(job)
        };
        let hint = |job: &Job| key(job, &Request::parse(job).unwrap());
        let first = hint(&make("first")?).unwrap();
        let mut other = make("second")?;
        assert_eq!(hint(&other).as_ref(), Some(&first));
        // Editing a path dependency can change both files without changing
        // what Cargo must build from the registry.
        fs::write(
            other.workspace.join("Cargo.toml"),
            "[workspace]\nmembers=['aaa-local']",
        )?;
        let lockfile = other.workspace.join("Cargo.lock");
        let mut lock = fs::read_to_string(&lockfile)?.replacen("shared", "aaa-local", 1);
        lock.push_str(
            "\n[[package]]\nname='aaa-local'\nversion='1.0.0'\ndependencies=['shared']\n",
        );
        fs::write(&lockfile, &lock)?;
        other.tools.catalog = Some(ToolProject::inspect(&other, "", "", false)?);
        assert_eq!(hint(&other).as_ref(), Some(&first));
        fs::write(&lockfile, lock.replace("00000000", "22222222"))?;
        assert!(!hint(&other).unwrap().benefits_from(&first));
        fs::write(&lockfile, lock)?;
        other.args[2] = "other".into();
        other
            .args
            .splice(3..3, ["--test".into(), "other_cases".into()]);
        assert!(hint(&other).unwrap().benefits_from(&first));
        other.args.drain(3..5);
        other.args[2] = "unrelated".into();
        assert!(!hint(&other).unwrap().benefits_from(&first));
        other.args[2] = "app".into();
        other.project_key = "another/client".into();
        assert_ne!(hint(&other).as_ref(), Some(&first));
        other.project_key = "client/workspace".into();
        other.env.insert("RUSTFLAGS".into(), "--cfg another".into());
        assert_ne!(hint(&other).as_ref(), Some(&first));
        other.env.clear();
        other.args.splice(1..1, ["--all-features".into()]);
        assert_ne!(hint(&other).as_ref(), Some(&first));
        other.args.remove(1);
        other.args = ["check", "-p", "app"].map(String::from).into();
        assert!(!hint(&other).unwrap().benefits_from(&first));
        fs::write(other.target.join("previous"), "")?;
        assert!(hint(&other).is_none());
        Ok(())
    }
}
