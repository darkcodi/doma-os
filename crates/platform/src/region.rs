//! The time zone and the language of the computer.
//!
//! [`SystemRegion`] is the real thing, [`FakeRegion`] the one for tests and virtual screens.

use crate::client::{Client, PATIENCE, shows};
use crate::fake::{Script, Stage};
use crate::files::{Files, NAMES};
use crate::follow::{Following, Listener, Plan, Source, Task};
use crate::mirror::Mirror;
use crate::{Error, Result};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, watch};
use zbus::Connection;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RegionState {
    /// Such as `Europe/Berlin`. `None` while it isn't known.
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

    /// Changes the time zone at once, until a version of the system says otherwise. If the profile sets one, NixOS doesn't
    /// allow it, and the profile is the place to change it.
    async fn set_time_zone(&self, name: &str) -> Result<()>;
}

const TIME: &str = "org.freedesktop.timedate1";
const TIME_AT: &str = "/org/freedesktop/timedate1";
const LOCALE: &str = "org.freedesktop.locale1";
const LOCALE_AT: &str = "/org/freedesktop/locale1";

/// timedated and localed, on the system bus. Both start when they are asked, and end soon after.
#[derive(Debug)]
pub struct SystemRegion {
    client: Client,
    state: watch::Receiver<RegionState>,
    _following: [Following; 2],
    _files: Task,
}

impl SystemRegion {
    /// Returns once the state is known, or after a few seconds if the services are slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> SystemRegion {
        SystemRegion::with(system_bus, Path::new("/etc"), PATIENCE).await
    }

    /// As [`start`](SystemRegion::start), with another place for `/etc` and another deadline for answers.
    pub async fn with(system_bus: &Connection, etc: &Path, patience: Duration) -> SystemRegion {
        let tell = Arc::new(watch::Sender::new(RegionState::default()));
        let state = tell.subscribe();
        let plan = |service, path: &str| Plan {
            service,
            source: Source::Objects(vec![(path.into(), service)]),
            interfaces: &[TIME, LOCALE],
            on_demand: true,
            details: None,
        };
        let following = [
            Following::start(system_bus, plan(TIME, TIME_AT), News(Arc::clone(&tell))),
            Following::start(system_bus, plan(LOCALE, LOCALE_AT), News(tell)),
        ];
        // A new version of the system changes the files without telling the services.
        let etc = etc.to_owned();
        let again = [following[0].read_again(), following[1].read_again()];
        let files = Task::spawn(async move {
            if let Err(e) = follow(&etc, &again).await {
                tracing::warn!("a new time zone is only noticed after the next sign-in: {e}");
            }
        });
        for following in &following {
            following.known(patience).await;
        }
        SystemRegion {
            client: Client {
                connection: system_bus.clone(),
                service: TIME,
                name: "timedated",
                what: "The time zone",
                patience,
            },
            state,
            _following: following,
            _files: files,
        }
    }
}

struct News(Arc<watch::Sender<RegionState>>);

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        let Some(mirror) = mirror else { return };
        let time = mirror.object(TIME_AT);
        let locale = mirror.object(LOCALE_AT);
        self.0.send_if_modified(|state| {
            let mut now = state.clone();
            if time.has(TIME) {
                now.time_zone = time.text(TIME, "Timezone").map(str::to_owned);
            }
            if locale.has(LOCALE) {
                let variables = locale.texts(LOCALE, "Locale");
                let language = variables.iter().find_map(|text| text.strip_prefix("LANG="));
                now.language = language.map(str::to_owned);
            }
            let changed = *state != now;
            *state = now;
            changed
        });
    }
}

async fn follow(etc: &Path, again: &[Arc<Notify>; 2]) -> std::io::Result<()> {
    let files = Files::new()?;
    files.watch(etc, NAMES)?;
    loop {
        for change in files.changed().await? {
            match change.name.as_deref().and_then(|name| name.to_str()) {
                Some("localtime") => again[0].notify_one(),
                Some("locale.conf") => again[1].notify_one(),
                _ => {}
            }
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
            "NotSupported" => from_profile(),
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
