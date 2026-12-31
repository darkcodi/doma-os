//! Every line on `desktop.sock`.

use crate::{Clicks, Pointing};
use doma_profile::{Display, Keyboard, Projection};
use doma_screens::protocol::{Node, Rect, Window};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Lines from a program to the compositor.
///
/// `window` is the program's own key for one of its windows: a folder path in Explorer, the namespace for a layer. The program
/// sets the same key as `xdg_toplevel_tag_v1`, and the compositor joins the two by process and key. `id` is the compositor's
/// number for a window, as in [`Window`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum ToCompositor {
    /// The first line. The session manager calls itself `session`.
    Hello {
        version: u32,
        app: String,
        build: String,
    },
    /// The whole tree of one window. Only after [`ToProgram::Describe`], and at most once per wake-up.
    Tree { window: String, root: Node },
    /// The answer to a question of the compositor.
    Done(Done),

    /// Send the present state of these, then every change.
    Watch { what: Vec<Topic> },
    /// Does something to a window of any program. Nothing answers.
    Window {
        id: u64,
        #[serde(flatten)]
        action: WindowAction,
    },
    /// The same for a window of the program that sends this, which knows its own key and not the number.
    OwnWindow {
        window: String,
        #[serde(flatten)]
        action: WindowAction,
    },
    /// What a window of the program that sends this shows is the work of another process: the shell in the tab that is in front in
    /// Terminal. For [`Topic::Seen`]. Without `pid`, it is the program itself again.
    Runs {
        window: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pid: Option<u32>,
    },
    /// Opens the menu of a window at the pointer: Restore, Move, Size, Minimize, Maximize and Close. For the taskbar, whose
    /// buttons have the same menu as the titles.
    WindowMenu {
        id: u64,
        /// A taskbar button can also offer to pin the app or remove its shortcut.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<bool>,
        /// It can also lead to the properties of the app.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        properties: bool,
        /// And to its program in Explorer.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        explorer: bool,
    },
    /// Asks the app of a window for a sign of life, as a click on it does. A [`ToProgram::WindowChanged`] says if there is none.
    AskForAnswer { id: u64 },
    /// Minimizes every window, or brings those back if none is left to see.
    ToggleDesktop,
    /// Use this one of the keyboard layouts that are set, counted from 0. Also works while the session is covered.
    SetLayout { layout: u32 },
    /// The commands in the menus of a window, for Search. Answered with [`Commands`]. The compositor asks the window's program
    /// with [`ToProgram::Commands`], also in a live session. A program that describes nothing has none.
    Commands { request: u64, id: u64 },
    /// Chooses a command as if in the menu, also when the menu is closed. The program gets it as [`ToProgram::Invoke`].
    RunCommand { id: u64, command: String },
    /// Shows a layout for a while. The compositor counts down and goes back by itself, also when the asker is gone.
    TryDisplays {
        request: u64,
        #[serde(deserialize_with = "displays")]
        displays: Vec<Display>,
        seconds: u32,
    },
    /// The layout on trial stays. Whoever asked for it then writes it to the profile.
    KeepDisplays { request: u64 },
    /// Goes back to the layout before the trial at once.
    DropDisplays { request: u64 },
    /// What shows on the displays that are plugged in now, at once. It stays like that whenever exactly these are plugged in,
    /// until somebody chooses something else. A layout on trial goes back first. Nothing answers. What comes of it arrives as
    /// [`ToProgram::Displays`], and whoever asks writes it to the profile.
    ///
    /// With `seconds` it is on trial, as with [`ToCompositor::TryDisplays`]: for whatever makes a display dark. Then the taskbar
    /// asks whether it stays, whoever has sent this, and writes it to the profile after a yes.
    Project {
        show: Projection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
    },
    /// The frame around a window. That of a preview has another color.
    Frame {
        /// A window of the program that sends this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
        /// Instead of `window`: all windows of another process.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pid: Option<u32>,
        /// `preview`, or `window` for the ordinary one.
        style: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Replaces the list. Only from the session manager, see [`ToCompositor::is_for_session`].
    SetShortcuts { list: Vec<Shortcut> },
    /// Applies a layout that was confirmed before. Only from the session manager.
    SetDisplays {
        request: u64,
        #[serde(deserialize_with = "displays")]
        displays: Vec<Display>,
        /// What shows on several displays, by [`Projection::of`] them. `None` from a session manager that knows nothing of it, and
        /// then what is known stays.
        #[serde(
            default,
            deserialize_with = "projections",
            skip_serializing_if = "Option::is_none"
        )]
        projection: Option<BTreeMap<String, Projection>>,
    },
    /// Asks for an `XDG_ACTIVATION_TOKEN` for an app that is about to start. Answered with [`Token`]. Only from the session
    /// manager.
    Token { request: u64, app: String },
    /// Covers every display at once, without waiting for a lock screen. The answer is a [`ToProgram::Lock`]. Only from the
    /// session manager.
    Lock { request: u64 },
    /// The one process that may lock and unlock from now on. Only from the session manager.
    LockScreen { pid: u32 },
    /// Colors all displays as warm as this, in kelvin. Without `warmth`, they are as usual. The compositor knows no times of
    /// day: whoever sends this does. Only from the session manager.
    NightLight {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warmth: Option<u32>,
    },
    /// Other keyboard layouts from now on, written as in the options `--keyboard` and `--keyboard-variant`: `us,de` and
    /// `intl,`. If one of them doesn't exist, all stays as it was. The layout in use stays in use if it is still among them and
    /// the first one is the same as before.
    /// Only from the session manager.
    SetKeyboard {
        layouts: String,
        variants: String,
        /// How the keys behave. Num Lock is only touched if this says something else about it than before.
        #[serde(
            default,
            deserialize_with = "keys",
            skip_serializing_if = "Option::is_none"
        )]
        keys: Option<Keyboard>,
    },
    /// Turns the touchpad on or off, or the other way round without `on`. The answer is a [`ToProgram::Touchpad`], if there is
    /// a touchpad. Only from the session manager.
    Touchpad {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
    },
    /// How mice, touchpads and TrackPoints behave from now on, also those that are plugged in later. Only from the session manager,
    /// which knows the profile.
    SetPointing(Pointing),
    /// What happens when nobody has touched the computer for so many seconds. Without a number: never. Each counts from the last
    /// touch, and what is due by now happens at once. Only from the session manager, which knows the profile and whether the
    /// computer is plugged in.
    Away {
        /// [`LockState::Picture`]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<u32>,
        /// The session locks, as with [`ToCompositor::Lock`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        displays_off: Option<u32>,
        /// [`ToProgram::Sleep`]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sleep: Option<u32>,
        /// The session is locked whenever the computer has slept, even if nobody has locked it before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        after_sleep: bool,
    },
    /// What keeps the computer awake besides the windows that the compositor knows of. `displays`: nothing happens at all, as
    /// during a video. It doesn't count once the session is covered. `sleep`: all but sleeping happens, as with music. Only
    /// from the session manager.
    KeepAwake {
        #[serde(default)]
        displays: bool,
        #[serde(default)]
        sleep: bool,
    },
    /// Shows the picture of the lock screen at once, as if nobody had been there for long enough: [`LockState::Picture`]. The
    /// first touch takes it away, and nobody needs a password for that. Only from the session manager.
    Preview { request: u64 },
    /// The lock screen wants its picture over the dialog again, because somebody has pressed Esc. Or it has none, and the dialog shows
    /// although nobody is there. The answer is a [`ToProgram::Away`], if anything is different. Only from the lock screen that has
    /// locked the session.
    LockPicture { shows: bool },
    /// Every display keeps the picture that it has now, until whoever comes next has one of its own. The session is about to end,
    /// and nobody has to see how its parts go one by one. Only from the session manager.
    Stay,
    /// Local indicator for a single portal session. Closing this connection removes it. Grants no access.
    Sharing { app: String, sources: Vec<String> },
    /// This connection answers when the app in a room with this ID wants to read what others have copied, without a key for
    /// pasting: [`ToProgram::WantsClipboard`]. Without anybody who answers, the app gets nothing. For the room of that app.
    GuardClipboard { app: String },
    /// What is in front, and where the pointer is. For a list that has to open there. Answered with [`Front`].
    Front { request: u64 },
    /// The program is the portal, and wants a connection to the door for the parts that sees every window and what somebody copies. Answered
    /// with [`Proof`], if it is the real one. It has to say itself which connection is its own, see [`crate::sight`].
    Look { request: u64 },
    /// The number of [`Proof`]. One end of a new connection comes with it, in the same message. Answered once that one is let in.
    Proven { request: u64, number: String },

    /// A line from a newer program.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl ToCompositor {
    /// The number to answer with, if this is a question.
    pub fn request(&self) -> Option<u64> {
        match self {
            ToCompositor::TryDisplays { request, .. }
            | ToCompositor::KeepDisplays { request }
            | ToCompositor::DropDisplays { request }
            | ToCompositor::Commands { request, .. }
            | ToCompositor::SetDisplays { request, .. }
            | ToCompositor::Token { request, .. }
            | ToCompositor::Lock { request }
            | ToCompositor::Preview { request }
            | ToCompositor::Look { request }
            | ToCompositor::Proven { request, .. }
            | ToCompositor::Front { request } => Some(*request),
            ToCompositor::Hello { .. }
            | ToCompositor::Tree { .. }
            | ToCompositor::Done(_)
            | ToCompositor::Watch { .. }
            | ToCompositor::Window { .. }
            | ToCompositor::OwnWindow { .. }
            | ToCompositor::Runs { .. }
            | ToCompositor::AskForAnswer { .. }
            | ToCompositor::WindowMenu { .. }
            | ToCompositor::ToggleDesktop
            | ToCompositor::Project { .. }
            | ToCompositor::SetLayout { .. }
            | ToCompositor::RunCommand { .. }
            | ToCompositor::Frame { .. }
            | ToCompositor::SetShortcuts { .. }
            | ToCompositor::LockScreen { .. }
            | ToCompositor::NightLight { .. }
            | ToCompositor::SetKeyboard { .. }
            | ToCompositor::Touchpad { .. }
            | ToCompositor::SetPointing(_)
            | ToCompositor::Away { .. }
            | ToCompositor::KeepAwake { .. }
            | ToCompositor::LockPicture { .. }
            | ToCompositor::Stay
            | ToCompositor::Sharing { .. }
            | ToCompositor::GuardClipboard { .. }
            | ToCompositor::Unknown => None,
        }
    }

    /// Whether the compositor may obey this only if it comes from the process that started it. The name in `hello` proves
    /// nothing. The process on the other end of the socket does.
    pub fn is_for_session(&self) -> bool {
        matches!(
            self,
            ToCompositor::SetShortcuts { .. }
                | ToCompositor::SetDisplays { .. }
                | ToCompositor::Token { .. }
                | ToCompositor::Lock { .. }
                | ToCompositor::Preview { .. }
                | ToCompositor::LockScreen { .. }
                | ToCompositor::NightLight { .. }
                | ToCompositor::SetKeyboard { .. }
                | ToCompositor::Touchpad { .. }
                | ToCompositor::SetPointing(_)
                | ToCompositor::Away { .. }
                | ToCompositor::KeepAwake { .. }
                | ToCompositor::Stay
        )
    }
}

