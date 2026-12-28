//! What the server needs from the program that draws. `doma-compositor` implements [`Screen`], and
//! [`crate::fake::FakeScreen`] stands in for it in tests.

use crate::keys::{Chord, Modifier};
use crate::matching::Control;
use crate::picture::Picture;
use crate::programs::Ended;
use crate::protocol::{Button, Display, Node, Rect, Window};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One screen, as the server sees it. Every call returns at once. What takes time shows in [`Screen::answered`],
/// [`Screen::frame`] or in the windows, and the program calls [`crate::Server::dispatch`] after each such change.
/// Nothing is ever asked on a timer.
pub trait Screen {
    /// Every window, the most recently active first. That order decides which window an app's name means.
    fn windows(&self) -> Vec<Window>;

    /// What the app says is in this window.
    fn describe(&self, window: u64) -> Described;

    /// Controls the compositor draws around a window, in the window's own coordinates, so the title bar is at a negative
    /// `y`. By default only the title bar, called `window.<app>.title`.
    fn frame_controls(&self, window: &Window) -> Vec<Node> {
        if window.title_bar.width <= 0.0 || window.title_bar.height <= 0.0 {
            return Vec::new();
        }
        vec![Node {
            id: format!("window.{}.title", window.app),
            role: "title-bar".into(),
            name: window.title.clone(),
            bounds: Rect {
                x: window.title_bar.x - window.bounds.x,
                y: window.title_bar.y - window.bounds.y,
                ..window.title_bar
            },
            actions: vec!["click".into()],
            ..Node::default()
        }]
    }

    /// The window that would get a click at this point of the screen, by its content, its frame or one of its menus.
    fn window_at(&self, x: f64, y: f64) -> Option<u64>;

    /// Every program has handled the input it was sent, has described what it shows now, and that is on the screen.
    /// For an app that describes nothing: it has drawn since, or 100 ms have passed.
    fn answered(&self) -> bool;

    /// Why an app refused the last [`Screen::invoke`]. Asked once, after `answered`.
    fn refusal(&mut self) -> Option<Refusal> {
        None
    }

    /// Counts up with every frame that changed something, never at rest.
    fn frame(&self) -> u64;

    /// The frame in which this window last changed.
    fn drawn_at(&self, window: u64) -> u64;

    /// The displays as they are now.
    fn displays(&self) -> Vec<Display>;

    /// Real input, on the same way as from a mouse and a keyboard.
    fn input(&mut self, input: &Input) -> Result<(), Refusal>;

    /// Passes an action to the app, for one of its own controls.
    fn invoke(
        &mut self,
        control: &Control,
        action: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal>;

    /// Draws this area anew, without the pointer, in physical pixels. The server writes the file.
    fn picture(&mut self, area: Area) -> Result<Picture, Refusal>;

    /// Has been checked: at least one display, names differ, sizes and scales make sense.
    fn set_displays(&mut self, displays: &[Display]) -> Result<(), Refusal>;

    /// Nobody touches the computer for so many minutes, which pass at once.
    fn leave_alone(&mut self, minutes: u32) -> Result<(), Refusal> {
        let _ = minutes;
        Err(Refusal::refused(
            "Nothing happens on this screen when nobody is there.",
        ))
    }

    /// Reads colors, fonts and spacing again, and has the apps do the same.
    fn reload_look(&mut self) -> Result<(), Refusal>;

    /// Writes down what each frame costs until then, for [`Program::times`]. A screen that can't leaves them empty.
    fn time_frames(&self, _until: Instant) {}

    /// Counters since the screen started. The server takes them twice and subtracts.
    fn costs(&self) -> Costs;

    /// What a program needs to find this screen, such as `WAYLAND_DISPLAY`. Added to this program's own environment.
    fn environment(&self) -> Vec<(String, String)>;

    /// `run` has started a program.
    fn started(&mut self, _pid: u32, _command: &[String]) {}

    /// A program started with `run` has ended.
    fn ended(&mut self, _ended: &Ended) {}

    /// The owner took the screen over, or handed it back. For showing it.
    fn taken_over(&mut self, _taken: bool) {}

    /// Nothing goes on until this is called with `false`. For showing it.
    fn paused(&mut self, _paused: bool) {}
}

/// What an app has said about a window.
#[derive(Debug, Clone, PartialEq)]
pub enum Described {
    /// A third-party app without a tree: pixels and virtual input only.
    Nothing,
    /// The tree belongs to what the window shows now.
    Now(Arc<Node>),
    /// The app has been sent input, or has drawn, since it described this.
    Before(Arc<Node>),
}

/// Input as it reaches the screen. A list of these is what a replay bundle records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "input",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Input {
    /// To a point of the screen, in logical pixels.
    Move {
        x: f64,
        y: f64,
    },
    Press {
        button: Button,
    },
    Release {
        button: Button,
    },
    Scroll {
        dx: f64,
        dy: f64,
    },
    /// All keys down in this order, then up in reverse.
    Keys {
        chord: Chord,
    },
    Text {
        text: String,
    },
    /// These stay down until [`Input::LetGo`].
    Hold {
        keys: Vec<Modifier>,
    },
    /// Every key and button up again. A drag is cancelled and drops nothing.
    LetGo,
}

/// What a picture shows. Menus belong to their window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Area {
    Screen,
    /// Part of the screen, in logical pixels.
    Region(Rect),
    /// The whole window with its tab, even where another one covers it.
    Window(u64),
    /// Part of a window, from the top left corner of its content.
    WindowRegion(u64, Rect),
}

/// Counters for `stats`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Costs {
    pub frames: u64,
    pub damaged_pixels: u64,
    /// The compositor itself and every program with a connection to it.
    pub programs: Vec<Program>,
}

/// One program for `stats`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Program {
    pub pid: u32,
    pub name: String,
    pub frames: u64,
    /// The frames since somebody began to measure, from old to new.
    pub times: Vec<FrameTime>,
}

/// What one frame cost a program: everything it did since the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTime {
    /// When it was done.
    pub at: Instant,
    /// Processor time of all threads.
    pub ran: Duration,
    /// How long they were ready to run and had to wait for a processor.
    pub waited: Duration,
}

/// Why something can't be done, for [`crate::protocol::Failure`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: Code,
    /// A full sentence.
    pub message: String,
}

impl Refusal {
    /// With a code of your choice.
    pub fn new(code: Code, message: impl Into<String>) -> Refusal {
        Refusal {
            code,
            message: message.into(),
        }
    }

    /// This screen or this app can't do it at all.
    pub fn unsupported(message: impl Into<String>) -> Refusal {
        Refusal::new(Code::Unsupported, message)
    }

    /// It could be done, and isn't.
    pub fn refused(message: impl Into<String>) -> Refusal {
        Refusal::new(Code::Refused, message)
    }
}

/// The codes of a failed step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    NotFound,
    Ambiguous,
    Stale,
    Timeout,
    Covered,
    Refused,
    Crashed,
    Unsupported,
    /// The control is switched off.
    Disabled,
    /// A check found its control, in another state.
    NotTrue,
}

impl Code {
    /// As it is sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::NotFound => "not-found",
            Code::Ambiguous => "ambiguous",
            Code::Stale => "stale",
            Code::Timeout => "timeout",
            Code::Covered => "covered",
            Code::Refused => "refused",
            Code::Crashed => "crashed",
            Code::Unsupported => "unsupported",
            Code::Disabled => "disabled",
            Code::NotTrue => "not-true",
        }
    }
}
