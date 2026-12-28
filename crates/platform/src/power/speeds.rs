//! How fast the computer is: as needed, slower to save power, or as fast as it can.
//!
//! [`PowerProfiles`] is power-profiles-daemon, which runs as root and tells the kernel. It acts when it is asked and when a computer is
//! plugged in or out, and never looks by itself. Where it isn't running, there is nothing to choose: what the kernel has for this
//! belongs to root. [`FakeSpeeds`] is for tests and virtual screens.

use crate::client::{Client, PATIENCE, shows};
use crate::error::{Error, Result};
use crate::fake::{Script, Stage};
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::Mirror;
use doma_profile::Speed;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::watch;
use zbus::{Connection, Variant};

const SERVICE: &str = "org.freedesktop.UPower.PowerProfiles";
const PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpeedState {
    /// What this computer can really do, in the order of [`Speed::ALL`]. Empty if nothing would become different.
    pub speeds: Vec<Speed>,
    pub now: Option<Speed>,
}

#[async_trait::async_trait]
pub trait Speeds: Send + Sync {
    /// What is known now, and a way to wait for the next change. Other programs can change it, too.
    fn state(&self) -> watch::Receiver<SpeedState>;

    async fn choose(&self, speed: Speed) -> Result<()>;
}

/// power-profiles-daemon, on the system bus.
#[derive(Debug)]
pub struct PowerProfiles {
    client: Client,
    state: watch::Receiver<SpeedState>,
    _following: Following,
}

impl PowerProfiles {
    /// Returns once the state is known, or after a few seconds if the service is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> PowerProfiles {
        PowerProfiles::with_patience(system_bus, PATIENCE).await
    }

    /// As [`start`](PowerProfiles::start), with another deadline.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> PowerProfiles {
        let (tell, state) = watch::channel(SpeedState::default());
        let plan = Plan {
            service: SERVICE,
            source: Source::Objects(vec![(PATH.to_owned(), SERVICE)]),
            interfaces: &[SERVICE],
            details: None,
        };
        let following = Following::start(system_bus, plan, News(tell));
        following.known(patience).await;
        PowerProfiles {
            client: Client {
                connection: system_bus.clone(),
                service: SERVICE,
                name: "power-profiles-daemon",
                what: "The speed of this computer",
                patience,
            },
            state,
            _following: following,
        }
    }
}

fn missing(speed: Speed) -> Error {
    Error::Unavailable(format!("This computer has no \"{}\".", speed.title()))
}

#[async_trait::async_trait]
impl Speeds for PowerProfiles {
    fn state(&self) -> watch::Receiver<SpeedState> {
        self.state.clone()
    }

    async fn choose(&self, speed: Speed) -> Result<()> {
        if !self.state.borrow().speeds.contains(&speed) {
            return Err(missing(speed));
        }
        let name = Variant::from(name(speed));
        self.client
            .set(PATH, SERVICE, "ActiveProfile", name)
            .await
            .map_err(|fault| self.client.explain(fault, "change how fast it is"))?;
        shows(&self.state, self.client.patience, |state| {
            state.now == Some(speed)
        })
        .await;
        Ok(())
    }
}

fn name(speed: Speed) -> &'static str {
    match speed {
        Speed::AsNeeded => "balanced",
        Speed::SavePower => "power-saver",
        Speed::Full => "performance",
    }
}

struct News(watch::Sender<SpeedState>);

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        let now = mirror.map(read).unwrap_or_default();
        self.0.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
    }
}

fn read(mirror: &Mirror) -> SpeedState {
    let service = mirror.object(PATH);
    let mut found = Vec::new();
    // The service has its first two names on every computer. Where nothing is behind them, it calls its driver a placeholder.
    let mut is_real = false;
    if let Some(Variant::Array(list)) = service.value(SERVICE, "Profiles") {
        for entry in list.iter() {
            let Variant::Dict(entry) = entry else {
                continue;
            };
            let text = |key: &'static str| entry.get::<_, String>(&key).ok().flatten();
            found.extend(text("Profile"));
            is_real |= ["CpuDriver", "PlatformDriver", "Driver"]
                .into_iter()
                .filter_map(text)
                .any(|driver| !matches!(driver.as_str(), "placeholder" | "multiple"));
        }
    }
    if !is_real {
        return SpeedState::default();
    }
    let active = service.text(SERVICE, "ActiveProfile");
    let speeds = Speed::ALL.into_iter();
    SpeedState {
        speeds: speeds
            .clone()
            .filter(|speed| found.iter().any(|found| found == name(*speed)))
            .collect(),
        now: speeds.clone().find(|speed| Some(name(*speed)) == active),
    }
}

/// A computer that can save power, as most laptops, and runs as needed.
#[derive(Debug)]
pub struct FakeSpeeds {
    stage: Stage<SpeedState>,
    /// Where the last one is written down, for whoever looks from outside.
    file: Option<PathBuf>,
}

impl Default for FakeSpeeds {
    fn default() -> FakeSpeeds {
        FakeSpeeds::new()
    }
}

impl FakeSpeeds {
    pub fn new() -> FakeSpeeds {
        FakeSpeeds {
            stage: Stage::new(SpeedState {
                speeds: vec![Speed::AsNeeded, Speed::SavePower],
                now: Some(Speed::AsNeeded),
            }),
            file: None,
        }
    }

    /// The computer of a virtual screen. A test finds the speed in the file `speed`, beside [`laptop`](super::FakePower::pretend).
    pub fn pretend() -> FakeSpeeds {
        FakeSpeeds {
            file: super::pretended::folder().map(|folder| folder.join("speed")),
            ..FakeSpeeds::new()
        }
    }

    /// What it was asked, such as `Save power`, and how it answers.
    pub fn script(&self) -> &Script {
        &self.stage.script
    }
}

#[async_trait::async_trait]
impl Speeds for FakeSpeeds {
    fn state(&self) -> watch::Receiver<SpeedState> {
        self.stage.state.subscribe()
    }

    async fn choose(&self, speed: Speed) -> Result<()> {
        self.stage.turn(speed.title().into()).await?;
        if !self.stage.state.borrow().speeds.contains(&speed) {
            return Err(missing(speed));
        }
        self.stage.change(|state| state.now = Some(speed));
        if let Some(file) = &self.file {
            let name = serde_json::to_string(&speed).unwrap_or_default();
            if let Err(e) = std::fs::write(file, name.trim_matches('"')) {
                tracing::warn!("{} can't be written: {e}", file.display());
            }
        }
        Ok(())
    }
}
