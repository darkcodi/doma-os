//! Only the owner changes these settings. A checkout or a remote request
//! cannot enable a listener, raise a resource limit or grant permissions.

use crate::state::{State, atomic, private, remove};
use anyhow::{Context, Result, bail, ensure};
pub use doma_build_engine::Permissions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::{error, fmt};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildMode {
    Normal,
    #[default]
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Zero lets the scheduler choose based on memory and available processors.
    pub parallel: usize,
    pub cpu_percent: u8,
    pub memory_percent: u8,
    pub history: usize,
    pub cache_gib: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            parallel: 0,
            cpu_percent: 90,
            memory_percent: 55,
            history: 300,
            cache_gib: 16,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub mode: BuildMode,
    pub incoming: bool,
    pub limits: Limits,
    /// Keyed by the authenticated computer and workspace, never a display name.
    pub projects: BTreeMap<String, Permissions>,
}

impl Settings {
    pub fn serving(&self) -> bool {
        self.enabled && (self.mode == BuildMode::Local || self.incoming)
    }

    /// Where Cargo runs. A saved choice counts only while Build server is on.
    pub fn mode_in_use(&self) -> BuildMode {
        if self.enabled {
            self.mode
        } else {
            BuildMode::Normal
        }
    }

    /// Whether other computers can build here.
    pub fn shared(&self) -> bool {
        self.enabled && self.incoming
    }

    /// On without a server for anybody is the same as off.
    pub fn in_use(&self) -> bool {
        self.mode_in_use() != BuildMode::Normal || self.shared()
    }

    /// With the build server on this computer.
    pub fn local(self) -> Self {
        Self {
            enabled: true,
            mode: BuildMode::Local,
            ..self
        }
    }

    /// With a remote server that was just added. What was saved about other computers while everything was off must not
    /// start the server here.
    pub(crate) fn connected(self) -> Self {
        Self {
            enabled: true,
            mode: BuildMode::Remote,
            incoming: self.shared(),
            ..self
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.limits.parallel <= 1024,
            "Choose up to 1024 simultaneous builds."
        );
        ensure!(
            (1..=100).contains(&self.limits.cpu_percent),
            "Choose a processor limit from 1 to 100 percent."
        );
        ensure!(
            (1..=100).contains(&self.limits.memory_percent),
            "Choose a memory limit from 1 to 100 percent."
        );
        ensure!(
            (1..=100_000).contains(&self.limits.history),
            "Keep between 1 and 100,000 build reports."
        );
        ensure!(
            self.limits.cache_gib <= 65536,
            "Choose up to 65,536 GiB for the compiler cache."
        );
        ensure!(
            self.projects
                .keys()
                .all(|key| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())),
            "Invalid project identifier."
        );
        Ok(())
    }

    fn action(&self, next: &Self) -> Option<&'static str> {
        match (self.serving(), next.serving()) {
            (false, true) => Some("start"),
            (true, false) => Some("stop"),
            (true, true)
                if self.incoming != next.incoming
                    || self.limits.parallel != next.limits.parallel
                    || self.limits.memory_percent != next.limits.memory_percent
                    || self.limits.cpu_percent != next.limits.cpu_percent
                    || self.limits.cache_gib != next.limits.cache_gib =>
            {
                Some("restart")
            }
            _ => None,
        }
    }
}

/// Somebody stopped the server while a change waited for its start, with [`State::stop_waiting`] or with systemctl. The
/// settings are as they were before that change. Find it with `error.is::<StartCancelled>()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartCancelled;

impl fmt::Display for StartCancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The start of Build server was cancelled. Its settings are as before.")
    }
}

impl error::Error for StartCancelled {}

/// Without `wait`, only what is wrong with the request itself comes back.
fn service(action: &str, wait: bool) -> Result<()> {
    let options: &[&str] = if wait { &[] } else { &["--no-block"] };
    systemctl(options, action, "doma-build-server.service")
}

pub(crate) fn systemctl(options: &[&str], action: &str, unit: &str) -> Result<()> {
    let out = Command::new("systemctl")
        .args(options)
        .args(["--user", action, unit])
        // Ctrl+C in a terminal is for the command there, which then ends what this waits for.
        .process_group(0)
        .output()
        .context("Cannot reach the service manager")?;
    let why = String::from_utf8_lossy(&out.stderr);
    // The exit status is the same as for a failure. These words are never translated.
    let cancelled = why.contains(".service canceled.");
    if !out.status.success() && cancelled && action != "stop" {
        bail!(StartCancelled);
    }
    ensure!(
        out.status.success(),
        "Could not {action} Build server. {}",
        why.trim()
    );
    Ok(())
}

