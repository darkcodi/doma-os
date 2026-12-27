//! The clock, the time zone and the language of the computer.
//!
//! [`SystemRegion`] is the real thing, [`FakeRegion`] the one for tests and virtual screens.

use crate::client::{Client, Fault, PATIENCE, shows};
use crate::fake::{Script, Stage};
use crate::files::{Change, Files, NAMES};
use crate::follow::Task;
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RegionState {
    /// Such as `Europe/Berlin`. `None` if the computer has a time zone without a name.
    pub time_zone: Option<String>,
    /// Such as `de_DE.UTF-8`. Only a new version of the system changes it, so there is no request for it.
    pub language: Option<String>,
    /// Whether the time comes from the internet. `None` if nobody can say, because the system gets its time some other way.
    pub automatic: Option<bool>,
}

/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
#[async_trait::async_trait]
pub trait Region: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<RegionState>;

    /// The names of all time zones, in the order of the alphabet.
    async fn time_zones(&self) -> Result<Vec<String>>;

    /// Changes the time zone at once, and it is still there after a restart. If the system was built with one, NixOS keeps it
    /// where nothing can be changed.
    async fn set_time_zone(&self, name: &str) -> Result<()>;

    /// Takes the time from the internet from now on, or stops doing that. It stays like this after a restart.
    async fn set_automatic(&self, on: bool) -> Result<()>;

    /// Sets the clock. Refused while the time comes from the internet, which would change it back.
    async fn set_time(&self, to: jiff::Timestamp) -> Result<()>;
}

const TIME: &str = "org.freedesktop.timedate1";
const TIME_AT: &str = "/org/freedesktop/timedate1";

/// Where `nix/modules/clock.nix` keeps what has to outlast a restart.
const KEPT: &str = "/persistent/doma/clock";
/// Exactly one of these two files is in there. None of them if something else than systemd sets the clock.
const AUTOMATIC: &str = "automatic";
const BY_HAND: &str = "by-hand";

/// `/etc/localtime` and `/etc/locale.conf` for what is, and timedated on the system bus for what should be.
///
/// The root is empty after a restart, so some units of Doma's own keep what was changed. The switch for the time from the
/// internet is such a unit altogether. timedated would disable the service for good, by a change in `/etc/systemd/system`,
/// where NixOS lets nobody change anything. So it stops the service, fails, and the next start has it again.
///
/// timedated has a property with the time zone, too. But it only looks at the file when it starts, so it goes on giving the old
/// one after a new version of the system has changed it.
#[derive(Debug)]
pub struct SystemRegion {
    client: Client,
    systemd: Client,
    state: watch::Receiver<RegionState>,
    _files: Task,
}

impl SystemRegion {
    pub fn start(system_bus: &Connection) -> SystemRegion {
        SystemRegion::with(system_bus, Path::new("/etc"), Path::new(KEPT), PATIENCE)
    }

    /// As [`start`](SystemRegion::start), with other places and another deadline for answers.
    pub fn with(
        system_bus: &Connection,
        etc: &Path,
        kept: &Path,
        patience: Duration,
    ) -> SystemRegion {
        let places = Places {
            etc: etc.to_owned(),
            kept: kept.to_owned(),
        };
        let (tell, state) = watch::channel(places.read());
        let files = Task::spawn(async move {
            if let Err(e) = places.follow(&tell).await {
                tracing::warn!("a new time zone is only noticed after the next sign-in: {e}");
                // What is known now stays, and requests still work.
                tell.closed().await;
            }
        });
        SystemRegion {
            client: Client {
                connection: system_bus.clone(),
                service: TIME,
                name: "timedated",
                what: "The clock",
                patience,
            },
            systemd: Client {
                connection: system_bus.clone(),
                service: "org.freedesktop.systemd1",
                name: "systemd",
                what: "The clock",
                patience,
            },
            state,
            _files: files,
        }
    }
}

impl SystemRegion {
    /// Has systemd do something with a unit. It only notes that, and doesn't wait until it is done.
    async fn unit(&self, method: &str, unit: &str) -> std::result::Result<(), Fault> {
        let _job: zbus::OwnedObjectPath = self
            .systemd
            .call(
                "/org/freedesktop/systemd1",
                "org.freedesktop.systemd1.Manager",
                method,
                &(unit, "replace"),
            )
            .await?;
        Ok(())
    }
}

#[derive(Debug)]
struct Places {
    etc: PathBuf,
    kept: PathBuf,
}

