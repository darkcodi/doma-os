//! A scheduling hint only. Each job still runs in its own sandbox, and sccache
//! alone decides whether the inputs of two compiler calls actually match.

use crate::request::{Request, read};
use crate::{Job, broker, tools};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) type Key = [u8; 32];

pub(crate) fn key(job: &Job, request: &Request) -> Option<Key> {
    // Keep the common warm path cheap. The server creates an empty private
    // target for each new worktree before handing it to the engine.
    if job.project_key.is_empty()
        || request.check
        || request.release
        || !request.targets.is_empty()
        || request.custom_sources
        || !job.cwd.as_os_str().is_empty()
        || request.manifest != Path::new("Cargo.toml")
        || job.target.read_dir().ok()?.next().is_some()
    {
        return None;
    }
    let end = job
        .args
        .iter()
        .position(|a| a == "--")
        .unwrap_or(job.args.len());
    let args = &job.args[..end];
    if args
        .iter()
        .any(|a| a == "--config" || a.starts_with("--config="))
        || job.workspace.join(".cargo").symlink_metadata().is_ok()
    {
        return None;
    }
    // Compare the server's project identity (including the paired client),
    // never the repository URL. Test filters after -- don't change the build.
    let options = serde_json::to_vec(&(
        &job.project_key,
        args,
        &job.env,
        &request.channel,
        job.explicit_toolchain,
        &job.tools.defaults,
        &job.tools.project,
        job.permissions,
    ))
    .ok()?;
    let manifest = read(&job.workspace, Path::new("Cargo.toml"), 4 * 1024 * 1024)?;
    let lock = read(&job.workspace, Path::new("Cargo.lock"), 16 * 1024 * 1024)?;
    if !lock.windows(9).any(|b| b == b"registry+") {
        return None;
    }
    let mut hash = Sha256::new();
    for input in [options, manifest, lock] {
        hash.update((input.len() as u64).to_le_bytes());
        hash.update(input);
    }
    Some(hash.finalize().into())
}

pub(crate) fn available() -> bool {
    tools::usable("sccache").is_some() && broker::available()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cold_hint_requires_matching_build_inputs_and_an_empty_target() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let make = |name: &str| -> anyhow::Result<Job> {
            let workspace = dir.path().join(name);
            let target = workspace.join("target");
            fs::create_dir_all(&target)?;
            fs::write(workspace.join("Cargo.toml"), "[package]\nname='app'")?;
            fs::write(workspace.join("Cargo.lock"), "source='registry+example'")?;
            Ok(Job {
                project_key: "client/workspace".into(),
                workspace,
                target,
                args: ["test", "-p", "app", "--", name].map(String::from).into(),
                ..Job::default()
            })
        };
        let hint = |job: &Job| key(job, &Request::parse(job).unwrap());
        let first = hint(&make("first")?).unwrap();
        let mut other = make("second")?;
        assert_eq!(hint(&other), Some(first));
        other.project_key = "another/client".into();
        assert_ne!(hint(&other), Some(first));
        other.project_key = "client/workspace".into();
        other.env.insert("RUSTFLAGS".into(), "--cfg another".into());
        assert_ne!(hint(&other), Some(first));
        other.env.clear();
        other.args.splice(1..1, ["--all-features".into()]);
        assert_ne!(hint(&other), Some(first));
        other.args.remove(1);
        fs::write(
            other.workspace.join("Cargo.lock"),
            "source='registry+other'",
        )?;
        assert_ne!(hint(&other), Some(first));
        other.args[0] = "check".into();
        assert_eq!(hint(&other), None);
        other.args[0] = "test".into();
        assert!(hint(&other).is_some());
        fs::write(other.target.join("previous"), "")?;
        assert_eq!(hint(&other), None);
        Ok(())
    }
}
