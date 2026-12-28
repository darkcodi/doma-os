//! The batteries, and whether the computer is plugged in.
//!
//! [`UPower`] is the real thing, [`FakePower`] the one for tests and virtual screens. What the session manager does with power,
//! such as **Save power now**, is in [`control`].

use crate::client::PATIENCE;
use crate::error::{Error, Result};
use crate::fake::{Script, Stage};
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::{Mirror, Object};
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

mod control;

pub use control::{FakePowerControl, PowerControl, SessionPower};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerState {
    /// False while UPower isn't running. Nothing else is known then.
    pub available: bool,
    /// The computer runs from a socket in the wall. True for every computer without a battery.
    pub plugged_in: bool,
    /// All batteries of the computer taken together. `None` if it has none.
    pub battery: Option<Battery>,
    /// Each battery by itself, in the order of the computer. Those of a mouse or of headphones aren't among them.
    pub batteries: Vec<OneBattery>,
    /// Charging can stop before they are full, to spare them. `None` if this computer can't do that.
    pub charge_limit: Option<ChargeLimit>,
    /// The computer has a lid that can be closed.
    pub has_lid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charge: Charge,
    /// Until it is empty, or full while it charges. It is an estimate, and has fewer steps the longer the time is.
    pub minutes: Option<u32>,
    pub level: Level,
}

/// One of several batteries, or the only one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneBattery {
    /// As the kernel calls it, such as `BAT0`. People read *Battery 1*, by its place in the list.
    pub id: String,
    pub percent: u8,
    pub turn: Turn,
    /// How much it still holds of what it held when it was new, in percent. `None` if it doesn't say.
    pub health: Option<u8>,
}

/// What a battery does while the others do something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// The computer runs from it.
    InUse,
    /// Its turn comes when another one is empty, or full while they charge.
    Waiting,
    Charging,
    /// As full as it gets, also if that is 80%.
    Charged,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChargeLimit {
    pub on: bool,
    /// Where charging stops while it is on, in percent. Most of the time 80, but the computer or another system may have
    /// set something else.
    pub stops_at: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charge {
    Charging,
    Discharging,
    Full,
    /// Neither, for example because charging stops at 80% to spare the battery.
    Holding,
}

/// How urgent it is, by the limits that are set for this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    #[default]
    Fine,
    Low,
    /// The computer goes to sleep or shuts down soon.
    Critical,
}

/// The batteries.
#[async_trait::async_trait]
pub trait Power: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<PowerState>;

    /// Whether charging stops at [`ChargeLimit::stops_at`], for all batteries. Only the session manager calls this, because it
    /// knows the profile and whether somebody wants them full this once.
    async fn limit_charging(&self, on: bool) -> Result<()>;
}

/// Something that no computer can do with this version.
fn not_here(what: &str) -> Error {
    Error::Unavailable(format!("{what} isn't supported here."))
}

const SERVICE: &str = "org.freedesktop.UPower";
const ROOT: &str = "/org/freedesktop/UPower";
const MANAGER: &str = "org.freedesktop.UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
/// UPower's own summary of all batteries, for exactly this purpose.
const SUMMARY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

/// UPower, on the system bus.
#[derive(Debug)]
pub struct UPower {
    state: watch::Receiver<PowerState>,
    _following: Following,
}

impl UPower {
    /// Returns once the state is known, or after a few seconds if UPower is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> UPower {
        UPower::with_patience(system_bus, PATIENCE).await
    }

    /// As [`start`](UPower::start), with another deadline.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> UPower {
        let (tell, state) = watch::channel(PowerState::default());
        let plan = Plan {
            service: SERVICE,
            source: Source::Objects(vec![
                (ROOT.to_owned(), MANAGER),
                (SUMMARY.to_owned(), DEVICE),
            ]),
            interfaces: &[MANAGER, DEVICE],
            details: None,
        };
        let following = Following::start(system_bus, plan, News(tell));
        following.known(patience).await;
        UPower {
            state,
            _following: following,
        }
    }
}

#[async_trait::async_trait]
impl Power for UPower {
    fn state(&self) -> watch::Receiver<PowerState> {
        self.state.clone()
    }

    async fn limit_charging(&self, _on: bool) -> Result<()> {
        Err(not_here("Charging less than fully"))
    }
}

struct News(watch::Sender<PowerState>);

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

fn read(mirror: &Mirror) -> PowerState {
    PowerState {
        available: true,
        plugged_in: !mirror.object(ROOT).flag(MANAGER, "OnBattery"),
        battery: battery(mirror.object(SUMMARY)),
        // Nobody asks UPower for these yet.
        batteries: Vec::new(),
        charge_limit: None,
        has_lid: false,
    }
}

