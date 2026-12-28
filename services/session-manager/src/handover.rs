#![doc = include_str!("../HANDOVER.md")]

use serde::{Deserialize, Serialize};

/// The version in `hello`. It goes up only for a change that the other side can't ignore.
pub const VERSION: u32 = 1;

/// A longer line isn't read, so that a broken program can't fill the memory.
pub const LONGEST_LINE: usize = 1024 * 1024;

/// The one line on `--ready-fd`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Ready {
    /// Why the program gives up, as one sentence for the owner. Without it, the program is ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// The display for older apps, such as `:1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x11: Option<String>,
    /// Only the app proxy: after `SIGUSR1` it takes no new apps, and ends once those that it has are closed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub retires: bool,
}

/// Lines from the session manager on `desktop.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum ToCompositor {
    /// The first line. `app` is `session`.
    Hello {
        version: u32,
        app: String,
        build: String,
    },
    /// Send the present state of these, then every change.
    Watch { what: Vec<String> },
    /// Replaces the list.
    SetShortcuts { list: Vec<Keys> },
    /// The places of the displays, as in the profile: a list of `doma_profile::Display`. Some may not be plugged in.
    SetDisplays {
        request: u64,
        displays: Vec<serde_json::Value>,
        /// `projection` of the hardware settings, as it is. Without it, the compositor keeps what it knows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projection: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    },
    /// Colors all displays as warm as this, in kelvin. Without `warmth`, they are as usual.
    NightLight {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warmth: Option<u32>,
    },
    /// Other keyboard layouts, written as in `--keyboard` and `--keyboard-variant`.
    SetKeyboard {
        layouts: String,
        variants: String,
        /// `keyboard` of the setup, as it is. The compositor takes what it knows of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keys: Option<serde_json::Value>,
    },
    /// Turns the touchpad on or off, or the other way round without `on`.
    Touchpad {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
    },
    /// How mice, touchpads and TrackPoints behave: `doma_profile::Pointing`.
    SetPointing {
        #[serde(flatten)]
        pointing: serde_json::Map<String, serde_json::Value>,
    },
    /// What happens when nobody has touched the computer for so many seconds. Without a number: never.
    Away {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        displays_off: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sleep: Option<u32>,
        /// The compositor locks after every sleep, in case that nobody got to it before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        after_sleep: bool,
    },
    /// What keeps the computer awake besides windows. `displays`: nothing of the above happens. `sleep`: all but that.
    KeepAwake { displays: bool, sleep: bool },
    /// The session ends: every display keeps the picture that it has.
    Stay,
    /// Cover every display now, without waiting for a lock screen.
    Lock { request: u64 },
    /// Show the picture of the lock screen now, without locking.
    Preview { request: u64 },
    /// The process that may lock and unlock.
    LockScreen { pid: u32 },
    /// Asks for an activation token for an app that is about to start.
    Token { request: u64, app: String },
    /// An answer to a question that this session manager doesn't know.
    Done {
        request: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// A line from a newer session manager.
    #[serde(other)]
    Unknown,
}

/// One keyboard shortcut. `keys` is written as in the profile, and `id` comes back when it is pressed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Keys {
    pub id: String,
    pub keys: String,
    /// The compositor locks at once when they are pressed, and tells afterwards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locks: bool,
    /// They also count behind the lock screen, which gets the power button otherwise and asks what to do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
}

/// Lines from the compositor on `desktop.sock`, as far as the session manager reads them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum FromCompositor {
    Lock {
        state: LockState,
    },
    Shortcut {
        id: String,
    },
    /// Nobody has touched the computer for so long that it may sleep.
    Sleep,
    /// The lock screen with this process hangs, and nobody can get in.
    LockScreenStuck {
        pid: u32,
    },
    /// How the touchpad is now.
    Touchpad {
        on: bool,
    },
    /// The lid of a laptop. Also says that this compositor watches it at all.
    Lid {
        closed: bool,
        /// It is closed, and no other display is plugged in.
        alone: bool,
    },
    /// Whether a window covers a whole display, such as a film.
    FullScreen {
        on: bool,
    },
    /// The session should end. Same values as `Leave` on the bus.
    Leave {
        how: String,
    },
    Done {
        request: u64,
        ok: bool,
        #[serde(default)]
        result: Option<serde_json::Value>,
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        message: Option<String>,
    },
    /// `welcome`, and lines from a newer compositor.
    #[serde(other)]
    Unknown,
}

