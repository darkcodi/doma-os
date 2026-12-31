//! The first start of the build server on this computer. It downloads about 1 GB, so nobody waits for that in a call.
//!
//! `doma-build-tools.service` only gets the tools. The profile service waits for it, and makes the change afterwards, when the
//! start of the server takes seconds. Until then, the settings, the profile and Cargo stay as they were. So a failure or
//! **Stop** has nothing to take back.
//!
//! Every window reads `wait.json`. It counts only while the profile service holds `wait.lock`, which the kernel lets go of
//! however that ends. So a crash or a sign-out leaves no wait, and only a failure stays to be read. Taking the file away is
//! how somebody says that nobody wants the server any more.

use crate::settings::{StartCancelled, systemctl};
use crate::state::{State, atomic, private, remove};
use anyhow::{Context, Result, anyhow, bail, ensure};
use doma_activation_helper::nix::Download;
use doma_profile::BuildServerSettings as Host;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{error, fmt};

/// The unit that gets the tools and ends.
pub const TOOLS: &str = "doma-build-tools.service";

/// What a window shows of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wait {
    /// The tools are on their way. How much of them is here, in percent, once Nix knows how much there is.
    Tools(Option<u8>),
    /// They arrive, but Nix can't say how much there is.
    Unmeasured,
    /// The tools are here, and the server starts.
    Server,
    /// Nobody waits any more. The last try ended without a build server.
    Failed(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    Offline,
    DiskFull,
    /// Nix couldn't put the tools together.
    Tools,
    Server,
}

impl Reason {
    /// The end of a sentence that begins with "because", and what somebody can do.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Offline => (
                "the download broke off",
                "Check your internet connection. What has arrived is there for the next time.",
            ),
            Self::DiskFull => ("the disk is full", "Free some space, then try again."),
            Self::Tools => (
                "Nix couldn’t prepare the build tools",
                "Event Viewer has the details.",
            ),
            Self::Server => (
                "its service reported a problem",
                "Event Viewer has the details.",
            ),
        }
    }

    fn of(text: &str) -> Self {
        let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if says(&["No space left on device", "Disk quota exceeded"]) {
            Self::DiskFull
        } else if says(&[
            "unable to download",
            "resolve host",
            "due to networking issues",
        ]) {
            Self::Offline
        } else {
            Self::Tools
        }
    }
}

/// The server would need its tools now, and a call never waits for that download. Find it with `error.is::<ToolsMissing>()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolsMissing;

impl fmt::Display for ToolsMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "The build server has to download its tools first. Set it up in Control Panel, under Build server.",
        )
    }
}

impl error::Error for ToolsMissing {}

/// As long as somebody has this, every window sees the wait.
pub struct Waiting {
    state: State,
    _lock: File,
}

impl Waiting {
    /// Whether nobody has stopped it.
    pub fn is_wanted(&self) -> bool {
        self.state.wait_path().exists()
    }

    /// The tools are here.
    pub fn starts(&self) -> Result<()> {
        self.state.tell(Wait::Server)
    }

    /// Without a reason, it was stopped. If the tools didn't come, `doma-build-tools.service` knows more about it. Windows hear
    /// of a failure only here, once somebody can try again.
    pub fn failed(self, reason: Option<Reason>) -> Result<Option<Reason>> {
        let told = match reason {
            Some(Reason::Tools) => {
                let said = fs::read(self.state.root.join("tools.failed"));
                let said = said
                    .ok()
                    .and_then(|said| serde_json::from_slice(&said).ok());
                said.or(reason)
            }
            _ => reason,
        };
        match told {
            Some(reason) => self.state.tell(Wait::Failed(reason))?,
            None => remove(&self.state.wait_path())?,
        }
        Ok(told)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if !matches!(self.state.wait(), Some(Wait::Failed(_))) {
            let _ = remove(&self.state.wait_path());
        }
    }
}

/// For everybody who looks at it.
impl State {
    pub fn wait(&self) -> Option<Wait> {
        let wait = serde_json::from_slice(&fs::read(self.wait_path()).ok()?).ok()?;
        (matches!(wait, Wait::Failed(_)) || self.is_held()).then_some(wait)
    }

    fn waits(&self) -> bool {
        self.wait()
            .is_some_and(|wait| !matches!(wait, Wait::Failed(_)))
    }

