//! What there is to say about the battery: in the tray, in its panel, in the balloon when it is low, and in the message when it is
//! nearly empty. When it is low is for the session manager to decide.

use super::{Act, Button, How, Question, uncapital};
use crate::model::tray::Wish;
use doma_bus::types::{BatteryLevel, BatteryWarning};
use doma_platform::power::{Turn, lasting};
use doma_profile::PowerAction;

/// From here on, its sign is red, whatever the profile says about warnings.
const LOW: u8 = 10;

/// All batteries of the computer taken together, and each by itself.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Battery {
    pub percent: u8,
    pub plugged_in: bool,
    pub charging: bool,
    /// Until it is empty, or charged while it charges.
    pub minutes: Option<u32>,
    /// How full each one is, and what it does. In the order of the computer.
    pub each: Vec<(u8, Turn)>,
    /// Where charging stops, if it does so before they are full.
    pub stops_at: Option<u8>,
}

impl Battery {
    /// UPower says such things for a moment after a plug was moved.
    fn minutes(&self) -> Option<u32> {
        self.minutes.filter(|minutes| (1..6000).contains(minutes))
    }

    /// `82%`, and how long that lasts.
    pub fn words(&self) -> (String, Option<String>) {
        let more = match (self.charging, self.plugged_in, self.minutes()) {
            (_, true, _) if self.percent >= 100 => Some("Charged".into()),
            (true, _, Some(minutes)) => Some(format!("Charged in {}", lasting(minutes))),
            (true, _, None) => Some("Charging".into()),
            (false, true, _) => Some("Plugged in".into()),
            (false, false, Some(minutes)) => Some(format!("{} left", lasting(minutes))),
            (false, false, None) => None,
        };
        (format!("{}%", self.percent.min(100)), more)
    }

    /// The sign in the tray.
    pub fn icon(&self) -> &'static str {
        match self.percent {
            _ if self.charging => "tray-battery-charging",
            // Charging has stopped: a plug, without a flash.
            _ if self.plugged_in => "power",
            0..=LOW => "tray-battery-empty",
            11..=25 => "tray-battery-low",
            26..=60 => "tray-battery-half",
            61..=90 => "tray-battery-high",
            _ => "tray-battery",
        }
    }

    /// The first line of its panel, `62%, 3:10 hours left`.
    pub fn title(&self) -> String {
        let (percent, more) = self.words();
        match more.filter(|_| self.minutes().is_some() && (self.charging || !self.plugged_in)) {
            Some(more) => format!("{percent}, {}", uncapital(&more)),
            None => percent,
        }
    }

    /// The line below it. `warned`: the session manager has something to say about it.
    pub fn runs(&self, warned: bool) -> String {
        match (self.plugged_in, self.charging, self.stops_at) {
            (false, ..) if warned || self.percent <= LOW => {
                "Running on battery. Plug in soon.".into()
            }
            (false, ..) => "Running on battery".into(),
            (true, true, _) => "Plugged in, charging".into(),
            (true, false, _) if self.percent >= 100 => "Plugged in, charged".into(),
            (true, false, Some(stops_at)) => format!("Plugged in. Charging stops at {stops_at}%."),
            (true, false, None) => "Plugged in, not charging".into(),
        }
    }

    /// The large picture beside these lines.
    pub fn picture(&self) -> &'static str {
        match self.percent {
            0..=LOW => "battery-empty",
            _ => "battery",
        }
    }
}

/// What one of several batteries does.
pub fn does(turn: Turn) -> &'static str {
    match turn {
        Turn::InUse => "in use",
        Turn::Waiting => "waiting",
        Turn::Charging => "charging",
        Turn::Charged => "charged",
        Turn::Empty => "empty",
    }
}

/// Whether a warning is no more than a balloon.
pub fn is_balloon(warning: &BatteryWarning) -> bool {
    warning.level == BatteryLevel::Low && warning.then == PowerAction::Nothing
}

/// The title and the words of the balloon.
/// `percent`: what the session manager has seen, if it says so. The warning can be here before the battery's own news, and then the
/// minutes aren't those of now.
pub fn balloon(battery: &Battery, percent: Option<u8>) -> (String, String) {
    let percent = percent.unwrap_or(battery.percent);
    let minutes = battery.minutes().filter(|_| percent == battery.percent);
    let left = minutes.map_or_else(String::new, |minutes| {
        let are = if matches!(minutes, 1 | 60) {
            "is"
        } else {
            "are"
        };
        format!("About {} {are} left. ", lasting(minutes))
    });
    (
        format!("The battery is low: {percent}%"),
        format!("{left}Plug this computer in soon."),
    )
}

