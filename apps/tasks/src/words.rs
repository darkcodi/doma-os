//! What Task Manager says.

use crate::app::Whom;
use doma_processes::{Process, me};
use doma_screens::protocol::Window;

/// Whose process it is, and so what it means to end it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An app, or something that the owner has started.
    Own,
    /// A part of Doma that is always there.
    Doma,
    System,
}

/// The parts of Doma that aren't apps, and what happens without each.
const PARTS: [(&str, &str); 10] = [
    (
        "doma-session-manager",
        "Your whole session hangs on it. You will be signed out, and what isn't saved is lost.",
    ),
    (
        "doma-compositor",
        "It draws all windows. The screen goes dark for a moment, and Doma starts it again. Your apps stay open.",
    ),
    (
        "doma-app-proxy",
        "Apps such as Firefox are connected through it. They will all close, and what isn't saved there is lost.",
    ),
    (
        "doma-profile-service",
        "It reads and writes your setup. Doma starts it again as soon as somebody needs it.",
    ),
    ("doma-taskbar", AGAIN),
    ("doma-search", AGAIN),
    ("doma-notifications", AGAIN),
    ("doma-confirm", AGAIN),
    (
        "doma-portal",
        "Apps ask it for file dialogs and for sharing the screen. It starts again when one does.",
    ),
    (
        "doma-lock",
        "The screen stays locked, and Doma starts it again at once.",
    ),
];
const AGAIN: &str =
    "This part of the desktop goes away for a moment, and Doma starts it again at once.";

/// Programs of the system that run as the owner, and what happens without each.
const HELPERS: [(&str, &str); 6] = [
    (
        "systemd",
        "Apps and services hang on it. Most of them will close, and what isn't saved is lost.",
    ),
    ("dbus-daemon", TALK),
    ("dbus-broker", TALK),
    ("dbus-broker-launch", TALK),
    ("pipewire", SOUND),
    ("wireplumber", SOUND),
];
const TALK: &str = "Programs talk to each other through it. Most of them will close, and what isn't saved is lost.";
const SOUND: &str = "There is no sound until it has started again. That usually takes a second, and some apps need to be opened again.";

fn known(list: &[(&str, &'static str)], name: &str) -> Option<&'static str> {
    list.iter()
        .find(|(known, _)| *known == name)
        .map(|(_, words)| *words)
}

pub fn kind(process: &Process) -> Kind {
    if known(&PARTS, &process.name).is_some() {
        Kind::Doma
    } else if process.user != me() || known(&HELPERS, &process.name).is_some() {
        Kind::System
    } else {
        Kind::Own
    }
}

/// A question before something ends: what is asked, and what will happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub asks: String,
    pub more: String,
    /// `Return` says yes. Not where that would hurt more than one program.
    pub default: bool,
}

/// Before a process ends, with everything that it has started if `count` is more than 1.
pub fn process(process: &Process, count: usize) -> Question {
    let name = &process.name;
    let more = match kind(process) {
        _ if process.pid == 1 => "Everything else hangs on this one, so Linux doesn't let anybody end it. Restart the computer instead.",
        Kind::Doma => known(&PARTS, name).unwrap_or(AGAIN),
        Kind::System => known(&HELPERS, name).unwrap_or(
            "It belongs to the system. Other programs may need it, and some of it only comes back with a restart.",
        ),
        Kind::Own => "It has three seconds to save something. What isn't saved then is lost.",
    };
    let asks = match (kind(process), count) {
        (Kind::Doma, _) => format!("“{name}” is a part of Doma. End it?"),
        (Kind::System, _) => format!("“{name}” belongs to the system. End it?"),
        (_, 0 | 1) => format!("End “{name}”?"),
        (_, count) => format!("End “{name}” and {}?", others(count - 1)),
    };
    Question {
        asks,
        more: more.into(),
        default: kind(process) == Kind::Own,
    }
}

fn others(count: usize) -> String {
    match count {
        1 => "the process that it has started".into(),
        count => format!("the {count} processes that it has started"),
    }
}

/// Before an app ends that doesn't answer. The taskbar asks the same when somebody closes such a window.
pub fn silent(app: &str) -> Question {
    Question {
        asks: format!("{app} isn't responding. End it now?"),
        more: "What isn't saved there is lost. If you wait, it may still come back.".into(),
        default: true,
    }
}

/// Before the app behind a window ends that was asked to close, and hasn't.
pub fn still_open(app: &str) -> Question {
    Question {
        asks: format!("{app} hasn't closed yet. End it now?"),
        more: "It may still be saving something. What isn't saved is lost if you end it.".into(),
        default: true,
    }
}

/// The title of a window, or the name of its app if it has none.
pub fn title(window: &Window, app: &str) -> String {
    match window.title.trim() {
        "" => app.to_owned(),
        title => title.to_owned(),
    }
}

/// `1,093`.
pub fn number(number: u64) -> String {
    let digits = number.to_string();
    let mut words = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    words
}

/// `412 MB`, as all processes have it, so that a column can be read from top to bottom.
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", number(bytes.div_ceil(1 << 20)))
}

/// `Four`, as long as there are only a few.
pub fn few(count: usize) -> String {
    const FEW: [&str; 7] = ["None", "One", "Two", "Three", "Four", "Five", "Six"];
    let word = FEW.get(count);
    word.map_or_else(|| count.to_string(), |word| word.to_string())
}

/// `4.4 GB`.
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

/// `0:04:41`, the time that a process had of the processors.
pub fn time(ticks: u64) -> String {
    let seconds = (ticks as f64 / doma_processes::TICKS) as u64;
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// `for 34 minutes`, from the seconds since a process started.
pub fn age(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => return "for less than a minute".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("for {count} {unit}{}", if count == 1 { "" } else { "s" })
}

impl From<&Process> for Whom {
    fn from(process: &Process) -> Whom {
        Whom {
            key: process.key(),
            name: process.name.to_string(),
            user: process.user,
            is_doma_app: process.name.starts_with("doma-") && kind(process) == Kind::Own,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_people_write_them() {
        assert_eq!(
            [0, 999, 1093, 1_234_567].map(number),
            ["0", "999", "1,093", "1,234,567"]
        );
        assert_eq!(
            [0, 1, 412 << 20, 1295 << 20].map(megabytes),
            ["0 MB", "1 MB", "412 MB", "1,295 MB"]
        );
        assert_eq!(gigabytes(7_885 << 20), "7.7 GB");
        assert_eq!(
            [99, 28_100, 400_000].map(time),
            ["0:00:00", "0:04:41", "1:06:40"]
        );
        assert_eq!(
            [59, 60, 7200, 90_000].map(age),
            [
                "for less than a minute",
                "for 1 minute",
                "for 2 hours",
                "for 1 day"
            ]
        );
    }
}