fn battery(summary: Object<'_>) -> Option<Battery> {
    // 2: a battery, 3: one that stands beside the computer, for power cuts
    if !summary.flag(DEVICE, "IsPresent") || !matches!(summary.number(DEVICE, "Type"), Some(2 | 3))
    {
        return None;
    }
    let percent = summary.real(DEVICE, "Percentage")?;
    let charge = match summary.number(DEVICE, "State") {
        Some(1) => Charge::Charging,
        Some(2 | 3 | 6) => Charge::Discharging,
        Some(4) => Charge::Full,
        _ => Charge::Holding,
    };
    let seconds = match charge {
        Charge::Charging => summary.number(DEVICE, "TimeToFull"),
        Charge::Discharging => summary.number(DEVICE, "TimeToEmpty"),
        _ => None,
    };
    Some(Battery {
        percent: percent.round().clamp(0.0, 100.0) as u8,
        charge,
        minutes: seconds.and_then(minutes),
        level: match summary.number(DEVICE, "WarningLevel") {
            Some(3) => Level::Low,
            Some(4 | 5) => Level::Critical,
            _ => Level::Fine,
        },
    })
}

/// In steps, so that an estimate that wavers doesn't redraw the tray every half a minute.
fn minutes(seconds: u64) -> Option<u32> {
    let minutes = u32::try_from(seconds.div_ceil(60)).ok()?;
    let step = match minutes {
        // UPower has no estimate yet.
        0 => return None,
        1..20 => 1,
        20..60 => 5,
        _ => 10,
    };
    Some((minutes + step / 2) / step * step)
}

/// A computer that is plugged in and has no battery, until somebody says otherwise. [`FakePower::laptop`] is one with two.
#[derive(Debug)]
pub struct FakePower {
    stage: Stage<PowerState>,
}

impl Default for FakePower {
    fn default() -> FakePower {
        FakePower::new()
    }
}

impl FakePower {
    pub fn new() -> FakePower {
        FakePower {
            stage: Stage::new(PowerState {
                available: true,
                plugged_in: true,
                ..PowerState::default()
            }),
        }
    }

    /// The laptop in the approved pictures: two batteries, not plugged in, 62% and 3:10 hours left, and it can stop at 80%.
    pub fn laptop() -> FakePower {
        let power = FakePower::new();
        let one = |id: &str, percent, turn, health| OneBattery {
            id: id.into(),
            percent,
            turn,
            health: Some(health),
        };
        power.set(PowerState {
            available: true,
            plugged_in: false,
            battery: Some(Battery {
                percent: 62,
                charge: Charge::Discharging,
                minutes: Some(190),
                level: Level::Fine,
            }),
            batteries: vec![
                one("BAT0", 80, Turn::Waiting, 91),
                one("BAT1", 46, Turn::InUse, 74),
            ],
            charge_limit: Some(ChargeLimit {
                on: false,
                stops_at: 80,
            }),
            has_lid: true,
        });
        power
    }

    /// The computer of a virtual screen: [`laptop`](FakePower::laptop) if there is a file `laptop` in the folder `DOMA_STATE`
    /// when the program starts, and otherwise one without a battery. A fixture can bring the file along, in
    /// `home/.local/state/doma`.
    pub fn pretend() -> FakePower {
        let state = std::env::var_os("DOMA_STATE").map(std::path::PathBuf::from);
        match state.is_some_and(|state| state.join("laptop").exists()) {
            true => FakePower::laptop(),
            false => FakePower::new(),
        }
    }

    /// Everything at once.
    pub fn set(&self, now: PowerState) {
        self.stage.change(|state| *state = now);
    }

    /// Changes whatever a test needs.
    pub fn change(&self, change: impl FnOnce(&mut PowerState)) {
        self.stage.change(change);
    }

    /// What it was asked, such as `limit-charging:on`, and how it answers.
    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    pub fn battery(&self, battery: Option<Battery>) {
        self.stage.change(|state| state.battery = battery);
    }

    pub fn plug(&self, plugged_in: bool) {
        self.stage.change(|state| state.plugged_in = plugged_in);
    }

    /// The service stops.
    pub fn stop(&self) {
        self.stage.change(|state| *state = PowerState::default());
    }
}

#[async_trait::async_trait]
impl Power for FakePower {
    fn state(&self) -> watch::Receiver<PowerState> {
        self.stage.state.subscribe()
    }

    async fn limit_charging(&self, on: bool) -> Result<()> {
        let word = if on { "on" } else { "off" };
        self.stage.turn(format!("limit-charging:{word}")).await?;
        if self.stage.state.borrow().charge_limit.is_none() {
            return Err(not_here("Charging less than fully"));
        }
        self.stage.change(|state| {
            if let Some(limit) = &mut state.charge_limit {
                limit.on = on;
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_estimate_has_fewer_steps_the_longer_it_is() {
        for (seconds, shown) in [
            (0, None),
            (1, Some(1)),
            (600, Some(10)),
            (1500, Some(25)),
            (1560, Some(25)),
            (7000, Some(120)),
            (7300, Some(120)),
        ] {
            assert_eq!(minutes(seconds), shown, "{seconds}");
        }
    }
}