/// Lines from the compositor to a program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum ToProgram {
    /// The answer to `hello`.
    Welcome {
        version: u32,
        build: String,
        /// The name of the virtual screen. `None` in a live session.
        #[serde(default)]
        screen: Option<String>,
    },
    /// Send a [`ToCompositor::Tree`] for every window now and after every change, or stop doing so. Off at first.
    Describe {
        on: bool,
    },
    /// `done` once all input sent before has been handled, trees are sent and the picture is committed. Input and pictures
    /// travel on the Wayland socket, so the program needs a round trip there before and after.
    Sync {
        request: u64,
    },
    /// Like `sync`, and no background work is running either.
    Idle {
        request: u64,
    },
    /// Does what a click or a key would do. `done`, or `not-found`, `disabled` or `unsupported`.
    Invoke {
        request: u64,
        window: String,
        id: String,
        /// One of the `actions` of the [`Node`].
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// The commands in the menus of this window that aren't disabled. Answered with [`Commands`].
    Commands {
        request: u64,
        window: String,
    },
    /// Draws the whole window again and compares it with what it shows. Answered with [`Repaint`].
    Repaint {
        request: u64,
        window: String,
    },
    /// What the program did so far. Answered with [`Counts`].
    Counts {
        request: u64,
    },
    /// `done` once everything worth keeping is on disk.
    Save {
        request: u64,
    },
    /// `done` once the new look shows, or `failed` with the bad line. The old look then stays.
    ReloadLook {
        request: u64,
    },
    /// The answer to a question of the program.
    Done(Done),

    /// To those who watch [`Topic::Windows`]: all of them, once, the oldest first.
    Windows {
        list: Vec<Window>,
    },
    /// A window is new or different.
    WindowChanged {
        window: Window,
    },
    WindowClosed {
        id: u64,
    },
    /// To those who watch [`Topic::Seen`]: how much somebody sees of every window. On `watch`, and all of it on every change. While
    /// a window is being dragged, nothing comes.
    Seen {
        list: Vec<Seen>,
    },
    /// Somebody wants to close a window whose app doesn't answer. To those who watch [`Topic::Windows`], so that one of them can
    /// ask whether to end the app.
    WantsEnd {
        id: u64,
    },
    /// A choice in a window menu opened from a taskbar button.
    PinApp {
        id: u64,
        pinned: bool,
    },
    /// The same for **Properties**, which is in the menu of the title, too.
    AppProperties {
        id: u64,
        /// The process of the window. `None` for an app in a room, whose ID is certain, for one that has ended, and from an older
        /// compositor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        process: Option<u32>,
        /// It was **Open in Explorer** instead.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        explorer: bool,
    },
    /// `Super` was tapped: pressed and released, and nothing else in between.
    Super,
    /// A shortcut was pressed. Only to the session manager.
    Shortcut {
        id: String,
    },
    /// The touchpad is on or off from now on. Only to the session manager.
    Touchpad {
        on: bool,
    },
    /// What a click does. On `watch`, and on every change.
    Clicks(Clicks),
    /// What the compositor shows. On `watch`, on every change, and as the answer to `lock`.
    Lock {
        state: LockState,
    },
    /// What nobody has seen yet, because nobody is there. On `watch`, and on every change. A change of the state comes before
    /// it, as [`ToProgram::Lock`].
    Away {
        /// The lock screen shows its picture, whether a password is needed yet or not.
        picture: bool,
        /// All displays are switched off.
        displays_off: bool,
        /// The picture would show by now, but the lock screen has none, see [`ToCompositor::LockPicture`]. Nobody has used its dialog
        /// for a while, so whoever has typed half a password there is gone.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unused: bool,
    },
    /// Nobody has touched the computer for as long as [`ToCompositor::Away`] says, so it may sleep. Only to the session manager.
    Sleep,
    /// The keyboard layouts by name, such as `German`, and the one in use, counted from 0. On `watch`, and on every change.
    Keyboard {
        layouts: Vec<String>,
        current: u32,
    },
    /// The lid of a laptop. On `watch`, also if there is none, and on every change.
    Lid {
        closed: bool,
        /// It is closed, and no other display is plugged in. So nobody sees anything.
        alone: bool,
    },
    /// Whether a window that somebody can see covers a whole display, such as a film. On `watch`, and on every change.
    FullScreen {
        on: bool,
    },
    /// The lock screen with this process hangs, and nobody can get in. Only to the session manager, which starts another one.
    LockScreenStuck {
        pid: u32,
    },
    /// The displays, and again when a trial begins and when it ends. Whoever shows the seconds counts them itself.
    Displays {
        #[serde(deserialize_with = "displays")]
        list: Vec<Display>,
        /// A layout is on trial.
        #[serde(default)]
        unconfirmed: bool,
        /// How long the trial lasts from now on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
        /// What is plugged in, whether it is on or not.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        screens: Vec<Screen>,
        /// What shows on the displays that are plugged in. `None` with fewer than two.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projection: Option<Projection>,
        /// Those that show the same as the first one of `list`, by name. They aren't in `list`, because they are no part of the
        /// desktop of their own.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        copies: Vec<String>,
        /// What showed before, if somebody has chosen something else with [`ToCompositor::Project`] and it is on trial. `None` for
        /// a layout on trial: whoever asked for that asks the person, too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<Projection>,
    },
    /// The session should end, for example because the outer window was closed. Same values as `Leave` on the bus. Only to the
    /// session manager.
    Leave {
        how: String,
    },

    /// Stop the portal session that owns this connection.
    StopSharing,
    /// The app that this connection guards wants to read what somebody else has copied. `done` lets it, and whatever else is the
    /// answer doesn't. The app waits meanwhile. See [`ToCompositor::GuardClipboard`].
    WantsClipboard {
        request: u64,
        /// Somebody has clicked or typed in a window of the app a moment ago, so it is worth a question. Without that, only an
        /// answer that is there already counts.
        by_hand: bool,
    },
    /// Somebody has pressed a key while a list of this program is open. It has the name `keys-list` as a layer, and never the keyboard.
    /// Only a real keyboard does that, or `doma screen` on a virtual screen.
    ListKey {
        key: ListKey,
    },
    /// A line from a newer compositor.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl ToProgram {
    /// The number to answer with, if this is a question.
    pub fn request(&self) -> Option<u64> {
        match self {
            ToProgram::Sync { request }
            | ToProgram::Idle { request }
            | ToProgram::Invoke { request, .. }
            | ToProgram::Commands { request, .. }
            | ToProgram::Repaint { request, .. }
            | ToProgram::Counts { request }
            | ToProgram::Save { request }
            | ToProgram::ReloadLook { request }
            | ToProgram::WantsClipboard { request, .. } => Some(*request),
            ToProgram::Welcome { .. }
            | ToProgram::Describe { .. }
            | ToProgram::Done(_)
            | ToProgram::Windows { .. }
            | ToProgram::WindowChanged { .. }
            | ToProgram::WindowClosed { .. }
            | ToProgram::WantsEnd { .. }
            | ToProgram::PinApp { .. }
            | ToProgram::AppProperties { .. }
            | ToProgram::Seen { .. }
            | ToProgram::Super
            | ToProgram::FullScreen { .. }
            | ToProgram::Shortcut { .. }
            | ToProgram::Touchpad { .. }
            | ToProgram::Clicks(_)
            | ToProgram::Lock { .. }
            | ToProgram::Away { .. }
            | ToProgram::Sleep
            | ToProgram::Keyboard { .. }
            | ToProgram::Lid { .. }
            | ToProgram::LockScreenStuck { .. }
            | ToProgram::Displays { .. }
            | ToProgram::Leave { .. }
            | ToProgram::StopSharing
            | ToProgram::ListKey { .. }
            | ToProgram::Unknown => None,
        }
    }
}

