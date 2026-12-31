//! Run from the root of a dedicated, persistent Doma worktree. The Build
//! Server's warm cache follows that path, independent of its local output
//! folder. Write only a candidate, never a source pin or published files.
use anyhow::{Context, Result, bail, ensure};
use doma_programs::{METADATA, Manifest, Pack, System, linux, pack, pack_system, recipe, verify};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    env, fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const CALC: &str = "doma-calculator";
const MAIL: &str = "doma-mail";
const PIN: &str = "nix/archives.json";
type Apps = BTreeSet<&'static str>;

fn output(program: &str, args: &[&str]) -> Result<String> {
    let result = Command::new(program).args(args).output()?;
    ensure!(
        result.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}

fn git(args: &[&str]) -> Result<String> {
    output("git", args)
}

fn ancestor(rev: &str, head: &str) -> Result<()> {
    ensure!(
        rev.len() == 40
            && rev
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "expected a full commit SHA"
    );
    ensure!(
        git(&["cat-file", "-t", rev])?.trim() == "commit",
        "expected a commit"
    );
    git(&["merge-base", "--is-ancestor", rev, head]).context("not an ancestor of the source")?;
    Ok(())
}

// A queued build can refresh its inputs. Catch even a file edited and then
// put back while we waited, and refuse indexes that hide local changes.
fn checkpoint(head: &str) -> Result<Vec<(i64, i64, u64)>> {
    let mut stamps = Vec::new();
    for entry in git(&["ls-files", "-vz"])?.split_terminator('\0') {
        let path = entry
            .strip_prefix("H ")
            .context("hidden or incomplete checkout")?;
        let meta = fs::symlink_metadata(path)?;
        ensure!(meta.is_file(), "unexpected link or submodule at {path}");
        stamps.push((meta.ctime(), meta.ctime_nsec(), meta.ino()));
    }
    ensure!(
        git(&["status", "--porcelain=v1", "-z", "-uall"])?.is_empty()
            && git(&["rev-parse", "HEAD"])?.trim() == head,
        "the checkout must stay clean at {head}"
    );
    Ok(stamps)
}

fn classify(paths: &str) -> Result<Apps> {
    let mut apps = Apps::new();
    for path in paths.split_terminator('\0') {
        if METADATA
            .lines()
            .any(|entry| path == entry || (entry.ends_with('/') && path.starts_with(entry)))
        {
            continue;
        }
        let app = if path.starts_with("apps/calculator/src/") {
            CALC
        } else if path.starts_with("apps/mail/src/") || path.starts_with("crates/mail/src/") {
            MAIL
        } else {
            bail!("{path} changed outside the supported apps. Prepare a new baseline.");
        };
        ensure!(
            !path.contains("/src/bin/"),
            "additional helpers need a new baseline: {path}"
        );
        apps.insert(app);
    }
    Ok(apps)
}

fn changed(from: &str, to: &str) -> Result<Apps> {
    // A rename must account for both the old and new program.
    classify(&git(&[
        "diff",
        "--no-renames",
        "--name-only",
        "-z",
        from,
        to,
        "--",
    ])?)
}

fn base_bin(list: &str) -> Result<PathBuf> {
    let data: Value = serde_json::from_str(list)?;
    let paths = data["x86_64-linux"]
        .as_object()
        .context("missing published programs")?;
    let mut roots = paths.keys().filter(|path| {
        path.strip_prefix("/nix/store/")
            .and_then(|p| p.split_once("-doma-"))
            .is_some_and(|(hash, version)| {
                hash.len() == 32
                    && !hash.contains('/')
                    && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
    });
    let root = roots.next().context("missing base Doma store path")?;
    ensure!(
        roots.next().is_none() && paths[root]["narHash"].is_string(),
        "ambiguous or unchecked base"
    );
    Ok(Path::new(root).join("bin"))
}

// Diff against both snapshots. A change since the last patch may restore
// the base, and an older replacement may still be needed unchanged.
fn plan(needed: &Apps, since: &Apps, old: &Apps) -> (Apps, Apps) {
    let build = needed
        .iter()
        .copied()
        .filter(|app| since.contains(app) || !old.contains(app))
        .collect();
    (build, old.difference(needed).copied().collect())
}

fn check_artifacts(messages: &[u8], apps: &Apps, target: &Path, system: bool) -> Result<()> {
    let mut found = BTreeSet::new();
    let mut finished = false;
    for line in messages.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let msg: Value = serde_json::from_slice(line)?;
        ensure!(!finished, "messages after the end of the build");
        match msg["reason"].as_str() {
            Some("compiler-artifact") if msg["target"]["kind"][0] == "bin" => {
                let name = msg["target"]["name"]
                    .as_str()
                    .context("missing binary name")?;
                ensure!(
                    apps.contains(name)
                        && found.insert(name.to_owned())
                        && msg["profile"]["test"] == false
                        && (!system || msg["profile"]["debug_assertions"] == false)
                        && msg["executable"].as_str().map(Path::new)
                            == Some(&target.join("debug").join(name)),
                    "unexpected executable reported by Cargo: {name}"
                );
            }
            Some("build-finished") => {
                ensure!(msg["success"] == true, "unsuccessful Cargo build");
                finished = true;
            }
            _ => {}
        }
    }
    ensure!(
        finished && found.len() == apps.len(),
        "missing Cargo result"
    );
    Ok(())
}

#[derive(Deserialize)]
struct Job {
    owner_pid: u32,
    status: Option<i32>,
    args: Vec<String>,
    commit: String,
    server_id: String,
    id: String,
}

fn build(head: &str, apps: &Apps, target: &Path, system: bool) -> Result<()> {
    let mut args = if system {
        recipe::arguments(apps.contains("doma-try"))
    } else {
        let mut args = vec!["build".to_owned(), "--locked".to_owned()];
        for &name in apps {
            args.extend(["-p", name, "--bin", name].map(str::to_owned));
        }
        args
    };
    args.push("--message-format=json-render-diagnostics".into());
    let cargo = output("sh", &["-c", "command -v cargo"])?;
    let status = output("doma-build-server", &["status"])?;
    eprintln!("{}\n{status}", cargo.trim());
    ensure!(
        Path::new(cargo.trim())
            .canonicalize()?
            .ends_with("doma-cargo")
            && env::var_os("DOMA_BUILD_LOCAL").is_none()
            && env::var_os("DOMA_BUILD_CHANNEL").is_none()
            && status.starts_with("Build server is enabled.")
            && Command::new("doma-build-server")
                .args(["active", "--"])
                .args(&args)
                .status()?
                .success(),
        "select a Doma build server and its Cargo launcher"
    );
    let mut command = Command::new("tests/queue.sh");
    // No ambient profile or cross-compilation flags. The Build server
    // applies the compiler and linker choices for this workspace.
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"CARGO_PROFILE_") {
            command.env_remove(key);
        }
    }
    if system {
        command.envs(recipe::PROFILE.iter().copied());
    }
    let child = command
        .arg("cargo")
        .args(&args)
        .env("CARGO_TARGET_DIR", target)
        .env_remove("CARGO_BUILD_TARGET")
        .env_remove("CARGO_INCREMENTAL")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .stdout(Stdio::piped())
        .spawn()?;
    let pid = child.id();
    let result = child.wait_with_output()?;
    // For a server job queue.sh execs the launcher, keeping its process ID.
    let history: Vec<Job> = serde_json::from_str(&output("doma-build-server", &["history"])?)?;
    let job = history
        .iter()
        .find(|j| j.owner_pid == pid && j.commit == head && j.args == args)
        .context("this build is missing from Build Server history")?;
    eprintln!("Build Server job {} on {}", job.id, job.server_id);
    ensure!(
        result.status.success() && job.status == Some(0),
        "build failed"
    );
    check_artifacts(&result.stdout, apps, target, system)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let out = match args.as_slice() {
        [all, _, _, _, out] if all == "--all" => out,
        [_, _, _, _, _, _, out] => out,
        _ => bail!(
            "usage: prepare-programs --all VERSION BUCKET EFI_DIR OUT\nUse - for unchanged firmware from a previous complete pin.\nLegacy: prepare-programs VERSION BASE_SHA BASE_NAR_HASH BUCKET BASE_BIN PREVIOUS_SHA OUT"
        ),
    };
    let root = env::current_dir()?;
    ensure!(
        Path::new(git(&["rev-parse", "--show-toplevel"])?.trim()) == root,
        "run from the checkout root"
    );
    let out = root.join(out);
    let parent = out
        .parent()
        .context("missing output parent")?
        .canonicalize()?;
    ensure!(
        !parent.starts_with(&root) && !out.try_exists()?,
        "choose a new output folder outside the checkout"
    );
    let temp = tempfile::tempdir_in(parent)?;
    let head = git(&["rev-parse", "HEAD"])?.trim().to_owned();
    let original = checkpoint(&head)?;
    let stage = temp.path().join("candidate");
    if let [_, version, bucket, firmware, _] = args.as_slice() {
        // The server compares its outputs to this directory. Keeping it
        // avoids transferring every unchanged binary on a paired build.
        let target = root.join("target/fast");
        fs::create_dir_all(&target)?;
        ensure!(
            target.canonicalize()? == target,
            "unexpected link in target/fast"
        );
        let before = Path::new(PIN).try_exists()?.then_some(Path::new(PIN));
        let request = System {
            version,
            source: &head,
            bucket,
            previous: before,
            firmware: (firmware != "-").then_some(Path::new(firmware)),
            bin: &target.join("debug"),
            out: &stage,
        };
        request.preflight()?;
        build(&head, &linux(version), &target, true)?;
        let manifest = pack_system(&request)?;
        verify(&stage.join("programs.json"), before, &stage)?;
        ensure!(
            checkpoint(&head)? == original,
            "the checkout changed during preparation"
        );
        let changed = fs::read_dir(&stage)?.count() - 1;
        fs::rename(&stage, &out)?;
        println!(
            "Prepared {} programs for {version} at {head}. Staged {changed} archives in {}.",
            manifest.programs.len(),
            out.display()
        );
        return Ok(());
    }
    let [version, base, nar_hash, bucket, bin, previous, _] = args.as_slice() else {
        unreachable!()
    };
    let prev = if previous == "-" { base } else { previous };
    ancestor(prev, &head)?;
    ancestor(base, prev)?;
    ensure!(
        git(&["ls-tree", base, "--", PIN])?.is_empty(),
        "base must be a full set of finished programs"
    );
    ensure!(
        git(&["diff", "--name-only", prev, &head, "--", PIN])?.is_empty(),
        "the checkout must still have the previous pin"
    );
    let needed = changed(base, &head)?;
    let since = changed(prev, &head)?;
    let before = (previous != "-").then_some(Path::new(PIN));
    let mut binaries = Vec::new();
    let base_bin = base_bin(&git(&["show", &format!("{base}:nix/programs.json")])?)?;
    ensure!(
        bin == "-" || Path::new(bin) == base_bin,
        "expected {}",
        base_bin.display()
    );
    let old = if let Some(pin) = before {
        let old = Manifest::read(pin)?;
        old.check_source(&root, prev)?;
        let names = changed(base, prev)?;
        ensure!(
            old.base == *base
                && old.base_nar_hash == *nar_hash
                && old
                    .programs
                    .keys()
                    .map(String::as_str)
                    .eq(names.iter().copied()),
            "the previous manifest does not match its source and base"
        );
        names
    } else {
        Apps::new()
    };
    let (build_apps, restore) = plan(&needed, &since, &old);
    for name in restore {
        // Give pack the original checked executable to drop this entry.
        let restored = temp.path().join(name);
        fs::copy(base_bin.join(name), &restored)?;
        binaries.push(restored);
    }
    let target = temp.path().join("target");
    if !build_apps.is_empty() {
        build(&head, &build_apps, &target, false)?;
        binaries.extend(
            build_apps
                .iter()
                .map(|name| target.join("debug").join(name)),
        );
    }
    let manifest = pack(Pack {
        version,
        base,
        base_nar_hash: nar_hash,
        source: &head,
        bucket,
        base_bin: &base_bin,
        previous: before,
        out: &stage,
        binaries: &binaries,
    })?;
    ensure!(
        manifest
            .programs
            .keys()
            .map(String::as_str)
            .eq(needed.iter().copied()),
        "replacements do not match changed sources. Prepare a new baseline."
    );
    verify(&stage.join("programs.json"), before, &stage)?;
    ensure!(
        checkpoint(&head)? == original,
        "the checkout changed during preparation"
    );
    fs::rename(stage, &out)?;
    println!(
        "Prepared {} for source {head}. Check Nix compatibility before publishing.",
        out.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_app_sources_can_request_builds() -> Result<()> {
        let metadata =
            "docs/foo.md\0nix/starter/doma.toml\0nix/archives.json\0apps/mail/tests/x.rs\0";
        assert!(classify(metadata)?.is_empty());
        let paths =
            "apps/calculator/src/main.rs\0crates/mail/src/storage.rs\0apps/mail/src/main.rs\0";
        assert_eq!(classify(paths)?, Apps::from([CALC, MAIL]));
        for path in [
            "nix/modules/default.nix",
            "nix/programs.json",
            "Cargo.lock",
            "apps/mail/Cargo.toml",
            "apps/mail/src/bin/helper.rs",
            "crates/toolkit/src/lib.rs",
            "services/activation-helper/src/main.rs",
        ] {
            assert!(classify(&format!("{paths}{path}\0")).is_err(), "{path}");
        }
        Ok(())
    }

    #[test]
    fn cumulative_patches_build_only_new_changes_and_restore_reverts() {
        let both = Apps::from([CALC, MAIL]);
        let calc = Apps::from([CALC]);
        let mail = Apps::from([MAIL]);
        let none = Apps::new();
        assert_eq!(plan(&calc, &calc, &none), (calc.clone(), none.clone()));
        assert_eq!(plan(&both, &mail, &calc), (mail.clone(), none.clone()));
        assert_eq!(plan(&both, &none, &both), (none.clone(), none.clone()));
        assert_eq!(plan(&mail, &both, &both), (mail, calc));
        assert_eq!(plan(&none, &both, &both), (none, both));
    }

    #[test]
    fn a_system_job_requires_the_production_profile_and_one_complete_result() {
        let mut artifact = serde_json::json!({
            "reason": "compiler-artifact", "target": {"kind":["bin"],"name":"doma-lock"},
            "profile":{"test":false,"debug_assertions":false},"executable":"/new/debug/doma-lock"
        });
        let done = serde_json::json!({"reason":"build-finished","success":true});
        let check = |data: String| {
            check_artifacts(
                data.as_bytes(),
                &Apps::from(["doma-lock"]),
                Path::new("/new"),
                true,
            )
        };
        assert!(check(format!("{artifact}\n{done}")).is_ok());
        assert!(check(format!("{artifact}\n{done}\n{done}")).is_err());
        artifact["profile"]["debug_assertions"] = true.into();
        assert!(check(format!("{artifact}\n{done}")).is_err());
        assert!(recipe::PROFILE.contains(&("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false")));
        assert!(recipe::PROFILE.contains(&("CARGO_PROFILE_DEV_LTO", "off")));
        let args = recipe::arguments(false);
        assert!(args.iter().any(|s| s == "--locked"));
        assert!(args.iter().any(|s| s == "--bin=doma-compositor"));
        assert!(
            args.iter()
                .all(|s| !matches!(s.as_str(), "--bin=doma-try" | "--release"))
        );
    }

    #[test]
    fn only_accepts_the_requested_output_of_a_successful_build() {
        let artifact = serde_json::json!({
            "reason": "compiler-artifact", "target": {"kind": ["bin"], "name": CALC},
            "profile": {"test": false}, "executable": "/new/debug/doma-calculator"
        });
        let done = serde_json::json!({"reason":"build-finished", "success":true});
        let checked = |messages: String| {
            check_artifacts(
                messages.as_bytes(),
                &Apps::from([CALC]),
                Path::new("/new"),
                false,
            )
        };
        assert!(checked(format!("{artifact}\n{done}\n")).is_ok());
        assert!(checked(format!("{artifact}")).is_err());
        assert!(checked(format!("{done}")).is_err());
        assert!(checked(format!("{artifact}\n{artifact}\n{done}")).is_err());
        assert!(checked(format!("{artifact}\n{done}").replace("/new/", "/old/")).is_err());
        assert!(checked(format!("{artifact}\n{done}").replace(CALC, MAIL)).is_err());
    }
}
