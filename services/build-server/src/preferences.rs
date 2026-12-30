//! The profile owns the choices, not the runtime files that Cargo and the tray watch.
//! No bus or profile lookup is necessary on the hot path through the Cargo launcher.

use crate::{
    BuildMode, Limits, Permissions, Settings, State, ToolSettings,
    state::{atomic, private},
};
use anyhow::{Context, Result, ensure};
use doma_bus::preferences::{self, Builds};
use doma_profile::{
    BuildLimits, BuildMode as Mode, BuildPermissions, BuildServerSettings as Host,
    BuildToolsSettings as Tools,
};
use std::net::SocketAddr;
use std::path::PathBuf;

impl Settings {
    fn host(&self, remote: Option<SocketAddr>) -> Host {
        let limits = self.limits;
        Host {
            enabled: self.enabled,
            mode: match self.mode {
                BuildMode::Normal => Mode::Normal,
                BuildMode::Local => Mode::Local,
                BuildMode::Remote => Mode::Remote,
            },
            incoming: self.incoming,
            remote,
            limits: BuildLimits {
                parallel: limits.parallel,
                cpu_percent: limits.cpu_percent,
                memory_percent: limits.memory_percent,
                history: limits.history,
                cache_gib: limits.cache_gib,
            },
            projects: self
                .projects
                .iter()
                .map(|(key, p)| {
                    (
                        key.clone(),
                        BuildPermissions {
                            network: p.network,
                            kvm: p.kvm,
                            fuse: p.fuse,
                        },
                    )
                })
                .collect(),
        }
    }
}

impl From<&Host> for Settings {
    fn from(host: &Host) -> Self {
        let limits = host.limits;
        Self {
            enabled: host.enabled,
            mode: match host.mode {
                Mode::Normal => BuildMode::Normal,
                Mode::Local => BuildMode::Local,
                Mode::Remote => BuildMode::Remote,
            },
            incoming: host.incoming,
            limits: Limits {
                parallel: limits.parallel,
                cpu_percent: limits.cpu_percent,
                memory_percent: limits.memory_percent,
                history: limits.history,
                cache_gib: limits.cache_gib,
            },
            projects: host
                .projects
                .iter()
                .map(|(key, p)| {
                    (
                        key.clone(),
                        Permissions {
                            network: p.network,
                            kvm: p.kvm,
                            fuse: p.fuse,
                        },
                    )
                })
                .collect(),
        }
    }
}

/// Keep the settings that were on screen with the edit, even through pairing.
#[derive(Debug)]
pub(crate) struct Editor {
    target: String,
    pub host: Host,
    pub tools: ToolSettings,
}

/// These calls run only on a worker, even if the GUI's async runtime is active.
fn profile<T: Send>(work: impl Future<Output = Result<T>> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, || -> Result<T> {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(work)
                    .context("Cannot reach Build server preferences in the profile.")
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("Cannot reach the profile service."))?
    })
}

impl State {
    /// Only editing commands need D-Bus. Cargo, status and history still read
    /// the projection maintained by the profile writer.
    pub fn editing(&self) -> Result<Self> {
        let (target, choices) =
            profile(async { Ok(preferences::read::<Builds>("builds").await?) })?;
        self.with_profile(target, &choices)
    }

    pub fn with_profile(&self, target: String, choices: &Builds) -> Result<Self> {
        let mut state = self.clone();
        let tools = match &choices.tools {
            Some(tools) => serde_json::from_value(serde_json::to_value(tools)?)?,
            None => ToolSettings::default(),
        };
        state.editor = Some(std::sync::Arc::new(Editor {
            target,
            host: choices.server.clone(),
            tools,
        }));
        Ok(state)
    }

    pub(crate) fn standalone(&self) -> Result<bool> {
        Ok(self.standalone && self.editor.is_none() && !self.managed()?)
    }

    fn edit(&self) -> Result<&Editor> {
        self.editor
            .as_deref()
            .filter(|e| !e.target.is_empty())
            .context("The profile is not available for editing.")
    }

    fn destination(&self) -> PathBuf {
        self.root.join("profile-address.json")
    }

    pub(crate) fn managed(&self) -> Result<bool> {
        Ok(self.destination().try_exists()?)
    }

    /// A preferred destination alone never supplies a pairing or a public key.
    pub fn preferred_remote(&self) -> Result<Option<SocketAddr>> {
        if let Some(editor) = &self.editor {
            return Ok(editor.host.remote);
        }
        if self.managed()? {
            Ok(serde_json::from_slice(&std::fs::read(self.destination())?)?)
        } else {
            Ok(self.paired()?.map(|s| s.address))
        }
    }

