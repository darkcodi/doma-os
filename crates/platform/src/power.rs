//! The battery, and whether the computer is plugged in.
//!
//! [`UPower`] is the real thing, [`FakePower`] the one for tests and virtual screens.

use crate::client::PATIENCE;
use crate::fake::Stage;
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::{Mirror, Object};
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerState {
    /// False while UPower isn't running. Nothing else is known then.
    pub available: bool,
    /// The computer runs from a socket in the wall. True for every computer without a battery.
    pub plugged_in: bool,
    /// All batteries of the computer taken together. `None` if it has none.
    pub battery: Option<Battery>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charge: Charge,
    /// Until it is empty, or full while it charges. It is an estimate, and has fewer steps the longer the time is.
    pub minutes: Option<u32>,
    pub level: Level,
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

/// The battery. There is nothing to ask for, only something to look at.
pub trait Power: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<PowerState>;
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

impl Power for UPower {
    fn state(&self) -> watch::Receiver<PowerState> {
        self.state.clone()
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

/// A computer that is plugged in and has no battery.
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
                battery: None,
            }),
        }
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

impl Power for FakePower {
    fn state(&self) -> watch::Receiver<PowerState> {
        self.stage.state.subscribe()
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