/// How the keys behave. If a newer build says something about them that this one doesn't know, the layouts still count.
fn keys<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Keyboard>, D::Error> {
    let keys = Option::<Value>::deserialize(from)?;
    Ok(keys.and_then(|keys| serde_json::from_value(keys).ok()))
}

/// One that only a newer build knows doesn't cost the places of the displays.
fn projections<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<Option<BTreeMap<String, Projection>>, D::Error> {
    let list = Option::<BTreeMap<String, Value>>::deserialize(from)?;
    Ok(list.map(|list| {
        let known = |value| serde_json::from_value(value).ok();
        list.into_iter()
            .filter_map(|(displays, show)| Some((displays, known(show)?)))
            .collect()
    }))
}

/// Reads displays and leaves out what only a newer build knows about them. The profile's own way to read a [`Display`] refuses
/// that, because there it is a mistake that a person has made. Here it would cost the whole line.
fn displays<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Display>, D::Error> {
    /// The fields of [`Display`], with the same defaults. It doesn't compile if one is missing.
    #[derive(Deserialize)]
    #[serde(remote = "Display", rename_all = "kebab-case")]
    struct Known {
        #[serde(default)]
        main: bool,
        name: String,
        #[serde(default = "on")]
        on: bool,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        refresh: u32,
        #[serde(default = "full_size")]
        scale: f64,
        #[serde(default)]
        rotation: u16,
    }
    fn on() -> bool {
        true
    }
    fn full_size() -> f64 {
        1.0
    }
    #[derive(Deserialize)]
    struct Each(#[serde(with = "Known")] Display);

    let list = Vec::<Each>::deserialize(from)?;
    Ok(list.into_iter().map(|Each(display)| display).collect())
}

/// The answer to every question, in both directions. Made with [`Done::new`], read with [`Done::into_result`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Done {
    /// The number of the question.
    pub request: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Done {
    /// The answer with a result, or with nothing to say but that it is done: `Done::new(4, Ok(()))`.
    pub fn new(request: u64, answer: Result<impl Serialize, Refusal>) -> Done {
        let answer = answer.and_then(|result| {
            serde_json::to_value(result).map_err(|error| {
                Refusal::new(
                    code::FAILED,
                    format!("The answer can't be written: {error}"),
                )
            })
        });
        match answer {
            Ok(result) => Done {
                request,
                ok: true,
                result: (!result.is_null()).then_some(result),
                code: None,
                message: None,
            },
            Err(refusal) => Done {
                request,
                ok: false,
                result: None,
                code: Some(refusal.code),
                message: Some(refusal.message),
            },
        }
    }

    /// The result, `null` if there is none, or why it wasn't done.
    pub fn into_result(self) -> Result<Value, Refusal> {
        if self.ok {
            return Ok(self.result.unwrap_or_default());
        }
        Err(Refusal {
            code: self.code.unwrap_or_else(|| code::FAILED.into()),
            message: self
                .message
                .unwrap_or_else(|| "The other program didn't say why it failed.".into()),
        })
    }
}

/// Why something wasn't done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// One of [`code`].
    pub code: String,
    /// A plain sentence.
    pub message: String,
}

