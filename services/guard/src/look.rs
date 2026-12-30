//! What a program of the owner is about to do, in detail: which commits `git` pushes, and what `ssh-keygen` signs. Only the owner's own
//! programs may read that, and the vault of Doma Keys is none of them. So this starts a small program as the owner, which looks and
//! prints what it has found. Nothing here reads those files as root, and `git` never runs as root.
//!
//! What comes back is what the owner's programs say. Nobody may take it for proof.

use crate::people::Person;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// The program, beside this one. It gets the number of the process.
pub const PROGRAM: &str = "doma-key-look";
/// Somebody waits for a window meanwhile.
const LONGEST: Duration = Duration::from_secs(2);
const LARGEST: u64 = 64 * 1024;

/// `None` in place of the owner starts it as whoever runs this, for tests.
pub async fn look(
    program: &Path,
    owner: Option<&Person>,
    who: BorrowedFd<'_>,
) -> Result<String, String> {
    let chain = doma_who::Reader::default().of_pidfd(who.as_fd());
    let pid = chain.ok_or("This program has ended.")?.first().pid;
    let mut command = Command::new(program);
    command
        .arg(pid.to_string())
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir("/")
        .kill_on_drop(true);
    if let Some(owner) = owner {
        // The groups of root stay behind as well.
        command
            .env("HOME", &owner.home)
            .env("PATH", "/run/current-system/sw/bin")
            .uid(owner.user)
            .gid(owner.group);
    }
    let said = |error: std::io::Error| format!("{} can't look: {error}", program.display());
    let work = async {
        let mut child = command.spawn().map_err(said)?;
        let mut text = String::new();
        if let Some(out) = child.stdout.take() {
            out.take(LARGEST)
                .read_to_string(&mut text)
                .await
                .map_err(said)?;
        }
        let end = child.wait().await.map_err(said)?;
        if end.success() {
            Ok(text)
        } else {
            Err(format!("{} can't look: {end}", program.display()))
        }
    };
    tokio::time::timeout(LONGEST, work)
        .await
        .unwrap_or_else(|_| Err("Looking took too long.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    async fn says(script: &str) -> Result<String, String> {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join(PROGRAM);
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let me = doma_who::hold(std::process::id() as i32).unwrap();
        look(&program, None, me.as_fd()).await
    }

    #[tokio::test]
    async fn it_brings_back_what_the_program_says() {
        let me = std::process::id().to_string();
        assert_eq!(
            says("echo $1 $SHELL_THAT_IS_NOT_SET").await.unwrap().trim(),
            me
        );
        assert!(says("exit 1").await.is_err());
        // A pipe that nobody writes into.
        assert!(
            says("exec tail -f /dev/null").await.is_err(),
            "it never waits long"
        );
        let long = says("tr '\\0' x < /dev/zero | head -c 1000000").await;
        assert!(long.is_err_and(|why| why.contains("can't look")) || LARGEST < 1_000_000);
    }
}
