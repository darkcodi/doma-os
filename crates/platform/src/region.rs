//! The time zone and the language of the computer.
//!
//! [`SystemRegion`] is the real thing, [`FakeRegion`] the one for tests and virtual screens.

use crate::client::{Client, PATIENCE, shows};
use crate::fake::{Script, Stage};
use crate::files::{Change, Files, NAMES};
use crate::follow::Task;
use crate::{Error, Result};
use std::path::Path;
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RegionState {
    /// Such as `Europe/Berlin`. `None` if the computer has a time zone without a name.
    pub time_zone: Option<String>,
    /// Such as `de_DE.UTF-8`. Only a new version of the system changes it, so there is no request for it.
    pub language: Option<String>,
}

/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
#[async_trait::async_trait]
pub trait Region: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<RegionState>;

    /// The names of all time zones, in the order of the alphabet.
    async fn time_zones(&self) -> Result<Vec<String>>;

    /// Changes the time zone at once, until a version of the system says otherwise. If the profile sets one, NixOS keeps it
    /// where nothing can be changed, and the profile is the place to change it.
    async fn set_time_zone(&self, name: &str) -> Result<()>;
}

const TIME: &str = "org.freedesktop.timedate1";
const TIME_AT: &str = "/org/freedesktop/timedate1";

/// `/etc/localtime` and `/etc/locale.conf` for what is, and timedated on the system bus for what should be.
///
/// timedated has a property with the time zone, too. But it only looks at the file when it starts, so it goes on giving the old
/// one after a new version of the system has changed it.
#[derive(Debug)]
pub struct SystemRegion {
    client: Client,
    state: watch::Receiver<RegionState>,
    _files: Task,
}

impl SystemRegion {
    pub fn start(system_bus: &Connection) -> SystemRegion {
        SystemRegion::with(system_bus, Path::new("/etc"), PATIENCE)
    }

    /// As [`start`](SystemRegion::start), with another place for `/etc` and another deadline for answers.
    pub fn with(system_bus: &Connection, etc: &Path, patience: Duration) -> SystemRegion {
        let (tell, state) = watch::channel(read(etc));
        let etc = etc.to_owned();
        let files = Task::spawn(async move {
            if let Err(e) = follow(&etc, &tell).await {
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
                what: "The time zone",
                patience,
            },
            state,
            _files: files,
        }
    }
}

async fn follow(etc: &Path, tell: &watch::Sender<RegionState>) -> std::io::Result<()> {
    let files = Files::new()?;
    files.watch(etc, NAMES)?;
    loop {
        // Also the first time, for what happened before the watch.
        let now = read(etc);
        tell.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        let ours = |change: &Change| {
            let name = change.name.as_deref().and_then(|name| name.to_str());
            matches!(name, Some("localtime" | "locale.conf"))
        };
        while !files.changed().await?.iter().any(ours) {}
    }
}

fn read(etc: &Path) -> RegionState {
    let time_zone = match std::fs::read_link(etc.join("localtime")) {
        Ok(target) => target
            .to_str()
            .and_then(|target| target.rsplit_once("/zoneinfo/"))
            .map(|(_, name)| name.to_owned()),
        // Without the file, everything uses this one.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some("UTC".into()),
        Err(_) => None,
    };
    let locale = std::fs::read_to_string(etc.join("locale.conf")).unwrap_or_default();
    let language = locale.lines().find_map(|line| {
        let value = line.trim().strip_prefix("LANG=")?;
        let value = value.trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.to_owned())
    });
    RegionState {
        time_zone,
        language,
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
            "EROFS" => from_profile(),
            _ => self.client.explain(fault, "change the time zone"),
        })?;
        shows(&self.state, self.client.patience, |state| {
            state.time_zone.as_deref() == Some(name)
        })
        .await;
        Ok(())
    }
}

fn no_such_zone(name: &str) -> Error {
    Error::NotFound(format!("There is no time zone called {name}."))
}

fn from_profile() -> Error {
    Error::Refused("The time zone comes from your profile. Change it there.".into())
}

/// A computer in Berlin that speaks English.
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn reads_what_nixos_and_timedated_write() {
        let etc = tempfile::tempdir().unwrap();
        let state = |time_zone: Option<&str>, language: Option<&str>| RegionState {
            time_zone: time_zone.map(str::to_owned),
            language: language.map(str::to_owned),
        };
        assert_eq!(read(etc.path()), state(Some("UTC"), None));
        let link = etc.path().join("localtime");
        symlink("/etc/zoneinfo/America/Argentina/Ushuaia", &link).unwrap();
        let locale = etc.path().join("locale.conf");
        std::fs::write(&locale, "LC_TIME=de_DE.UTF-8\nLANG=\"en_GB.UTF-8\"\n").unwrap();
        let zone = Some("America/Argentina/Ushuaia");
        assert_eq!(read(etc.path()), state(zone, Some("en_GB.UTF-8")));
        // Somebody has copied the file instead.
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "TZif2").unwrap();
        std::fs::write(&locale, [0xff, 0xfe]).unwrap();
        assert_eq!(read(etc.path()), state(None, None));
    }
}