/// The message in front of everything. `seconds` is what is left of the time to answer.
pub fn message(
    warning: &BatteryWarning,
    seconds: Option<u32>,
    battery: Option<&Battery>,
) -> Question {
    let level = match warning.level {
        BatteryLevel::Low => "low",
        BatteryLevel::NearlyEmpty => "nearly empty",
        BatteryLevel::Empty => "empty",
    };
    // How long it would still last doesn't matter any more once it is empty.
    let is_empty = warning.level == BatteryLevel::Empty;
    let lasts = |battery: &Battery| battery.minutes().filter(|_| !is_empty);
    let source = if warning.ups { "UPS" } else { "battery" };
    let left = if warning.ups {
        warning.percent.map(|percent| (percent, None))
    } else {
        battery.map(|battery| (battery.percent, lasts(battery)))
    };
    let text = match left {
        Some((percent, Some(minutes))) => {
            let left = lasting(minutes);
            format!("The {source} is {level}: {percent}%, about {left}.")
        }
        Some((percent, None)) => format!("The {source} is {level}: {percent}%."),
        None => format!("The {source} is {level}."),
    };
    let when = match seconds {
        Some(0) | None => "now".into(),
        Some(1) => "in 1 second".into(),
        Some(seconds) => format!("in {seconds} seconds"),
    };
    let button = |id, text: &str, act, default| Button {
        id,
        text: text.into(),
        act,
        default,
    };
    let stay = |default| {
        let act = Act::Wish(Wish::StayOn);
        button("battery.stay-on", "Stay on", act, default)
    };
    let (more, buttons) = match warning.then {
        // Nobody can stop it now, except with a plug.
        _ if is_empty => (
            "Plug this computer in now, or it turns itself off in a few seconds. What isn't saved is lost."
                .into(),
            vec![button("battery.ok", "OK", Act::Wish(Wish::StayOn), true)],
        ),
        PowerAction::Sleep => (
            format!(
                "Plug this computer in, or it goes to sleep {when}. What is open stays open, but only for some hours."
            ),
            vec![
                button("battery.sleep-now", "Sleep now", Act::Sleep, true),
                stay(false),
            ],
        ),
        PowerAction::ShutDown => (
            format!(
                "Plug this computer in, or it shuts down {when}. What isn't saved is lost."
            ),
            vec![
                button(
                    "battery.shut-down-now",
                    "Shut down now",
                    Act::LeaveAnyway(How::ShutDown),
                    false,
                ),
                // Whoever is typing and hits Return loses nothing.
                stay(true),
            ],
        ),
        _ => (
            "Plug this computer in soon. When the battery is empty, it turns itself off, and what isn't saved is lost."
                .into(),
            vec![button("battery.ok", "OK", Act::Wish(Wish::StayOn), true)],
        ),
    };
    let more = if warning.ups {
        match warning.then {
            _ if is_empty => "Mains power is off. This computer turns itself off in a few seconds. What isn't saved is lost.".into(),
            PowerAction::Sleep => format!("Mains power is off. This computer goes to sleep {when}. Save your work now."),
            PowerAction::ShutDown => format!("Mains power is off. This computer shuts down {when}. What isn't saved is lost."),
            _ => "Mains power is off. Save your work before the UPS runs out.".into(),
        }
    } else {
        more
    };
    Question {
        icon: if warning.ups { "plug" } else { "battery-empty" },
        title: if warning.ups { "UPS" } else { "Battery" }.into(),
        text,
        more: vec![more],
        buttons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(percent: u8, charging: bool, minutes: Option<u32>) -> Battery {
        Battery {
            percent,
            plugged_in: charging,
            charging,
            minutes,
            ..Battery::default()
        }
    }

    #[test]
    fn says_how_long_the_battery_lasts() {
        let words = |percent, charging, minutes| {
            let (percent, more) = battery(percent, charging, minutes).words();
            more.map_or(percent.clone(), |more| format!("{percent} {more}"))
        };
        assert_eq!(words(82, false, Some(192)), "82% 3:12 hours left");
        assert_eq!(words(82, false, Some(120)), "82% 2 hours left");
        assert_eq!(words(9, false, Some(1)), "9% 1 minute left");
        assert_eq!(words(70, true, Some(40)), "70% Charged in 40 minutes");
        assert_eq!(words(70, true, None), "70% Charging");
        assert_eq!(words(100, true, Some(3)), "100% Charged");
        // Right after it was plugged out, nobody knows.
        assert_eq!(words(100, false, Some(0)), "100%");
        assert_eq!(words(50, false, Some(u32::MAX)), "50%");
    }

    #[test]
    fn the_panel_says_what_the_pictures_say() {
        let says = |battery: &Battery| (battery.title(), battery.runs(false), battery.icon());
        let shown = |title: &str, runs: &str, icon| (title.to_owned(), runs.to_owned(), icon);
        assert_eq!(
            says(&battery(62, false, Some(190))),
            shown(
                "62%, 3:10 hours left",
                "Running on battery",
                "tray-battery-high"
            )
        );
        assert_eq!(
            says(&battery(71, true, Some(20))),
            shown(
                "71%, charged in 20 minutes",
                "Plugged in, charging",
                "tray-battery-charging"
            )
        );
        let stopped = Battery {
            stops_at: Some(80),
            charging: false,
            ..battery(80, true, None)
        };
        assert_eq!(
            says(&stopped),
            shown("80%", "Plugged in. Charging stops at 80%.", "power")
        );
        let low = battery(7, false, Some(20));
        assert_eq!(
            says(&low),
            shown(
                "7%, 20 minutes left",
                "Running on battery. Plug in soon.",
                "tray-battery-empty"
            )
        );
        assert_eq!(low.picture(), "battery-empty");
        // Somebody wants to be warned earlier.
        assert_eq!(
            battery(30, false, None).runs(true),
            "Running on battery. Plug in soon."
        );
        let full = Battery {
            charging: false,
            ..battery(100, true, None)
        };
        assert_eq!(says(&full), shown("100%", "Plugged in, charged", "power"));
        let odd = Battery {
            percent: 55,
            ..full
        };
        assert_eq!(
            says(&odd),
            shown("55%", "Plugged in, not charging", "power")
        );
    }

    #[test]
    fn the_balloon_says_how_long_is_left_if_somebody_knows() {
        let says = |minutes| balloon(&battery(10, false, minutes), Some(10));
        let (title, words) = says(Some(25));
        assert_eq!(title, "The battery is low: 10%");
        assert_eq!(
            words,
            "About 25 minutes are left. Plug this computer in soon."
        );
        assert_eq!(
            says(Some(60)).1,
            "About 1 hour is left. Plug this computer in soon."
        );
        assert_eq!(says(None).1, "Plug this computer in soon.");
        // The warning was faster than what the battery says itself.
        let (title, text) = balloon(&battery(62, false, Some(190)), Some(48));
        assert_eq!(title, "The battery is low: 48%");
        assert_eq!(text, "Plug this computer in soon.");
    }

    #[test]
    fn the_message_says_what_happens_and_when() {
        let warning = |level, then| BatteryWarning {
            ups: false,
            level,
            then,
            seconds: Some(60),
            answered: false,
            percent: None,
        };
        let says = |warning: &BatteryWarning, seconds| {
            let question = message(warning, seconds, Some(&battery(5, false, Some(14))));
            let buttons = question.buttons.iter();
            let marked = |button: &Button| match button.default {
                true => format!("[{}]", button.text),
                false => button.text.clone(),
            };
            let buttons: Vec<String> = buttons.map(marked).collect();
            (question.text, question.more.concat(), buttons.join(" "))
        };
        let sleeps = warning(BatteryLevel::NearlyEmpty, PowerAction::Sleep);
        let (text, more, buttons) = says(&sleeps, Some(52));
        assert_eq!(text, "The battery is nearly empty: 5%, about 14 minutes.");
        assert_eq!(
            more,
            "Plug this computer in, or it goes to sleep in 52 seconds. What is open stays open, but only for some hours."
        );
        assert_eq!(buttons, "[Sleep now] Stay on");
        assert!(says(&sleeps, Some(1)).1.contains("in 1 second."));
        assert!(says(&sleeps, Some(0)).1.contains("goes to sleep now."));

        let off = warning(BatteryLevel::Low, PowerAction::ShutDown);
        let (text, more, buttons) = says(&off, Some(60));
        assert!(text.starts_with("The battery is low: 5%"));
        assert!(more.ends_with("in 60 seconds. What isn't saved is lost."));
        assert_eq!(buttons, "Shut down now [Stay on]");
        assert!(!is_balloon(&off));

        let empty = warning(BatteryLevel::Empty, PowerAction::ShutDown);
        let (text, more, buttons) = says(&empty, None);
        assert_eq!(text, "The battery is empty: 5%.");
        assert_eq!(
            more,
            "Plug this computer in now, or it turns itself off in a few seconds. What isn't saved is lost."
        );
        assert_eq!(buttons, "[OK]", "there is nothing to choose");

        let nothing = warning(BatteryLevel::NearlyEmpty, PowerAction::Nothing);
        assert_eq!(says(&nothing, None).2, "[OK]");
        assert!(!is_balloon(&nothing));
        assert!(is_balloon(&warning(
            BatteryLevel::Low,
            PowerAction::Nothing
        )));
        let unknown = message(&sleeps, Some(9), None);
        assert_eq!(unknown.text, "The battery is nearly empty.");
    }
}
