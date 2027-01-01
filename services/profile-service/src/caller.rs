//! Who asks. Doma's own apps wait for the owner's click before they ask for anything big. For any other program, the
//! confirmation prompt asks the owner (docs/SECURITY.md, "No passwords after sign-in").

use crate::error::{Failure, Result};
use crate::places::Places;
use doma_bus::types::{Ask, Said};
use doma_guard::proof::Bus;
use doma_profile::Difference;
use doma_who::Fellow;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use zbus::names::{OwnedUniqueName, WellKnownName};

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
        let Some(name) = &self.name else {
            return true;
        };
        match self.program().await {
            Some(program) => {
                is_ours(&places.programs, &program.path)
                    && self.is_real(program.pid, name.as_str()).await
            }
            // Nobody but root may look into the window of Doma Keys. The guard is root, and says yes only to a part of Doma.
            // Without a guard, the owner is asked: every program can hide like that.
            None => {
                self.is_the_owners_bus().await && self.has_proven(name.as_str()).await == Some(true)
            }
        }
    }

    /// See [`doma_guard::proven`].
    async fn has_proven(&self, name: &str) -> Option<bool> {
        match zbus::Connection::system().await {
            Ok(system) => doma_guard::proven(&system, Bus::Session, name).await,
            Err(_) => Some(false),
        }
    }

    /// Whether this process is a real part of Doma, and the connection with this name is its own. Any program can start one of Doma's in a
    /// desktop of its own, and click in there.
    async fn is_real(&self, pid: u32, name: &str) -> bool {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        match doma_who::fellow(pid, None) {
            Fellow::Unknown => true,
            Fellow::Part => self.is_the_owners_bus().await,
            // The owner still has to get at their computer without a guard, and no program of theirs can end it.
            Fellow::Service => {
                self.is_the_owners_bus().await && self.has_proven(name).await.unwrap_or(true)
            }
            Fellow::Stranger => false,
        }
    }

    /// Everything here is what the bus says. A program can put a bus of its own into the owner's folder, which says that a click came from
    /// Control Panel. The real one is a socket of the systemd that has started this service, too.
    async fn is_the_owners_bus(&self) -> bool {
        let own = i32::try_from(std::process::id()).unwrap_or_default();
        if doma_who::fellow(own, None) == Fellow::Unknown {
            return true;
        }
        let systemd = std::os::unix::process::parent_id();
        let is_it = self
            .bus
            .peer_creds()
            .await
            .is_ok_and(|by| by.process_id() == Some(systemd));
        if !is_it {
            tracing::warn!(
                "Another program than systemd has made the message bus, so nobody is believed."
            );
        }
        is_it
    }

    /// Which process has the name of the confirmation prompt. The bus starts it, if nobody has.
    async fn who_prompts(&self) -> zbus::Result<(u32, OwnedUniqueName)> {
        let known = zbus::fdo::DBusProxy::new(&self.bus).await?;
        let name = WellKnownName::try_from(doma_bus::CONFIRM.bus)?;
        // Starting it is only for a prompt that isn't there. The bus refuses to start one that no file describes, also if it runs.
        let owner = match known.get_name_owner(name.clone().into()).await {
            Ok(owner) => owner,
            Err(_) => {
                known.start_service_by_name(name.clone(), 0).await?;
                known.get_name_owner(name.into()).await?
            }
        };
        let pid = known.get_connection_unix_process_id(owner.inner().to_owned().into());
        Ok((pid.await?, owner))
    }

    /// The confirmation prompt. Any program can take its name on the bus and say yes, so this looks at who has it.
    async fn prompt(&self) -> Result<doma_bus::ConfirmProxy<'static>> {
        let (pid, owner) = self.who_prompts().await?;
        let prompt = doma_bus::ConfirmProxy::builder(&self.bus)
            .destination(owner.clone())
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        // One of an earlier version can't, and isn't believed.
        let _ = prompt.prove().await;
        if !self.is_real(pid, owner.as_str()).await {
            return Err(Failure::unavailable(
                "Another program pretends to be Doma's confirmation prompt, so Doma can't ask you. Nothing has changed.".to_owned(),
            ));
        }
        Ok(prompt)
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
            ..Ask::default()
        };
        let ask = serde_json::to_string(&ask)?;
        let answer = match self.prompt().await {
            Ok(prompt) => prompt.ask(&ask).await.map_err(|error| error.to_string()),
            Err(failure) => Err(failure.to_string()),
        };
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

/// Asks the owner about something that no program has asked for. **It always asks:** nobody is trusted here, and without the real prompt there is no answer.
pub(crate) async fn ask(bus: &zbus::Connection, ask: &Ask) -> Result<Said> {
    let own = Caller {
        bus: bus.clone(),
        name: None,
    };
    let said = own
        .prompt()
        .await?
        .ask(&serde_json::to_string(ask)?)
        .await?;
    Ok(Said::of(&said))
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
