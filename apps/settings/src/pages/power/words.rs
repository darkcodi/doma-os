//! What Power Options says, in the state that everything is in.

use super::{Alarm, Power};
use crate::desk::Desk;
use crate::words::large;
use doma_platform::power::{Charge, OneBattery, Turn, lasting};
use doma_profile::{Minutes, PowerAction};

/// What an alarm does: in short on its tab, and in sentences in its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarmed {
    pub message: String,
    pub then: String,
    /// What there is to see.
    pub shows: String,
    /// What the computer does after that.
    pub does: String,
}

/// A battery by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneShown {
    pub name: String,
    pub icon: &'static str,
    /// `46%, in use`.
    pub level: String,
    /// `Still holds 74%`, if it says so.
    pub holds: Option<String>,
}

impl Power {
    /// `15 minutes`, `1 hour` or `Never`.
    pub fn time_words(time: Minutes) -> String {
        match time {
            Minutes::After(minutes) => lasting(minutes),
            Minutes::Never => "Never".into(),
        }
    }

    pub fn alarmed(&self, alarm: Alarm, desk: &Desk) -> Alarmed {
        let on = self.level(alarm, desk).is_some_and(|(on, _)| on);
        let action = self.action(alarm, desk).unwrap_or(PowerAction::Nothing);
        if !on {
            return Alarmed {
                message: "Message: none".into(),
                then: "Then: nothing".into(),
                shows: String::new(),
                does: String::new(),
            };
        }
        let acts = action != PowerAction::Nothing;
        let (message, shows) = match (alarm, acts) {
            (Alarm::Low, false) => (
                "a balloon above the tray",
                "A balloon above the tray says that the battery is low. It comes once, and again only after this computer was plugged in.",
            ),
            (_, true) => (
                "a question in front of everything",
                "A question stands in front of everything and counts the seconds. It goes away by itself when you plug this computer in.",
            ),
            (Alarm::NearlyEmpty, false) => (
                "a warning in front of everything",
                "A warning stands in front of everything. It goes away by itself when you plug this computer in.",
            ),
        };
        let (then, does) = match action {
            PowerAction::Sleep => (
                "sleep, one minute later",
                "This computer sleeps after one minute, unless you choose Stay on. What is open stays open, but only for some hours.",
            ),
            PowerAction::ShutDown => (
                "shut down, one minute later",
                "This computer shuts down after one minute, unless you choose Stay on. What isn't saved is lost.",
            ),
            _ if alarm == Alarm::Low => ("nothing", "Nothing else happens."),
            _ => (
                "nothing",
                "Nothing else happens. When the battery is empty, this computer turns itself off, and what isn't saved is lost.",
            ),
        };
        Alarmed {
            message: format!("Message: {message}"),
            then: format!("Then: {then}"),
            shows: shows.into(),
            does: does.into(),
        }
    }

    pub fn source(&self) -> &'static str {
        match (self.state.plugged_in, self.state.on_ups()) {
            (true, _) => "Plugged in",
            (_, true) => "UPS",
            _ => "Battery",
        }
    }

    /// The words before [`Power::left`].
    pub fn left_in(&self) -> &'static str {
        match self.state.batteries.len() {
            0 | 1 => "Left in the battery:",
            2 => "Left in both batteries:",
            _ => "Left in all batteries:",
        }
    }

    /// `62%, 3:10 hours`.
    pub fn left(&self) -> Option<String> {
        let battery = self.battery()?;
        let percent = format!("{}%", battery.percent);
        Some(match (battery.charge, battery.minutes) {
            (Charge::Discharging, Some(minutes)) => format!("{percent}, {}", lasting(minutes)),
            (Charge::Charging, Some(minutes)) => {
                format!("{percent}, charged in {}", lasting(minutes))
            }
            (Charge::Charging, None) => format!("{percent}, charging"),
            _ => percent,
        })
    }

    /// From 0 to 1.
    pub fn part_left(&self) -> f64 {
        let percent = self.battery().map_or(0, |battery| battery.percent);
        f64::from(percent) / 100.0
    }

    /// How much the only battery still holds.
    pub fn holds(&self) -> Option<String> {
        match self.state.batteries.as_slice() {
            [one] => Some(format!("{}% of what it held when it was new", one.health?)),
            _ => None,
        }
    }

    /// Each battery, if there are several.
    pub fn batteries(&self) -> Vec<OneShown> {
        match self.state.batteries.as_slice() {
            [] | [_] => Vec::new(),
            all => (1..).zip(all).map(|(n, one)| self.one(n, one)).collect(),
        }
    }

    fn one(&self, number: usize, battery: &OneBattery) -> OneShown {
        let does = match battery.turn {
            Turn::InUse => "in use",
            Turn::Waiting if self.state.plugged_in => "not charging yet",
            Turn::Waiting => "not in use yet",
            Turn::Charging => "charging",
            Turn::Charged => "charged",
            Turn::Empty => "empty",
        };
        OneShown {
            name: format!("Battery {number}"),
            icon: match battery.percent {
                0..=10 => "battery-empty",
                _ => "battery",
            },
            level: format!("{}%, {does}", battery.percent),
            holds: battery
                .health
                .map(|health| format!("Still holds {health}%")),
        }
    }

    /// If the lid does something else on battery, which only the command can set.
    pub fn lid_differs(plugged_in: PowerAction, on_battery: PowerAction) -> String {
        let small = on_battery.title().to_lowercase();
        format!("{}, and on battery: {small}", large(plugged_in.title()))
    }
}