impl Refusal {
    pub fn new(code: &str, message: impl Into<String>) -> Refusal {
        Refusal {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

/// The codes that travel on this socket. They mean the same everywhere in Doma.
pub mod code {
    /// There is no such window or control.
    pub const NOT_FOUND: &str = "not-found";
    /// It is there and turned off at the moment.
    pub const DISABLED: &str = "disabled";
    /// The other side doesn't know this line, or this control doesn't have this action.
    pub const UNSUPPORTED: &str = "unsupported";
    /// Not now, or not like this.
    pub const REFUSED: &str = "refused";
    /// This program may not ask for that.
    pub const DENIED: &str = "denied";
    pub const TIMEOUT: &str = "timeout";
    /// The other side is gone.
    pub const UNAVAILABLE: &str = "unavailable";
    pub const FAILED: &str = "failed";
}

/// What can be watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Topic {
    Windows,
    /// Taps on `Super`. There is no present state.
    Super,
    /// Only for the session manager. There is no present state.
    Shortcuts,
    Lock,
    /// Whether somebody is there. For the lock screen.
    Away,
    Displays,
    /// Only for the session manager.
    Lid,
    /// How a double-click is counted, and whether one click opens files. For whoever shows windows.
    Clicks,
    /// Only for the session manager.
    FullScreen,
    /// The layouts of the keyboard. For the taskbar.
    Keyboard,
    /// Who shows something, and who has the keyboard. For the watcher, which lets them go first.
    Seen,
    #[serde(other, skip_serializing)]
    Unknown,
}

/// How much somebody sees of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sight {
    /// It is the one that somebody works in.
    Front,
    /// A part of it at least.
    Part,
    /// Nothing: it is minimized, others cover all of it, the screen is locked, or the displays are off.
    ///
    /// Also what a newer compositor says and nobody knows here.
    #[default]
    #[serde(other)]
    Hidden,
}

/// A window in [`ToProgram::Seen`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Seen {
    /// As in [`Window::app`].
    pub app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default)]
    pub sight: Sight,
    /// See [`ToCompositor::Runs`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<u32>,
}

