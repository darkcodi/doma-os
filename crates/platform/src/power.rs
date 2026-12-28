//! The batteries, and whether the computer is plugged in.
//!
//! [`UPower`] is the real thing, [`FakePower`] the one for tests and virtual screens. What the session manager does with power,
//! such as a mode that somebody has chosen for now, is in [`control`], and the modes that the computer has, in [`modes`].

use crate::client::{Client, PATIENCE, shows};
use crate::error::{Error, Result};
use crate::fake::{Script, Stage};
use crate::follow::{Following, Listed, Listener, Plan, Source};
use crate::mirror::{Mirror, Object};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

mod control;
mod modes;
mod pretended;

pub use control::{FakePowerControl, PowerControl, SessionPower};
pub use modes::{FakeModes, ModeState, Modes, PowerProfiles};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerState {
    /// False while UPower isn't running. Nothing else is known then.
    pub available: bool,
    /// The computer has mains power, even if a battery or a UPS is there too.
    pub plugged_in: bool,
    /// All batteries of the computer taken together. `None` if it has none.
    pub battery: Option<Battery>,
    /// An external power supply for outages. The session still needs its warnings.
    pub ups: Option<Battery>,
    /// Each battery by itself, in the order of the computer. Those of a mouse or of headphones aren't among them.
    pub batteries: Vec<OneBattery>,
    /// Charging can stop before they are full, to spare them. `None` if this computer can't do that.
    pub charge_limit: Option<ChargeLimit>,
    /// The computer has a lid that can be closed.
    pub has_lid: bool,
}

impl PowerState {
    /// UPower reports a loss of mains power for a UPS, too. The laptop can still be plugged into it.
    pub fn on_ups(&self) -> bool {
        !self.plugged_in
            && self.ups.is_some()
            && self
                .battery
                .is_none_or(|battery| battery.charge != Charge::Discharging)
    }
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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
    /// It is nearly empty.
    Critical,
    /// UPower turns the computer off in a few seconds.
    Empty,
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
const DEVICES: &str = "/org/freedesktop/UPower/devices";

/// UPower, on the system bus.
#[derive(Debug)]
pub struct UPower {
    client: Client,
    state: watch::Receiver<PowerState>,
    following: Following,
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
            source: Source::Listed(Listed {
                manager: (ROOT, MANAGER),
                method: "EnumerateDevices",
                changed: &["DeviceAdded", "DeviceRemoved"],
                more: (SUMMARY, DEVICE),
                below: DEVICES,
            }),
            interfaces: &[MANAGER, DEVICE],
            details: None,
        };
        let following = Following::start(system_bus, plan, News(tell));
        following.known(patience).await;
        UPower {
            client: Client {
                connection: system_bus.clone(),
                service: SERVICE,
                name: "UPower",
                what: "The battery",
                patience,
            },
            state,
            following,
        }
    }
}

#[async_trait::async_trait]
impl Power for UPower {
    fn state(&self) -> watch::Receiver<PowerState> {
        self.state.clone()
    }

    async fn limit_charging(&self, on: bool) -> Result<()> {
        let able: Vec<String> = batteries(&self.following.mirror())
            .filter(|battery| battery.flag(DEVICE, "ChargeThresholdSupported"))
            .map(|battery| battery.path.to_owned())
            .collect();
        if able.is_empty() {
            return Err(not_here("Charging less than fully"));
        }
        let doing = match on {
            true => "stop charging early",
            false => "charge fully",
        };
        // Each one, also if another one refuses.
        let mut result = Ok(());
        for path in &able {
            let method = "EnableChargeThreshold";
            let asked = self.client.ask::<_, ()>(path, DEVICE, method, &on, doing);
            result = result.and(asked.await);
        }
        result?;
        shows(&self.state, self.client.patience, |state| {
            state.charge_limit.is_some_and(|limit| limit.on == on)
        })
        .await;
        Ok(())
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
    // UPower uses the same summary for a laptop battery and for a UPS.
    let summary = mirror.object(SUMMARY);
    let (battery, ups) = match summary.number(DEVICE, "Type") {
        Some(2) => (battery(summary), supplies(mirror, 3).find_map(battery)),
        Some(3) => {
            // A full pack can be waiting while a second one powers the laptop.
            let laptop = batteries(mirror)
                .filter_map(battery)
                .max_by_key(|pack| pack.charge == Charge::Discharging);
            (laptop, battery(summary))
        }
        _ => (None, supplies(mirror, 3).find_map(battery)),
    };
    PowerState {
        available: true,
        plugged_in: !mirror.object(ROOT).flag(MANAGER, "OnBattery"),
        battery,
        ups,
        batteries: each(mirror),
        charge_limit: charge_limit(mirror),
        has_lid: mirror.object(ROOT).flag(MANAGER, "LidIsPresent"),
    }
}

/// Those that the computer runs from.
fn batteries(mirror: &Mirror) -> impl Iterator<Item = Object<'_>> {
    supplies(mirror, 2)
}

