//! The versioned local API behind `doma screen`. One JSON object per line over a Unix socket, each request answered once.
//!
//! The compositor serves it, headless or not. In a live session it is off unless the owner turns it on for one window.

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// One control, as an app describes it. Apps send their tree to the compositor over the private protocol.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Node {
    /// `explorer.keep-after-restart`. Empty for controls nobody needs to find.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// AccessKit's role in kebab-case: `button`, `menu-item`, `text-input`… and Doma's `folder` and `file`.
    pub role: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Logical pixels from the window's top left corner.
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    /// `click`, `focus`, `set-value`, `expand`, `scroll-into-view`…
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    /// `apps/explorer/src/view.rs:120`, in development builds only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The profile key it shows or changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Window {
    pub id: u64,
    /// `explorer`, or the app ID of a third-party app.
    pub app: String,
    pub title: String,
    pub bounds: Rect,
    /// How far the picture that the app draws reaches out over it at the left and at the top, for a shadow that nobody sees. An app
    /// that says where something is inside of its window counts from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<(f64, f64)>,
    /// Above it, with its name and buttons. Empty without a frame.
    #[serde(default)]
    pub title_bar: Rect,
    pub active: bool,
    pub visible: bool,
    pub pid: Option<u32>,
    /// False for apps that describe nothing: use pixels and virtual input.
    pub has_tree: bool,
    /// The window that this one is a dialog of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// Only the taskbar shows it.
    #[serde(default)]
    pub minimized: bool,
    #[serde(default)]
    pub maximized: bool,
    /// It wants to be looked at, and hasn't been yet.
    #[serde(default)]
    pub attention: bool,
    /// Its app hasn't answered for a while, and is probably stuck.
    #[serde(default)]
    pub silent: bool,
    /// The name of an icon that this window has instead of the one of its app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The display that it belongs to, for a part of the desktop such as the wallpaper or the lock screen. There is one on each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

/// Finds one control. Everything given has to match. An app's name as `window` means its active window, and
/// `desktop@DP-1` the one that it has on this display.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Target {
    pub window: Option<String>,
    pub id: Option<String>,
    pub role: Option<String>,
    pub name: Option<String>,
    /// Pixels on the screen, for apps without a tree.
    pub at: Option<(f64, f64)>,
    /// The `frame` of the answer this target was read from. Refused as `stale` if its window has drawn since.
    pub seen: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
    /// At the side of a mouse.
    Back,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Display {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub rotation: u16,
    pub refresh: u32,
    pub x: i32,
    pub y: i32,
}

impl Default for Display {
    fn default() -> Self {
        Display {
            name: "HEADLESS-1".into(),
            width: 1440,
            height: 900,
            scale: 1.0,
            rotation: 0,
            refresh: 60_000,
            x: 0,
            y: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "do",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Action {
    /// Starts a program on this screen.
    Run {
        command: Vec<String>,
        #[serde(default)]
        wait_ready: bool,
    },
    Click {
        target: Target,
        #[serde(default)]
        button: Button,
        #[serde(default)]
        count: Option<u32>,
        #[serde(default)]
        held: Vec<String>,
    },
    /// Double-click.
    Open {
        target: Target,
    },
    Hover {
        target: Target,
    },
    Drag {
        from: Target,
        to: Target,
        #[serde(default)]
        held: Vec<String>,
    },
    Scroll {
        target: Target,
        dx: f64,
        dy: f64,
    },
    Type {
        text: String,
        #[serde(default)]
        target: Option<Target>,
    },
    /// `Super+B`, or `Super` alone for a tap.
    Press {
        keys: String,
    },
    /// Uses the control's own action instead of the pointer.
    Invoke {
        target: Target,
        action: String,
        #[serde(default)]
        value: Option<String>,
    },
    Wait {
        target: Target,
        #[serde(default)]
        until: Until,
        timeout_ms: u64,
    },
    /// Fails at once if it isn't so.
    Check {
        target: Target,
        until: Until,
    },
    /// Waits until nothing has drawn for this long, and nothing was typed or clicked either.
    Settle {
        quiet_ms: u64,
        timeout_ms: u64,
    },
    Tree {
        #[serde(default)]
        window: Option<String>,
    },
    Windows,
    Capture {
        #[serde(default)]
        window: Option<String>,
        #[serde(default)]
        region: Option<Rect>,
        out: Option<String>,
    },
    /// Reloads colors, fonts and spacing from the look file.
    ReloadLook,
    SetDisplays {
        displays: Vec<Display>,
    },
    /// As if nobody had touched the computer for so long. Without this, that never happens on a virtual screen.
    LeaveAlone {
        minutes: u32,
    },
    /// Frames, wakeups, CPU and memory of every program on this screen for a while.
    Stats {
        for_ms: u64,
    },
    /// The owner takes over: queued input is dropped and new input refused until `HandBack`.
    TakeOver,
    HandBack,
    Pause,
    Resume,
    Quit,
}

/// What a control has to be like. Everything given has to hold. Nothing given: it exists and is visible.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Until {
    pub value: Option<String>,
    pub name: Option<String>,
    pub focused: Option<bool>,
    pub disabled: Option<bool>,
    pub checked: Option<bool>,
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Request {
    pub version: u32,
    pub id: u64,
    /// Runs in order and stops at the first failure. The session stays open.
    pub steps: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Reply {
    pub version: u32,
    pub id: u64,
    pub ok: bool,
    /// One per step that ran.
    pub results: Vec<Outcome>,
    pub failure: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Outcome {
    /// Counts up with every frame drawn.
    pub frame: u64,
    /// When it was done, in milliseconds since the screen began. The difference between two steps says how long something took.
    pub ms: Option<u64>,
    /// Controls that changed because of this step.
    pub changed: Vec<Node>,
    pub node: Option<Node>,
    pub tree: Option<Node>,
    pub windows: Option<Vec<Window>>,
    /// A file with the picture.
    pub picture: Option<String>,
    pub stats: Option<Stats>,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Failure {
    pub step: usize,
    /// `not-found`, `ambiguous`, `stale`, `timeout`, `covered`, `refused`, `crashed`, `unsupported`, `disabled`,
    /// and `not-true` for a check that found its control in another state.
    pub code: String,
    pub message: String,
    pub expected: Option<String>,
    pub actual: Option<String>,
    /// Controls that nearly matched, or the ones that made it ambiguous.
    pub near: Vec<Node>,
    pub picture: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Stats {
    pub seconds: f64,
    pub frames: u64,
    pub damaged_pixels: u64,
    pub programs: Vec<ProgramStats>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ProgramStats {
    pub name: String,
    pub pid: u32,
    pub frames: u64,
    pub wakeups: u64,
    pub cpu_ms: f64,
    /// Processor time of the frame that took the most of it.
    pub longest_frame_ms: f64,
    /// 99 of 100 frames took no more than this.
    pub p99_frame_ms: f64,
    /// The longest that a frame had to wait for a processor, because other programs were using them.
    pub longest_wait_ms: f64,
    /// Kept for itself, without shared libraries and window pictures.
    pub private_kib: u64,
    pub threads: u32,
    pub open_files: u32,
}