/// What to do to a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum WindowAction {
    /// Show it, raise it and give it the keyboard.
    Activate,
    /// Ask it to close. It may ask back first.
    Close,
    /// Only the taskbar shows it.
    Minimize,
    /// Give it all the room that is free, and show it. A dialog and a window of a fixed size stay as they are.
    Maximize,
    /// Show a minimized window as it was before, or take a maximized one back to its place.
    Restore,
    /// Move it to the next display, if there is more than one.
    OtherDisplay,
    #[serde(other, skip_serializing)]
    Unknown,
}

/// One keyboard shortcut. `keys` is written as in the profile, and `id` comes back when it is pressed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Shortcut {
    pub id: String,
    pub keys: String,
    /// The compositor locks the session itself when these are pressed, before it does anything else. So no letter that follows
    /// at once gets anywhere else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locks: bool,
    /// It also counts behind the lock screen, which gets the power button otherwise and asks what to do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
}

/// What the compositor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LockState {
    /// Windows.
    Open,
    /// The picture that comes when nobody is there. The first touch brings the windows back, **without a password**. Any other
    /// covered state asks for one.
    Picture,
    /// A plain color, while the lock screen is on its way.
    Covered,
    /// The lock screen.
    Locked,
    /// A plain color, and no lock screen is running.
    Abandoned,
    /// A state that only a newer compositor knows. Whatever it is, it isn't `open`.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl LockState {
    /// Whether windows are out of sight.
    pub fn is_covered(self) -> bool {
        self != LockState::Open
    }
}

