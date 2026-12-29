//! Who asks. Doma's own apps wait for the owner's click before they ask for anything big. For any other program, the
//! confirmation prompt asks the owner (docs/SECURITY.md, "No passwords after sign-in").

use crate::error::{Failure, Result};
use crate::places::Places;
use doma_bus::types::Ask;
use doma_profile::Difference;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use zbus::names::OwnedUniqueName;

/// The `doma` command. Every program can run it, so it speaks for whoever did.
const COMMAND: &str = "doma";

/// The program behind a request.
#[derive(Debug, Clone)]
pub struct Caller {
    bus: zbus::Connection,
    name: Option<OwnedUniqueName>,
}

struct Program {
    pid: u32,
    path: PathBuf,
}

impl Caller {
    pub(crate) async fn origin(
        &self,
        places: &Places,
        page: &str,
    ) -> Option<crate::automatic::Window> {
        self.is_trusted(places)
            .await
            .then(|| self.window(page))
            .flatten()
    }
    pub(crate) fn window(&self, page: &str) -> Option<crate::automatic::Window> {
        Some(crate::automatic::Window {
            sender: self.name.as_ref()?.to_string(),
            page: page.into(),
        })
    }

    pub fn new(bus: &zbus::Connection, header: &zbus::message::Header<'_>) -> Caller {
        Caller {
            bus: bus.clone(),
            name: header.sender().map(|name| name.to_owned().into()),
        }
    }

    /// The same, after the owner has agreed to all of what it wants.
    pub(crate) fn agreed(&self) -> Caller {
        Caller {
            bus: self.bus.clone(),
            name: None,
        }
    }

    async fn program(&self) -> Option<Program> {
        let name = self.name.clone()?;
        let bus = zbus::fdo::DBusProxy::new(&self.bus).await.ok()?;
        let known = bus
            .get_connection_credentials(name.into_inner().into())
            .await
            .ok()?;
        let pid = known.process_id()?;
        // Holding on to the process makes sure that its number can't belong to another one by the time it is looked up.
        let held: Option<OwnedFd> = rustix::process::Pid::from_raw(i32::try_from(pid).ok()?)
            .and_then(|pid| {
                rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).ok()
            });
        let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        held.map(|_| Program { pid, path })
    }

    /// Whether nobody has to be asked. On a real bus, every message has a sender. Without one, this is the `doma` command, which
    /// serves the profile to itself. There is no prompt that it could ask, and whoever runs it can edit the files anyway.
    pub async fn is_trusted(&self, places: &Places) -> bool {
        self.name.is_none()
            || self
                .program()
                .await
                .is_some_and(|program| is_ours(&places.programs, &program.path))
    }

    /// Returns if the owner agrees: by the click in one of Doma's own apps, or in the prompt that this opens. `wants` is
    /// in plain words, such as "activate a new version".
    pub async fn confirm(
        &self,
        places: &Places,
        wants: &str,
        differences: Vec<Difference>,
    ) -> Result<()> {
        if self.is_trusted(places).await {
            return Ok(());
        }
        let program = self.program().await;
        let (pid, path) = program.map_or((0, "A program that has ended".into()), |program| {
            (program.pid, program.path.display().to_string())
        });
        let ask = Ask {
            program: path,
            pid,
            wants: wants.into(),
            differences,
        };
        let prompt = doma_bus::ConfirmProxy::new(&self.bus).await?;
        let answer = prompt.ask(&serde_json::to_string(&ask)?).await;
        match answer.as_deref() {
            Ok("yes") => Ok(()),
            Ok(_) => Err(Failure::denied(format!(
                "You didn't agree to this, so nothing has changed: {wants}."
            ))),
            Err(error) => {
                tracing::warn!("The confirmation prompt doesn't answer: {error}");
                Err(Failure::unavailable(format!(
                    "Doma can't ask you whether a program may {wants}, because its confirmation prompt doesn't start. \
                     Nothing has changed."
                )))
            }
        }
    }
}

/// Whether this is one of the programs that came with this one. `programs` can have links to them, and a program that runs is
/// known by where it really is.
fn is_ours(programs: &Path, program: &Path) -> bool {
    let name = program.file_name().and_then(|name| name.to_str());
    // Nix can put a small starter in front of a program, which then is `.doma-explorer-wrapped`.
    let name = name.map(|name| {
        let inner = name
            .strip_prefix('.')
            .and_then(|n| n.strip_suffix("-wrapped"));
        inner.unwrap_or(name)
    });
    let Some(name) = name.filter(|name| *name != COMMAND && name.starts_with("doma-")) else {
        return false;
    };
    let linked = programs.join(name).canonicalize().ok();
    program.parent() == Some(programs)
        || linked.is_some_and(|linked| linked.parent() == program.parent())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_domas_own_apps_speak_for_the_owner() {
        let ours = |path: &str| is_ours(Path::new("/nix/store/x-doma/bin"), Path::new(path));
        assert!(ours("/nix/store/x-doma/bin/doma-changes"));
        assert!(ours("/nix/store/x-doma/bin/.doma-changes-wrapped"));
        assert!(!ours("/nix/store/x-doma/bin/doma"));
        assert!(!ours("/nix/store/x-doma/bin/.doma-wrapped"));
        assert!(!ours("/nix/store/y-doma/bin/doma-changes"));
        assert!(!ours("/nix/store/x-doma/bin/sub/doma-changes"));
        assert!(!ours("/usr/bin/bash"));
        assert!(!ours(
            "/nix/store/x-doma/bin/doma-changes (deleted)/../bash"
        ));
    }

    #[test]
    fn a_link_in_the_build_makes_a_program_ours() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().canonicalize().unwrap();
        for bin in ["doma/bin", "changes/bin", "cli/bin", "other/bin"] {
            std::fs::create_dir_all(store.join(bin)).unwrap();
        }
        for (program, linked) in [
            ("changes/bin/doma-changes", true),
            ("cli/bin/doma", true),
            ("other/bin/doma-changes", false),
            ("other/bin/doma-explorer", false),
        ] {
            std::fs::write(store.join(program), "").unwrap();
            if linked {
                let name = Path::new(program).file_name().unwrap();
                std::os::unix::fs::symlink(store.join(program), store.join("doma/bin").join(name))
                    .unwrap();
            }
        }
        let ours = |path: &str| is_ours(&store.join("doma/bin"), &store.join(path));
        assert!(ours("changes/bin/doma-changes"));
        assert!(ours("changes/bin/.doma-changes-wrapped"));
        assert!(!ours("cli/bin/doma"));
        assert!(!ours("other/bin/doma-changes"));
        assert!(!ours("other/bin/doma-explorer"));
    }
}