    pub(crate) fn set_destination(
        &self,
        settings: &Settings,
        remote: Option<SocketAddr>,
    ) -> Result<()> {
        settings.validate()?;
        if settings.enabled && settings.mode == BuildMode::Remote {
            ensure!(
                remote.is_some() && self.paired()?.map(|v| v.address) == remote,
                "Pair this computer with the build server first."
            );
        }
        if self.standalone()? {
            return self.apply_runtime(settings, false);
        }
        let editor = self.edit()?;
        let host = settings.host(remote);
        profile(async {
            preferences::write("build-server", &editor.target, &editor.host, &host).await?;
            Ok(())
        })?;
        let runtime = Self::new(self.root.clone(), self.cache.clone());
        let applied = runtime.import_host()?;
        ensure!(
            applied == host || applied == self.editing()?.edit()?.host,
            "The profile was saved, but Build server could not apply its new settings."
        );
        Ok(())
    }

    pub(crate) fn set_profile_tools(&self, tools: &ToolSettings) -> Result<()> {
        let editor = self.edit()?;
        let before: Tools = serde_json::from_value(serde_json::to_value(&editor.tools)?)?;
        let choice: Tools = serde_json::from_value(serde_json::to_value(tools)?)?;
        profile(async {
            preferences::write("build-tools", &editor.target, &before, &choice).await?;
            Ok(())
        })?;
        let applied = Self::new(self.root.clone(), self.cache.clone()).tool_settings()?;
        ensure!(
            applied == *tools || applied == self.editing()?.edit()?.tools,
            "The profile was saved, but the build tools could not be updated."
        );
        Ok(())
    }

    /// A legacy install can keep a paired server without enabling any routing.
    pub fn import_host(&self) -> Result<Host> {
        Ok(self.settings()?.host(self.preferred_remote()?))
    }

    /// Apply the active profile or its defaults. Never pair on a profile change.
    /// Called only by the profile writer. The standalone test launcher does not
    /// depend on D-Bus, and keeps its own isolated state instead.
    pub fn restore_profile(&self, host: &Host, tools: Option<&Tools>, startup: bool) -> Result<()> {
        let settings = Settings::from(host);
        settings.validate()?;
        let tools = match tools {
            Some(tools) => serde_json::from_value(serde_json::to_value(tools)?)?,
            None => ToolSettings::default(),
        };
        tools.validate()?;
        private(&self.root)?;
        if self.tool_settings().ok().as_ref() != Some(&tools) {
            self.persist_tools(&tools)?;
        }
        // Publish the expected endpoint before selecting Remote. A fresh or
        // different computer then fails closed until the owner pairs it.
        if !self.managed()? || self.preferred_remote().ok() != Some(host.remote) {
            atomic(&self.destination(), &serde_json::to_vec(&host.remote)?)?;
        }
        if self.settings()? != settings || self.root.join("serving").exists() != settings.serving()
        {
            self.apply_runtime(&settings, startup)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Server;
    use std::fs;

    #[test]
    fn an_editor_without_a_profile_never_writes_standalone_settings() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        state.standalone = false;
        assert!(state.set_settings(&Settings::default()).is_err());
        assert!(state.save_tool_settings(&ToolSettings::default()).is_err());
        assert!(!state.root.exists());
        Ok(())
    }

    #[test]
    fn restoring_an_address_never_authorizes_a_new_build_server() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let selected = "100.64.0.2:42173".parse()?;
        let mut host = Host {
            enabled: true,
            mode: Mode::Remote,
            remote: Some(selected),
            ..Default::default()
        };
        state.restore_profile(&host, None, false)?;
        assert_eq!(state.preferred_remote()?, Some(selected));
        assert!(state.remote()?.is_none());
        assert!(state.selected_remote().is_err());
        assert!(state.set_settings(&state.settings()?).is_err());
        let server = Server {
            address: selected,
            key: "never-in-profile".into(),
            name: "pc".into(),
            tailscale: true,
        };
        fs::write(state.root.join("remote.json"), serde_json::to_vec(&server)?)?;
        assert_eq!(state.selected_remote()?.unwrap().address, selected);
        assert!(!serde_json::to_string(&state.import_host()?)?.contains("never-in-profile"));
        host.remote = Some("100.64.0.3:42173".parse()?);
        state.restore_profile(&host, None, false)?;
        assert!(state.selected_remote().is_err());
        state.restore_profile(&Host::default(), None, false)?;
        assert_eq!(state.mode()?, BuildMode::Normal);
        assert_eq!(state.preferred_remote()?, None);
        Ok(())
    }
}
