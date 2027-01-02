//! A disposable home with visible fixture projects only. Existing app
//! profiles and private room state still require the migration checks.
use super::{Broker, Live};
use anyhow::{Result, ensure};
use doma_launch_proof::launch::{self, Tool, Verified};
use doma_permissions::Verdict;
use std::{ffi::OsString, fs, os::fd::OwnedFd, path::Path};
use tokio::net::UnixDatagram;

fn fresh(home: &Path) -> Result<()> {
    for entry in fs::read_dir(home)? {
        ensure!(
            !entry?.file_name().as_encoded_bytes().starts_with(b"."),
            "This home still needs its room."
        );
    }
    Ok(())
}

impl Broker {
    /// Call once, inside `run` after subscription. Only the trusted session
    /// selects installed tools. A refusal leaves that executable blocked,
    /// independent of the app's file rights or its permission to open links.
    pub async fn launch(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        tools: &[Tool],
    ) -> Result<(OwnedFd, UnixDatagram)> {
        ensure!(self.group.identity() == &live.who);
        let program = image.for_app(&live.who.app)?;
        fresh(&self.home)?;
        let mut allowed = Vec::new();
        for tool in tools {
            let request = tool.request();
            if live.gate.may(request.clone()).await == Verdict::Yes {
                match live.gate.peek(&request) {
                    Verdict::Yes => allowed.push((tool.file(), false)),
                    Verdict::Ask => allowed.push((tool.file(), true)),
                    _ => {}
                }
            }
        }
        {
            let mut projects = self.projects.lock().unwrap();
            projects.runtime()?;
            projects.executable(program, false)?;
            for (file, once) in allowed {
                projects.executable(file, once)?;
            }
        }
        let (exit, line) = launch::start(&self.group, image, gid, &self.home, args)?;
        line.set_nonblocking(true)?;
        Ok((exit, UnixDatagram::from_std(line)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_profile_keeps_its_room() -> Result<()> {
        let home = tempfile::tempdir()?;
        fs::create_dir(home.path().join("project"))?;
        fresh(home.path())?;
        for hidden in [".local/share/doma/rooms/one/home", ".mozilla"] {
            let home = tempfile::tempdir()?;
            fs::create_dir_all(home.path().join(hidden))?;
            ensure!(fresh(home.path()).is_err());
        }
        Ok(())
    }
}