/// A screen that is plugged in, and what it can do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Screen {
    /// As in [`Display`].
    pub name: String,
    /// What is printed on it, such as `Studio 27`.
    pub title: String,
    /// Empty if nobody knows.
    pub modes: Vec<Mode>,
    /// It is the panel of a laptop.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub built_in: bool,
    /// The lid is closed, and there is another display. So nobody means this one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Millihertz.
    pub refresh: u32,
}

/// The answer to [`ToProgram::Repaint`]. Anything but zeros means that a change was drawn too small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Repaint {
    pub differing_pixels: u64,
    /// Of one color channel, 0 to 255.
    pub largest_difference: u8,
}

/// The answer to [`ToProgram::Counts`], since the program started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Counts {
    pub wakeups: u64,
    pub views: u64,
    pub layouts: u64,
    pub frames: u64,
    pub damaged_pixels: u64,
}

/// The answer to [`ToCompositor::Commands`] and [`ToProgram::Commands`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Commands {
    pub list: Vec<Command>,
}

/// One line of a menu.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Command {
    /// `explorer.new-folder`
    pub id: String,
    pub name: String,
    /// The menu it is in, such as `File`.
    pub menu: String,
    /// The keys that do the same, such as `Alt+N`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
}

/// The answer to [`ToCompositor::Front`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Front {
    /// The one that somebody works in.
    pub window: Option<Window>,
    pub pointer: (f64, f64),
    /// The display that a list opens on: that of the window, or else that of the pointer.
    pub display: Rect,
    /// So many dots of it are one step of the desktop.
    pub scale: f64,
}

/// See [`ToProgram::ListKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListKey {
    Up,
    Down,
    Enter,
    Escape,
    /// Somebody goes on typing, has clicked beside the list, or works in another window. The list closes and gets no key any more.
    #[default]
    #[serde(other)]
    Away,
}

/// The answer to [`ToCompositor::Look`]: a number that only whoever reads this knows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Proof {
    pub number: String,
}

/// The answer to [`ToCompositor::Token`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Token {
    pub token: String,
}