impl Places {
    async fn follow(&self, tell: &watch::Sender<RegionState>) -> std::io::Result<()> {
        let files = Files::new()?;
        files.watch(&self.etc, NAMES)?;
        if let Err(e) = files.watch(&self.kept, NAMES) {
            tracing::debug!("{} can't be watched: {e}", self.kept.display());
        }
        loop {
            // Also the first time, for what happened before the watch.
            let now = self.read();
            tell.send_if_modified(|state| {
                let changed = *state != now;
                *state = now;
                changed
            });
            let ours = |change: &Change| {
                let name = change.name.as_deref().and_then(|name| name.to_str());
                matches!(
                    name,
                    Some("localtime" | "locale.conf" | AUTOMATIC | BY_HAND)
                )
            };
            while !files.changed().await?.iter().any(ours) {}
        }
    }

    fn read(&self) -> RegionState {
        let time_zone = match std::fs::read_link(self.etc.join("localtime")) {
            Ok(target) => target
                .to_str()
                .and_then(|target| target.rsplit_once("/zoneinfo/"))
                .map(|(_, name)| name.to_owned()),
            // Without the file, everything uses this one.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some("UTC".into()),
            Err(_) => None,
        };
        let locale = std::fs::read_to_string(self.etc.join("locale.conf")).unwrap_or_default();
        let language = locale.lines().find_map(|line| {
            let value = line.trim().strip_prefix("LANG=")?;
            let value = value.trim_matches(['"', '\'']);
            (!value.is_empty()).then(|| value.to_owned())
        });
        let there = |name| self.kept.join(name).exists();
        RegionState {
            time_zone,
            language,
            automatic: if there(BY_HAND) {
                Some(false)
            } else {
                there(AUTOMATIC).then_some(true)
            },
        }
    }
}

#[async_trait::async_trait]
impl Region for SystemRegion {
    fn state(&self) -> watch::Receiver<RegionState> {
        self.state.clone()
    }

    async fn time_zones(&self) -> Result<Vec<String>> {
        let mut zones: Vec<String> = self
            .client
            .ask(TIME_AT, TIME, "ListTimezones", &(), "list the time zones")
            .await?;
        zones.sort();
        Ok(zones)
    }

    async fn set_time_zone(&self, name: &str) -> Result<()> {
        // false: never ask for a password
        let answer = self
            .client
            .call::<_, ()>(TIME_AT, TIME, "SetTimezone", &(name, false))
            .await;
        answer.map_err(|fault| match fault.kind() {
            "InvalidArgs" => no_such_zone(name),
            // NixOS sends timedated to `/etc/static`, which is in the Nix store.
            "EROFS" => built_in("time zone"),
            _ => self.client.explain(fault, "change the time zone"),
        })?;
        shows(&self.state, self.client.patience, |state| {
            state.time_zone.as_deref() == Some(name)
        })
        .await;
        // Again, and not only started: one that is still busy with the time zone before could miss this one.
        if let Err(fault) = self
            .unit("RestartUnit", "doma-keep-time-zone.service")
            .await
        {
            tracing::warn!("the time zone may be another one after a restart: {fault:?}");
        }
        Ok(())
    }

    async fn set_automatic(&self, on: bool) -> Result<()> {
        let doing = if on {
            "take the time from the internet"
        } else {
            "stop taking the time from the internet"
        };
        if self.state.borrow().automatic == Some(on) {
            return Ok(());
        }
        let unit = if on {
            "doma-clock-automatic.service"
        } else {
            "doma-clock-by-hand.service"
        };
        self.unit("StartUnit", unit)
            .await
            .map_err(|fault| match fault.kind() {
                "NoSuchUnit" => built_in("source of the time"),
                _ => self.systemd.explain(fault, doing),
            })?;
        // systemd has only noted it so far. The unit says that it is done with one of the two files.
        shows(&self.state, self.systemd.patience, |state| {
            state.automatic == Some(on)
        })
        .await;
        if self.state.borrow().automatic == Some(on) {
            return Ok(());
        }
        Err(Error::Failed(format!(
            "Doma can't {doing}. The log of {unit} says why."
        )))
    }

    async fn set_time(&self, to: jiff::Timestamp) -> Result<()> {
        // false: this is the time itself and not a difference. And never ask for a password
        let answer = self
            .client
            .call::<_, ()>(
                TIME_AT,
                TIME,
                "SetTime",
                &(to.as_microsecond(), false, false),
            )
            .await;
        answer.map_err(|fault| match fault.kind() {
            "AutomaticTimeSyncEnabled" => comes_from_the_internet(),
            // It takes no time before its own release.
            "InvalidArgs" => too_early(),
            _ => self.client.explain(fault, "set the clock"),
        })
    }
}