fn supplies(mirror: &Mirror, kind: u64) -> impl Iterator<Item = Object<'_>> {
    mirror.with(DEVICE).filter(move |device| {
        device.path != SUMMARY
            && device.number(DEVICE, "Type") == Some(kind)
            && device.flag(DEVICE, "PowerSupply")
            && device.flag(DEVICE, "IsPresent")
    })
}

fn each(mirror: &Mirror) -> Vec<OneBattery> {
    let on_battery = mirror.object(ROOT).flag(MANAGER, "OnBattery");
    batteries(mirror)
        .filter_map(|battery| {
            let percent = battery.real(DEVICE, "Percentage")?;
            let percent = percent.round().clamp(0.0, 100.0) as u8;
            // With a limit, UPower says where charging starts again. Above that, a battery has all that it gets.
            let limited = battery.flag(DEVICE, "ChargeThresholdEnabled");
            let starts = battery.number(DEVICE, "ChargeStartThreshold");
            let enough = starts.filter(|starts| limited && *starts <= 100);
            let turn = match battery.number(DEVICE, "State") {
                Some(1) => Turn::Charging,
                Some(2) => Turn::InUse,
                Some(3) => Turn::Empty,
                Some(4) => Turn::Charged,
                _ if percent == 0 => Turn::Empty,
                _ if on_battery => Turn::Waiting,
                _ if u64::from(percent) >= enough.unwrap_or(95) => Turn::Charged,
                _ => Turn::Waiting,
            };
            let health = battery.real(DEVICE, "Capacity").filter(|now| *now > 0.0);
            Some(OneBattery {
                id: battery.text(DEVICE, "NativePath")?.to_owned(),
                percent,
                turn,
                // Some hold a little more than they promised.
                health: health.map(|now| now.round().clamp(1.0, 100.0) as u8),
            })
        })
        .collect()
}

/// Several batteries have one switch, and it is on if it is for each of them.
fn charge_limit(mirror: &Mirror) -> Option<ChargeLimit> {
    let able = || batteries(mirror).filter(|one| one.flag(DEVICE, "ChargeThresholdSupported"));
    let stops_at = able()
        .filter_map(|one| one.number(DEVICE, "ChargeEndThreshold"))
        // Anything else is how UPower says that the computer decides itself.
        .filter(|end| (1..=100).contains(end))
        .max();
    able().next().is_some().then(|| ChargeLimit {
        on: able().all(|one| one.flag(DEVICE, "ChargeThresholdEnabled")),
        stops_at: stops_at.map_or(80, |end| end as u8),
    })
}

fn battery(summary: Object<'_>) -> Option<Battery> {
    if !summary.flag(DEVICE, "IsPresent") {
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
            Some(4) => Level::Critical,
            Some(5) => Level::Empty,
            _ => Level::Fine,
        },
    })
}

/// How long a battery lasts, for people: `25 minutes`, `1 hour`, `3:10 hours`.
pub fn lasting(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 1) => "1 minute".into(),
        (0, minutes) => format!("{minutes} minutes"),
        (1, 0) => "1 hour".into(),
        (hours, 0) => format!("{hours} hours"),
        (hours, minutes) => format!("{hours}:{minutes:02} hours"),
    }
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

fn desktop() -> PowerState {
    PowerState {
        available: true,
        plugged_in: true,
        ..PowerState::default()
    }
}

/// A computer that is plugged in and has no battery, until somebody says otherwise. [`FakePower::laptop`] is one with two.
#[derive(Debug)]
pub struct FakePower {
    stage: Arc<Stage<PowerState>>,
    /// See [`FakePower::following`].
    file: Option<PathBuf>,
}

impl Default for FakePower {
    fn default() -> FakePower {
        FakePower::new()
    }
}

impl FakePower {
    pub fn new() -> FakePower {
        FakePower {
            stage: Arc::new(Stage::new(desktop())),
            file: None,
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
            ups: None,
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
        if let Some(file) = &self.file {
            pretended::limit_charging(file, on)
                .map_err(|e| Error::Failed(format!("The stand-in for the battery: {e}.")))?;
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