/// What the compositor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LockState {
    /// Windows.
    Open,
    /// The picture that comes when nobody is there. The first touch opens the session again, without a password.
    Picture,
    /// A plain color, while the lock screen is on its way.
    Covered,
    /// The lock screen.
    Locked,
    /// A plain color, and no lock screen is running.
    Abandoned,
    /// A state that only a newer compositor knows. Whatever it is, it isn't `open`.
    #[serde(other)]
    Other,
}

impl LockState {
    /// Whether windows are out of sight.
    pub fn is_covered(self) -> bool {
        self != LockState::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_look_as_documented() {
        let line = |l: ToCompositor| serde_json::to_string(&l).unwrap();
        assert_eq!(
            line(ToCompositor::Lock { request: 3 }),
            r#"{"type":"lock","request":3}"#
        );
        assert_eq!(
            line(ToCompositor::LockScreen { pid: 4711 }),
            r#"{"type":"lock-screen","pid":4711}"#
        );
        assert_eq!(
            line(ToCompositor::SetShortcuts {
                list: vec![Keys {
                    id: "Super+B".into(),
                    keys: "Super+B".into(),
                    locks: false,
                    always: false,
                }]
            }),
            r#"{"type":"set-shortcuts","list":[{"id":"Super+B","keys":"Super+B"}]}"#
        );
        assert_eq!(
            line(ToCompositor::Watch {
                what: vec!["lock".into(), "shortcuts".into()]
            }),
            r#"{"type":"watch","what":["lock","shortcuts"]}"#
        );
    }

    /// Every example line on the page is one that this version reads.
    #[test]
    fn the_page_and_the_types_agree() {
        let page = include_str!("../HANDOVER.md");
        let (mut to, mut from) = (0, 0);
        for quoted in page.split('`').filter(|part| part.starts_with("{\"type\"")) {
            // The compositor's ordinary lines about windows are in `windows.rs`.
            if quoted.contains("\"window\"") {
                continue;
            }
            let here = quoted.replace('…', "x");
            let known = |unknown: bool| if unknown { 0 } else { 1 };
            let there = serde_json::from_str::<ToCompositor>(&here)
                .map_or(0, |line| known(line == ToCompositor::Unknown));
            let back = serde_json::from_str::<FromCompositor>(&here)
                .map_or(0, |line| known(line == FromCompositor::Unknown));
            assert!(there + back > 0, "nobody reads {quoted}");
            to += there;
            from += back;
        }
        assert!(to >= 6 && from >= 4, "{to} lines there, {from} lines back");
    }

    #[test]
    fn a_newer_side_is_understood() {
        let newer = r#"{"type":"windows","list":[{"id":7}],"more":{"a":1}}"#;
        assert_eq!(
            serde_json::from_str::<FromCompositor>(newer).unwrap(),
            FromCompositor::Unknown
        );
        let newer = r#"{"type":"lock","state":"locked","by":"doma-lock"}"#;
        assert_eq!(
            serde_json::from_str::<FromCompositor>(newer).unwrap(),
            FromCompositor::Lock {
                state: LockState::Locked
            }
        );
        // An unknown state must never read as open.
        let newer = r#"{"type":"lock","state":"dimmed"}"#;
        let FromCompositor::Lock { state } = serde_json::from_str(newer).unwrap() else {
            panic!("not a lock line");
        };
        assert!(state.is_covered());
    }

    #[test]
    fn a_ready_line_may_say_more_or_nothing() {
        let line = r#"{"wayland":"wayland-doma-0","x11":":1","pid":4711}"#;
        let ready: Ready = serde_json::from_str(line).unwrap();
        assert_eq!(ready.x11.as_deref(), Some(":1"));
        assert_eq!(
            serde_json::from_str::<Ready>("{}").unwrap(),
            Ready::default()
        );
        let ready: Ready =
            serde_json::from_str(r#"{"failed":"No display is connected."}"#).unwrap();
        assert_eq!(ready.failed.as_deref(), Some("No display is connected."));
    }
}
