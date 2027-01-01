//! Preparation runs against one clean worktree and one recorded Cargo job.
use anyhow::{Context, Result, ensure};
use doma_programs::recipe;
use serde::Deserialize;
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};

pub fn output(program: &str, args: &[&str]) -> Result<String> {
    let result = Command::new(program).args(args).output()?;
    ensure!(
        result.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}

pub fn git(args: &[&str]) -> Result<String> {
    output("git", args)
}

// A queued build can refresh its inputs. Catch even a file edited and then
// put back while we waited, and refuse indexes that hide local changes.
pub fn checkpoint(head: &str) -> Result<Vec<(i64, i64, u64)>> {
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

#[derive(Deserialize)]
struct Job {
    owner_pid: u32,
    status: Option<i32>,
    args: Vec<String>,
    commit: String,
    server_id: String,
    id: String,
}

// Cargo renders diagnostics on stderr. Keep them visible during the build
// and check the entire stream, even if the server's saved log fills up.
fn diagnostics(mut input: impl BufRead, mut output: impl Write) -> io::Result<bool> {
    let mut trapped = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        output.write_all(&line)?;
        trapped |= recipe::compiler_trap(&line);
        line.clear();
    }
    Ok(trapped)
}

pub fn cargo_build(
    head: &str,
    args: Vec<String>,
    target: &Path,
    profile: &[(&str, &str)],
) -> Result<Vec<u8>> {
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
    command.envs(profile.iter().copied());
    let mut child = command
        .arg("cargo")
        .args(&args)
        .env("CARGO_TARGET_DIR", target)
        .env_remove("CARGO_BUILD_TARGET")
        .env_remove("CARGO_INCREMENTAL")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let pid = child.id();
    let errors = child.stderr.take().unwrap();
    let check = std::thread::spawn(move || diagnostics(BufReader::new(errors), io::stderr()));
    let result = child.wait_with_output()?;
    let trapped = check.join().expect("reading Cargo diagnostics")?;
    // For a server job queue.sh execs the launcher, keeping its process ID.
    let history: Vec<Job> = serde_json::from_str(&output("doma-build-server", &["history"])?)?;
    // The server hides --config values in its reports. Compare the exact
    // recorded argument list as well as the process, commit and result.
    let mut args = args;
    for index in 1..args.len() {
        if args[index - 1] == "--config" {
            args[index] = "•••".into();
        }
    }
    let job = history
        .iter()
        .find(|j| j.owner_pid == pid && j.commit == head && j.args == args)
        .context("this build is missing from Build Server history")?;
    eprintln!("Build Server job {} on {}", job.id, job.server_id);
    ensure!(
        result.status.success() && job.status == Some(0),
        "build failed"
    );
    ensure!(!trapped, recipe::TRAP_ERROR);
    Ok(result.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_compiler_traps_and_show_the_complete_log() -> Result<()> {
        let log = b"warning: unsupported x86 llvm intrinsic llvm.x86.aesni.aesdec.512; replacing with trap\nFinished";
        let mut shown = Vec::new();
        assert!(diagnostics(
            BufReader::with_capacity(4, &log[..]),
            &mut shown
        )?);
        assert_eq!(shown, log);
        assert!(!diagnostics(&b"warning: unused import\n"[..], io::sink())?);
        Ok(())
    }
}