impl State {
    pub fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn settings(&self) -> Result<Settings> {
        if let Some(editor) = &self.editor {
            return Ok(Settings::from(&editor.host));
        }
        match File::open(self.settings_path()) {
            Ok(file) => {
                let settings: Settings = serde_json::from_reader(file)
                    .context("The build server settings could not be read.")?;
                settings.validate()?;
                Ok(settings)
            }
            // A previous version's listener marker and saved remote are not
            // consent to turn on the new service or redirect local commands.
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// What Cargo goes by, even if this one edits the profile.
    pub fn settings_in_use(&self) -> Result<Settings> {
        let runs = Self {
            editor: None,
            ..self.clone()
        };
        runs.settings()
    }

    pub fn enabled(&self) -> bool {
        self.settings().is_ok_and(|s| s.enabled)
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<()> {
        self.set_settings(&Settings {
            enabled,
            ..self.settings()?
        })
    }

    pub fn set_settings(&self, settings: &Settings) -> Result<()> {
        self.set_destination(settings, self.preferred_remote()?)
    }

    pub(crate) fn apply_runtime(&self, settings: &Settings, startup: bool) -> Result<()> {
        self.apply(settings, |action, wait| service(action, wait && !startup))
    }

    /// Stops the start or restart that a change waits for right now, in this program or in another one. That change then
    /// ends with [`StartCancelled`]. Without one, nothing happens, so a click that comes too late never stops a server.
    pub(crate) fn cancel_start(&self) -> Result<()> {
        self.cancel_with(service)
    }

    fn cancel_with(&self, mut service: impl FnMut(&str, bool) -> Result<()>) -> Result<()> {
        let lock = match File::options().append(true).open(self.settings_lock()) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            lock => lock?,
        };
        // A change holds it until the server has started. Cargo only looks at it, and shares it.
        match lock.try_lock_shared() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        service("stop", true)?;
        // If the server was ready a moment before, the change counts and its server has to come back.
        lock.lock()?;
        if self.settings_in_use()?.serving() {
            service("start", false)?;
        }
        Ok(())
    }

    /// Waits while a change starts the server, which takes seconds. Its settings are there already, but whoever took them for
    /// true would look for a server that isn't ready, or never will be.
    pub(crate) fn settle(&self) -> Result<()> {
        match File::open(self.settings_lock()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            lock => Ok(lock?.lock_shared()?),
        }
    }

    fn settings_lock(&self) -> PathBuf {
        self.root.join("settings.lock")
    }

    fn persist(&self, settings: &Settings) -> Result<()> {
        atomic(&self.settings_path(), &serde_json::to_vec(settings)?)?;
        let marker = self.root.join("serving");
        if settings.serving() {
            atomic(&marker, b"")
        } else {
            remove(&marker)
        }
    }

    /// `service` gets the action, and whether to wait until it is done.
    fn apply(
        &self,
        settings: &Settings,
        mut service: impl FnMut(&str, bool) -> Result<()>,
    ) -> Result<()> {
        settings.validate()?;
        // A restored destination may still need pairing. Without even a saved
        // address, there is no valid remote route to enable.
        if settings.enabled && settings.mode == BuildMode::Remote {
            ensure!(
                self.preferred_remote()?.is_some(),
                "Add a remote build server first."
            );
        }
        private(&self.root)?;
        let lock = File::options()
            .append(true)
            .create(true)
            .open(self.settings_lock())?;
        lock.lock()?;
        let old = self.settings()?;
        let action = old.action(settings);
        if let Err(err) = self.persist(settings).and_then(|()| match action {
            Some(name) => service(name, true),
            None => Ok(()),
        }) {
            self.persist(&old)?;
            if old.serving() {
                // The caller hears why at once. Another wait could take as long as the first one.
                let _ = service("start", false);
            }
            return Err(err);
        }
        if !settings.enabled || !settings.incoming {
            remove(&self.root.join("invitation"))?;
        }
        if old.limits.history != settings.limits.history {
            let _ = self.trim_history();
        }
        Ok(())
    }

    pub(crate) fn mode(&self) -> Result<BuildMode> {
        Ok(self.settings()?.mode_in_use())
    }

    pub(crate) fn selected_remote(&self) -> Result<Option<crate::Server>> {
        if self.mode()? == BuildMode::Remote {
            Ok(Some(
                self.remote()?.context("Add a remote build server first.")?,
            ))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Record, Recorder};
    use std::fs;

    #[test]
    fn only_an_explicit_choice_starts_the_service_and_incoming_is_separate() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        assert_eq!(state.mode()?, BuildMode::Normal);
        assert!(!state.root.exists());
        private(&state.root)?;
        fs::write(state.root.join("enabled"), b"")?;
        fs::write(state.root.join("remote.json"), b"legacy")?;
        assert!(!state.enabled());
        assert!(state.selected_remote()?.is_none());
        let mut settings = state.settings()?;
        assert!(!settings.incoming);
        settings.enabled = true;
        let mut actions = Vec::new();
        let mut run = |action: &str, _: bool| {
            actions.push(action.to_owned());
            Ok(())
        };
        state.apply(&settings, &mut run)?;
        assert_eq!(state.mode()?, BuildMode::Local);
        assert!(state.root.join("serving").exists());
        settings.incoming = true;
        state.apply(&settings, &mut run)?;
        settings.mode = BuildMode::Normal;
        state.apply(&settings, &mut run)?;
        assert!(state.root.join("serving").exists());
        settings.enabled = false;
        state.apply(&settings, &mut run)?;
        assert!(!state.root.join("serving").exists());
        assert_eq!(actions, ["start", "restart", "stop"]);
        assert!(state.settings()?.incoming);
        Ok(())
    }

    #[test]
    fn adding_a_remote_server_never_starts_the_local_one() {
        let off = Settings {
            incoming: true,
            ..Settings::default()
        };
        for before in [Settings::default(), off.clone()] {
            let after = before.clone().connected();
            assert_eq!(after.mode_in_use(), BuildMode::Remote);
            assert_eq!(before.action(&after), None);
            assert!(!after.serving());
        }
        // One that already works for other computers goes on.
        let on = Settings {
            enabled: true,
            mode: BuildMode::Normal,
            ..off
        };
        let after = on.clone().connected();
        assert!(after.shared());
        assert_eq!(on.action(&after), None);
    }

    #[test]
    fn invalid_settings_and_a_failed_start_do_not_enable_builds() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let mut settings = Settings {
            enabled: true,
            ..Settings::default()
        };
        settings.limits.memory_percent = 0;
        assert!(state.apply(&settings, |_, _| panic!()).is_err());
        settings.limits.memory_percent = 65;
        assert!(
            state
                .apply(&settings, |_, _| anyhow::bail!("start failed"))
                .is_err()
        );
        assert!(!state.enabled());
        assert!(!state.root.join("serving").exists());
        settings.mode = BuildMode::Remote;
        assert!(state.apply(&settings, |_, _| panic!()).is_err());
        assert_eq!(state.mode()?, BuildMode::Normal);
        Ok(())
    }

    #[test]
    fn cargo_waits_for_a_start_and_never_goes_by_one_that_fails() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let settings = Settings::default().local();
        for works in [false, true] {
            let (asks, asked) = std::sync::mpsc::channel();
            let mut cargo = None;
            let change = state.apply(&settings, |action, _| {
                if action == "start" {
                    let (state, asks) = (state.clone(), asks.clone());
                    cargo = Some(std::thread::spawn(move || {
                        asks.send(())?;
                        state.settle()?;
                        state.mode()
                    }));
                    asked.recv()?;
                    ensure!(works, "start failed");
                }
                Ok(())
            });
            assert_eq!(change.is_ok(), works);
            let expected = if works {
                BuildMode::Local
            } else {
                BuildMode::Normal
            };
            assert_eq!(cargo.unwrap().join().unwrap()?, expected);
        }
        Ok(())
    }