    /// The server can start in seconds. Older tools count, too.
    pub fn has_tools(&self) -> bool {
        self.root.join("tools/bin/doma-build-env").exists()
    }

    /// Whoever shows the window **Build server** keeps this open. Nobody else has to tell the owner how the wait ended.
    pub fn watch(&self) -> Result<File> {
        private(&self.root)?;
        let file = self.locked("window.lock")?;
        file.lock_shared()?;
        Ok(file)
    }

    pub fn is_watched(&self) -> bool {
        let file = File::open(self.root.join("window.lock"));
        file.is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)))
    }

    fn wait_path(&self) -> PathBuf {
        self.root.join("wait.json")
    }

    fn tell(&self, wait: Wait) -> Result<()> {
        atomic(&self.wait_path(), &serde_json::to_vec(&wait)?)
    }

    fn locked(&self, name: &str) -> Result<File> {
        let mut file = File::options();
        Ok(file.create(true).append(true).open(self.root.join(name))?)
    }

    /// Whoever only looks shares the lock, so that nobody takes one of them for somebody who waits.
    fn is_held(&self) -> bool {
        let file = File::open(self.root.join("wait.lock"));
        file.is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
    }

    /// `doma-build-server enable`. It says what takes long, and Ctrl+C ends it with [`StartCancelled`].
    pub fn enable(&self, incoming: bool) -> Result<()> {
        let mut settings = self.settings()?;
        settings.enabled = true;
        settings.incoming |= incoming;
        let state = self.clone();
        let change = move || {
            if settings.serving() {
                println!(
                    "{}",
                    match state.has_tools() {
                        true => "Starting the build server.",
                        false =>
                            "Downloading the compiler and its tools. This can take several minutes. Press Ctrl+C to stop.",
                    }
                );
            }
            state.set_settings(&settings)?;
            state.until_it_is_over()?;
            if let Some(Wait::Failed(reason)) = state.wait() {
                let (why, help) = reason.words();
                bail!("The local build server couldn’t start, because {why}. {help}");
            }
            ensure!(
                state.settings_in_use()?.serving() || !settings.serving(),
                StartCancelled
            );
            Ok(())
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    self.stop_waiting()?;
                    Err(StartCancelled.into())
                }
                changed = tokio::task::spawn_blocking(change) => changed?,
            }
        })
    }

    /// Ends the wait, also if the server is starting already. What was chosen before counts again, and what has arrived is
    /// there for the next time.
    pub fn stop_waiting(&self) -> Result<()> {
        if self.waits() {
            remove(&self.wait_path())?;
            systemctl(&[], "stop", TOOLS)?;
        }
        self.cancel_start()?;
        self.until_it_is_over()?;
        // A profile that arrived with the local server on would begin again at the next sign-in.
        let Some(editor) = &self.editor else {
            return Ok(());
        };
        let runs = Self::new(self.root.clone(), self.cache.clone()).import_host()?;
        let host = Host {
            enabled: runs.enabled,
            mode: runs.mode,
            incoming: runs.incoming,
            remote: runs.remote,
            ..editor.host.clone()
        };
        match host == editor.host {
            true => Ok(()),
            false => self.write_host(&host),
        }
    }

    fn until_it_is_over(&self) -> Result<()> {
        match File::open(self.root.join("wait.lock")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            lock => Ok(lock?.lock_shared()?),
        }
    }
}

/// For the profile service.
impl State {
    /// One at a time. A second one would wait here for the first.
    pub fn begin_wait(&self, wait: Wait) -> Result<Waiting> {
        private(&self.root)?;
        let lock = self.locked("wait.lock")?;
        lock.lock()?;
        self.tell(wait)?;
        Ok(Waiting {
            state: Self::new(self.root.clone(), self.cache.clone()),
            _lock: lock,
        })
    }

    /// Nobody wants the server any more. A failure from before is no news then, either.
    pub(crate) fn end_wait(&self) -> Result<()> {
        let waits = self.waits();
        remove(&self.wait_path())?;
        match waits {
            true => systemctl(&["--no-block"], "stop", TOOLS),
            false => Ok(()),
        }
    }

    /// The server runs now.
    pub(crate) fn forget_failure(&self) -> Result<()> {
        match self.waits() {
            true => Ok(()),
            false => remove(&self.wait_path()),
        }
    }
}