fn no_such_zone(name: &str) -> Error {
    Error::NotFound(format!("There is no time zone called {name}."))
}

fn built_in(what: &str) -> Error {
    Error::Refused(format!(
        "The {what} is built into this version of your system, so it can't be changed here."
    ))
}

fn comes_from_the_internet() -> Error {
    Error::Refused(
        "The time comes from the internet. Turn that off first to set the clock yourself.".into(),
    )
}

fn too_early() -> Error {
    Error::Refused("The clock can't be set to a time that long ago.".into())
}

/// A computer in Berlin that speaks English and takes its time from the internet.
///
/// It has no clock of its own. What [`set_time`](Region::set_time) was asked for is in the [`script`](FakeRegion::script).
#[derive(Debug)]
pub struct FakeRegion {
    stage: Stage<RegionState>,
}

/// The time zones that [`FakeRegion`] knows.
const ZONES: [&str; 5] = [
    "America/New_York",
    "Asia/Tokyo",
    "Europe/Berlin",
    "Europe/London",
    "UTC",
];

impl Default for FakeRegion {
    fn default() -> FakeRegion {
        FakeRegion::new()
    }
}

impl FakeRegion {
    pub fn new() -> FakeRegion {
        FakeRegion {
            stage: Stage::new(RegionState {
                time_zone: Some("Europe/Berlin".into()),
                language: Some("en_US.UTF-8".into()),
                automatic: Some(true),
            }),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeRegion {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Another program or a new version of the system changes it.
    pub fn change(&self, time_zone: &str, language: &str) {
        self.stage.change(|state| {
            state.time_zone = Some(time_zone.into());
            state.language = Some(language.into());
        });
    }
}

#[async_trait::async_trait]
impl Region for FakeRegion {
    fn state(&self) -> watch::Receiver<RegionState> {
        self.stage.state.subscribe()
    }

    async fn time_zones(&self) -> Result<Vec<String>> {
        self.stage.turn("time-zones".into()).await?;
        Ok(ZONES.map(str::to_owned).to_vec())
    }

    async fn set_time_zone(&self, name: &str) -> Result<()> {
        self.stage.turn(format!("set-time-zone {name}")).await?;
        if !ZONES.contains(&name) {
            return Err(no_such_zone(name));
        }
        self.stage
            .change(|state| state.time_zone = Some(name.into()));
        Ok(())
    }

    async fn set_automatic(&self, on: bool) -> Result<()> {
        self.stage.turn(format!("set-automatic {on}")).await?;
        self.stage.change(|state| state.automatic = Some(on));
        Ok(())
    }

    async fn set_time(&self, to: jiff::Timestamp) -> Result<()> {
        self.stage.turn(format!("set-time {to}")).await?;
        if self.stage.state.borrow().automatic == Some(true) {
            return Err(comes_from_the_internet());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn reads_what_nixos_and_timedated_write() {
        let folder = tempfile::tempdir().unwrap();
        let etc = folder.path();
        let places = Places {
            etc: etc.to_owned(),
            kept: etc.join("clock"),
        };
        let now = |time_zone: Option<&str>, language: Option<&str>| {
            let state = places.read();
            assert_eq!(state.time_zone.as_deref(), time_zone);
            assert_eq!(state.language.as_deref(), language);
        };
        now(Some("UTC"), None);
        let link = etc.join("localtime");
        symlink("/etc/zoneinfo/America/Argentina/Ushuaia", &link).unwrap();
        let locale = etc.join("locale.conf");
        std::fs::write(&locale, "LC_TIME=de_DE.UTF-8\nLANG=\"en_GB.UTF-8\"\n").unwrap();
        now(Some("America/Argentina/Ushuaia"), Some("en_GB.UTF-8"));
        // Somebody has copied the file instead.
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "TZif2").unwrap();
        std::fs::write(&locale, [0xff, 0xfe]).unwrap();
        now(None, None);

        assert_eq!(places.read().automatic, None);
        std::fs::create_dir(&places.kept).unwrap();
        assert_eq!(places.read().automatic, None);
        std::fs::write(places.kept.join(AUTOMATIC), "").unwrap();
        assert_eq!(places.read().automatic, Some(true));
        std::fs::rename(places.kept.join(AUTOMATIC), places.kept.join(BY_HAND)).unwrap();
        assert_eq!(places.read().automatic, Some(false));
    }
}