    #[test]
    fn a_cancel_only_ends_a_start_that_a_change_waits_for() -> Result<()> {
        use std::{sync::mpsc, thread};
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        // Nothing has ever started, and later, nothing starts right now.
        state.cancel_with(|_, _| panic!())?;
        let mut settings = Settings {
            enabled: true,
            ..Settings::default()
        };
        state.apply(&settings, |_, _| Ok(()))?;
        state.cancel_with(|_, _| panic!())?;

        // The first restart is cancelled. The second one was done just before the cancel.
        for (parallel, cancelled) in [(2, true), (3, false)] {
            let before = state.settings()?;
            settings.limits.parallel = parallel;
            let (starts, started) = mpsc::channel();
            let (stops, stopped) = mpsc::channel();
            let change = {
                let (state, settings) = (state.clone(), settings.clone());
                thread::spawn(move || {
                    let mut asked = Vec::new();
                    let result = state.apply(&settings, |action, wait| {
                        asked.push(format!("{action} {wait}"));
                        if action == "restart" {
                            starts.send(())?;
                            stopped.recv()?;
                            ensure!(!cancelled, StartCancelled);
                        }
                        Ok(())
                    });
                    (result, asked)
                })
            };
            started.recv()?;
            let mut asked = Vec::new();
            state.cancel_with(|action, wait| {
                asked.push(format!("{action} {wait}"));
                if action == "stop" {
                    stops.send(())?;
                }
                Ok(())
            })?;
            // Whatever came first, the server runs afterwards, because it ran before.
            assert_eq!(asked, ["stop true", "start false"]);
            let (result, asked) = change.join().unwrap();
            if cancelled {
                assert!(result.unwrap_err().is::<StartCancelled>());
                assert_eq!(asked, ["restart true", "start false"]);
                assert_eq!(state.settings()?, before);
            } else {
                result?;
                assert_eq!(asked, ["restart true"]);
                assert_eq!(state.settings()?, settings);
            }
        }
        Ok(())
    }

    #[test]
    fn lowering_the_history_limit_retains_live_jobs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let mut active = Recorder::start(&state, Record::default())?;
        let mut old = Recorder::start(&state, Record::default())?;
        old.finish(0)?;
        let mut settings = state.settings()?;
        settings.limits.history = 1;
        state.set_settings(&settings)?;
        active.stage("Testing")?;
        assert!(state.record(&active.record.id)?.is_some());
        Ok(())
    }
}