/// For the units.
impl State {
    /// Before each start of the server. Newer tools come in the background, so that the start never waits for them.
    pub fn renew_tools(&self, from: &Path) -> Result<()> {
        let made = fs::read(self.root.join("tools.from"));
        if made.is_ok_and(|made| made == from.as_os_str().as_encoded_bytes()) {
            return Ok(());
        }
        systemctl(&["--no-block"], "start", TOOLS)
    }

    /// What `doma-build-tools.service` does. `nix` is the program, and `from` the file that says what the tools are. If
    /// somebody waits for them, every window sees how far they are.
    pub fn get_tools(&self, nix: &Path, from: &Path) -> Result<()> {
        private(&self.root)?;
        let waits = || self.is_held();
        // Somebody has stopped it before it began.
        ensure!(!waits() || self.wait_path().exists(), StartCancelled);
        let failed = self.root.join("tools.failed");
        remove(&failed)?;
        let fetched = self.fetch(nix, from, |wait| match waits() {
            true => self.tell(wait),
            false => Ok(()),
        });
        if let Err(error) = &fetched {
            let reason = Reason::of(&format!("{error:#}"));
            atomic(&failed, &serde_json::to_vec(&reason)?)?;
        }
        fetched
    }

    /// Keeps the tools through garbage collection. The link changes only once all of them are here.
    fn fetch(&self, nix: &Path, from: &Path, tell: impl Fn(Wait) -> Result<()>) -> Result<()> {
        let mut nix = Command::new(nix)
            .args(["build", "--log-format", "internal-json", "--file"])
            .arg(from)
            .arg("--out-link")
            .arg(self.root.join("tools"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot start Nix")?;
        let said = BufReader::new(nix.stderr.take().context("Nix has no output")?);
        let mut download = Download::default();
        let mut shown = Wait::Tools(None);
        // Whatever Nix writes without its own format, such as a mistake in its settings.
        let mut other = String::new();
        let mut offline = false;
        for line in said.split(b'\n') {
            let line = String::from_utf8_lossy(&line?).into_owned();
            if !line.starts_with("@nix ") {
                other = line;
                continue;
            }
            download.line(&line);
            offline |= line.contains("disabling binary cache");
            // Without its cache, Nix would compile a whole compiler. Only the link to all the tools is made here.
            if offline && download.builds() > 1 {
                nix.kill()?;
                nix.wait()?;
                bail!("Nix is unable to download from its cache.");
            }
            let now = share(download.arrived(), download.size(), shown);
            if now != shown {
                tell(now)?;
                shown = now;
            }
        }
        if !nix.wait()?.success() {
            let errors = download.errors().join("\n");
            let why = if errors.is_empty() { other } else { errors };
            return Err(anyhow!(why).context("Nix couldn’t get the build tools"));
        }
        ensure!(self.has_tools(), "The build tools are incomplete.");
        atomic(
            &self.root.join("tools.from"),
            from.as_os_str().as_encoded_bytes(),
        )
    }
}

/// More can turn up on the way. What has arrived never goes back because of that.
fn share(arrived: u64, size: Option<u64>, before: Wait) -> Wait {
    let Some(size) = size.filter(|_| arrived > 0) else {
        return match arrived {
            0 => before,
            _ => Wait::Unmeasured,
        };
    };
    let percent = (u128::from(arrived) * 100 / u128::from(size)).min(100) as u8;
    match before {
        Wait::Tools(Some(before)) => Wait::Tools(Some(percent.max(before))),
        _ => Wait::Tools(Some(percent)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_shows_only_what_has_arrived_and_never_goes_back() {
        let mut shown = Wait::Tools(None);
        for (arrived, size, expected) in [
            (0, None, Wait::Tools(None)),
            (0, Some(1000), Wait::Tools(None)),
            (400, Some(1000), Wait::Tools(Some(40))),
            (410, Some(2000), Wait::Tools(Some(40))),
            (1000, Some(2000), Wait::Tools(Some(50))),
            // A package that was asked for twice counts twice.
            (2100, Some(2000), Wait::Tools(Some(100))),
        ] {
            shown = share(arrived, size, shown);
            assert_eq!(shown, expected, "{arrived} of {size:?}");
        }
        assert_eq!(share(5, None, Wait::Tools(None)), Wait::Unmeasured);
    }
}
