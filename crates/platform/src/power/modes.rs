//! The power modes: slower to save power, balanced, or as fast as the computer can.
//!
//! [`PowerProfiles`] is power-profiles-daemon, which runs as root and tells the kernel. It acts when it is asked and when a computer is
//! plugged in or out, and never looks by itself. Where it isn't running, there is nothing to choose: what the kernel has for this
//! belongs to root. [`FakeModes`] is for tests and virtual screens.

use crate::client::{Client, PATIENCE, shows};
use crate::error::{Error, Result};
use crate::fake::{Script, Stage};
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::Mirror;
use doma_profile::PowerMode;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::watch;
use zbus::{Connection, Variant};

const SERVICE: &str = "org.freedesktop.UPower.PowerProfiles";
const PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModeState {
    /// What this computer can really do, in the order of [`PowerMode::ALL`]. Empty if nothing would become different.
    pub modes: Vec<PowerMode>,
    pub now: Option<PowerMode>,
}

#[async_trait::async_trait]
pub trait Modes: Send + Sync {
    /// What is known now, and a way to wait for the next change. Other programs can change it, too.
    fn state(&self) -> watch::Receiver<ModeState>;

    async fn choose(&self, mode: PowerMode) -> Result<()>;
}

/// power-profiles-daemon, on the system bus.
#[derive(Debug)]
pub struct PowerProfiles {
    client: Client,
    state: watch::Receiver<ModeState>,
    _following: Following,
}

impl PowerProfiles {
    /// Returns once the state is known, or after a few seconds if the service is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> PowerProfiles {
        PowerProfiles::with_patience(system_bus, PATIENCE).await
    }

    /// As [`start`](PowerProfiles::start), with another deadline.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> PowerProfiles {
        let (tell, state) = watch::channel(ModeState::default());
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
                what: "The power mode of this computer",
                patience,
            },
            state,
            _following: following,
        }
    }
}

fn missing(mode: PowerMode) -> Error {
    Error::Unavailable(format!(
        "This computer has no power mode \"{}\".",
        mode.title()
    ))
}

#[async_trait::async_trait]
impl Modes for PowerProfiles {
    fn state(&self) -> watch::Receiver<ModeState> {
        self.state.clone()
    }

    async fn choose(&self, mode: PowerMode) -> Result<()> {
        if !self.state.borrow().modes.contains(&mode) {
            return Err(missing(mode));
        }
        let name = Variant::from(mode.name());
        self.client
            .set(PATH, SERVICE, "ActiveProfile", name)
            .await
            .map_err(|fault| self.client.explain(fault, "change how fast it is"))?;
        shows(&self.state, self.client.patience, |state| {
            state.now == Some(mode)
        })
        .await;
        Ok(())
    }
}

struct News(watch::Sender<ModeState>);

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

fn read(mirror: &Mirror) -> ModeState {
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
        return ModeState::default();
    }
    let active = service.text(SERVICE, "ActiveProfile");
    // The service has the same names for them as the profile.
    let modes = PowerMode::ALL.into_iter();
    ModeState {
        modes: modes
            .clone()
            .filter(|mode| found.iter().any(|found| found == mode.name()))
            .collect(),
        now: modes.clone().find(|mode| Some(mode.name()) == active),
    }
}

/// A computer with all modes, as most laptops.
#[derive(Debug)]
pub struct FakeModes {
    stage: Stage<ModeState>,
    /// Where the last one is written down, for whoever looks from outside.
    file: Option<PathBuf>,
}

impl Default for FakeModes {
    fn default() -> FakeModes {
        FakeModes::new()
    }
}

impl FakeModes {
    pub fn new() -> FakeModes {
        FakeModes {
            stage: Stage::new(ModeState {
                modes: PowerMode::ALL.into(),
                now: Some(PowerMode::Balanced),
            }),
            file: None,
        }
    }

    /// The computer of a virtual screen. A test finds the mode in the file `power-mode`, beside [`laptop`](super::FakePower::pretend).
    pub fn pretend() -> FakeModes {
        FakeModes {
            file: super::pretended::folder().map(|folder| folder.join("power-mode")),
            ..FakeModes::new()
        }
    }

    /// What it was asked, such as `Power saver`, and how it answers.
    pub fn script(&self) -> &Script {
        &self.stage.script
    }
}

#[async_trait::async_trait]
impl Modes for FakeModes {
    fn state(&self) -> watch::Receiver<ModeState> {
        self.stage.state.subscribe()
    }

    async fn choose(&self, mode: PowerMode) -> Result<()> {
        self.stage.turn(mode.title().into()).await?;
        if !self.stage.state.borrow().modes.contains(&mode) {
            return Err(missing(mode));
        }
        self.stage.change(|state| state.now = Some(mode));
        if let Some(file) = &self.file
            && let Err(e) = std::fs::write(file, mode.name())
        {
            tracing::warn!("{} can't be written: {e}", file.display());
        }
        Ok(())
    }
}
