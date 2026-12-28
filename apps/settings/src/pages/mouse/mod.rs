//! Mouse Properties, as in Windows 2000: the buttons, how large the pointer is, how fast the pointer is, and a tab each for a touchpad and a TrackPoint,
//! while there is one.
//!
//! What counts is in the profile, and every click changes it at once. The session manager reads it there and tells the
//! compositor, which sets the devices and tells Doma's windows what a click does.

#[cfg(test)]
mod tests;

use super::devices::system::System;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_hardware::devices::{Device, Place, Pointing};
use doma_profile::{Change, DOUBLE_CLICKS, SPEEDS, Scope, Setup, setting_for};
use doma_toolkit::{Event, View, ViewCx};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Buttons,
    Pointers,
    Motion,
    Touchpad,
    TrackPoint,
    Hardware,
}

/// The tabs of a computer that has both, only a touchpad, only a TrackPoint, or neither of them.
const BOTH: [Tab; 6] = [
    Tab::Buttons,
    Tab::Pointers,
    Tab::Motion,
    Tab::Touchpad,
    Tab::TrackPoint,
    Tab::Hardware,
];
const TOUCHPAD: [Tab; 5] = [
    Tab::Buttons,
    Tab::Pointers,
    Tab::Motion,
    Tab::Touchpad,
    Tab::Hardware,
];
const TRACKPOINT: [Tab; 5] = [
    Tab::Buttons,
    Tab::Pointers,
    Tab::Motion,
    Tab::TrackPoint,
    Tab::Hardware,
];
const NEITHER: [Tab; 4] = [Tab::Buttons, Tab::Pointers, Tab::Motion, Tab::Hardware];

/// A slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Mouse,
    Touchpad,
    TrackPoint,
    /// To the right, the two clicks have to be closer together.
    DoubleClick,
}

impl Slider {
    pub const ALL: [Slider; 4] = [
        Slider::Mouse,
        Slider::Touchpad,
        Slider::TrackPoint,
        Slider::DoubleClick,
    ];

    fn key(self) -> &'static str {
        match self {
            Slider::Mouse => "mouse.speed",
            Slider::Touchpad => "touchpad.speed",
            Slider::TrackPoint => "trackpoint.speed",
            Slider::DoubleClick => "mouse.double-click",
        }
    }

    /// The slowest, the fastest and the step between two places.
    pub fn range(self) -> (i32, i32, i32) {
        match self {
            // The other way round, because fewer milliseconds are faster.
            Slider::DoubleClick => (
                -(*DOUBLE_CLICKS.end() as i32),
                -(*DOUBLE_CLICKS.start() as i32),
                50,
            ),
            _ => (*SPEEDS.start(), *SPEEDS.end(), 1),
        }
    }

    fn of(self, setup: &Setup) -> i32 {
        match self {
            Slider::Mouse => setup.mouse.speed,
            Slider::Touchpad => setup.touchpad.speed,
            Slider::TrackPoint => setup.trackpoint.speed,
            Slider::DoubleClick => -(setup.mouse.double_click as i32),
        }
    }

    /// What a screen reader says about a place.
    pub fn words(self, at: i32) -> String {
        match (self, at) {
            (Slider::DoubleClick, at) => format!("{} milliseconds", -at),
            (_, 0) => "0".into(),
            (_, at) => format!("{at:+}"),
        }
    }
}

pub enum Msg {
    Follows(Result<watch::Receiver<Vec<Device>>, Fault>),
    Plugged(Vec<Device>),
}

pub struct Mouse {
    system: Arc<dyn System>,
    visible: bool,
    starting: bool,
    follows: Option<Watch>,
    devices: Vec<Device>,
    has_touchpad: bool,
    has_trackpoint: bool,
    /// The ID of the device that is chosen on the tab Hardware.
    chosen: Option<String>,
    /// The slider that moves right now.
    moves: Option<(Slider, i32)>,
    /// The lights in the houses are on.
    pub lights: bool,
    /// Which one of the pointers is chosen on their tab.
    pub pointer: usize,
}

impl Mouse {
    pub fn new(system: Arc<dyn System>) -> Mouse {
        Mouse {
            system,
            visible: false,
            starting: false,
            follows: None,
            devices: Vec::new(),
            // Until it is known, it is as it was the last time.
            has_touchpad: true,
            has_trackpoint: true,
            chosen: None,
            moves: None,
            lights: false,
            pointer: 0,
        }
    }

    // What there is to see.

    pub fn tabs(&self) -> &'static [Tab] {
        match (self.has_touchpad, self.has_trackpoint) {
            (true, true) => &BOTH,
            (true, false) => &TOUCHPAD,
            (false, true) => &TRACKPOINT,
            (false, false) => &NEITHER,
        }
    }

    pub fn has_touchpad(&self) -> bool {
        self.has_touchpad
    }

    pub fn has_trackpoint(&self) -> bool {
        self.has_trackpoint
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// Nothing else moves the pointer than this kind of device, or would if this one were off. The compositor leaves it on then.
    pub fn is_the_last(&self, kind: Pointing, desk: &Desk) -> bool {
        let stick_is_on = desk.setup().is_some_and(|setup| setup.trackpoint.on);
        let moves = |one: &Device| match one.pointing {
            Some(other) if other == kind => false,
            Some(Pointing::Stick) => stick_is_on,
            // It has the last word if both are off.
            Some(Pointing::Touchpad) => true,
            _ => one.pointing.is_some(),
        };
        !self.devices.is_empty() && !self.devices.iter().any(moves)
    }

    /// The number of the device that the tab Hardware says more about.
    pub fn chosen(&self) -> Option<usize> {
        let is_chosen = |one: &Device| Some(&one.id) == self.chosen.as_ref();
        let chosen = self.devices.iter().position(is_chosen);
        chosen.or((!self.devices.is_empty()).then_some(0))
    }

    /// Where a slider is. `None` if nobody knows the profile.
    pub fn at(&self, slider: Slider, desk: &Desk) -> Option<i32> {
        let now = slider.of(desk.setup()?);
        let moved = self.moves.filter(|(moves, _)| *moves == slider);
        Some(moved.map_or(now, |(_, at)| at))
    }

    // What a person does.

    /// What depends on the device counts for this computer, and what the owner is used to for all of them. A computer that has a
    /// value of its own for that keeps one.
    pub fn set(&mut self, key: &str, value: impl Serialize, desk: &Desk, cx: &mut Cx<Msg>) {
        let is_here = setting_for(key).is_some_and(|setting| setting.scope == Scope::Host);
        let reach = match is_here || desk.is_own(key) {
            true => Reach::Here,
            false => Reach::All,
        };
        cx.apply(vec![Change::Set {
            key: key.into(),
            value: serde_json::to_value(value).unwrap_or_default(),
            computers: desk.reach(reach),
        }]);
    }

    /// The knob of a slider moves. Nothing is written before it is let go.
    pub fn slide(&mut self, slider: Slider, to: f64) {
        let (least, most, _) = slider.range();
        self.moves = Some((slider, (to.round() as i32).clamp(least, most)));
    }

    pub fn let_go(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some((slider, at)) = self.moves.take() else {
            return;
        };
        if self.at(slider, desk).is_some_and(|before| before != at) {
            let value = match slider {
                Slider::DoubleClick => -at,
                _ => at,
            };
            self.set(slider.key(), value, desk, cx);
        }
    }

    pub fn choose(&mut self, at: usize) {
        self.chosen = self.devices.get(at).map(|device| device.id.clone());
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        if self.follows.is_none() && !std::mem::replace(&mut self.starting, true) {
            let inputs = self.system.inputs();
            cx.ask(async move { Msg::Follows(inputs.await) });
        }
    }

    fn take(&mut self, mut devices: Vec<Device>) {
        devices.retain(|device| device.pointing.is_some());
        let has = |devices: &[Device], kind| devices.iter().any(|one| one.pointing == Some(kind));
        self.has_touchpad = has(&devices, Pointing::Touchpad);
        self.has_trackpoint = has(&devices, Pointing::Stick);
        if self.has_touchpad {
            // Some touchpads say that they are also a mouse. Nobody has ever seen that one.
            devices.retain(|one| {
                (one.pointing, &one.place) != (Some(Pointing::Mouse), &Place::BuiltIn)
            });
        }
        self.devices = devices;
    }
}

impl Page for Mouse {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "mouse"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.follow(cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.follows = None;
        self.moves = None;
        self.lights = false;
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Follows(Ok(mut inputs)) => {
                self.starting = false;
                if !self.visible {
                    return;
                }
                let now = inputs.borrow_and_update().clone();
                self.take(now);
                self.follows = Some(cx.watch(|tell| async move {
                    while inputs.changed().await.is_ok() {
                        let now = inputs.borrow_and_update().clone();
                        tell.send(Msg::Plugged(now));
                    }
                }));
            }
            Msg::Follows(Err(fault)) => {
                self.starting = false;
                cx.report(fault);
            }
            Msg::Plugged(devices) => self.take(devices),
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let tab = self.tabs().get(self.tab_of(place, desk));
        let id = match (place, tab?) {
            ("buttons", _) => "hand",
            ("motion", _) => "speed",
            ("hardware", _) => "devices",
            ("pointers" | "pointer-size", _) => "pointer-size",
            ("ctrl", _) => "ctrl",
            (
                "touchpad" | "touchpad.speed" | "tap" | "right-button" | "scrolling",
                Tab::Touchpad,
            ) => place,
            ("trackpoint" | "trackpoint.speed" | "middle-button", Tab::TrackPoint) => place,
            ("hand" | "opens" | "double-click", Tab::Buttons) => place,
            ("speed" | "acceleration" | "wheel", Tab::Motion) => place,
            _ => return None,
        };
        Some(format!("settings.mouse.{id}"))
    }

    fn save(&self) -> Value {
        json!({
            "touchpad": self.has_touchpad,
            "trackpoint": self.has_trackpoint,
            "chosen": self.chosen,
        })
    }

    fn restore(&mut self, saved: &Value) {
        let was = |key: &str| saved[key].as_bool().unwrap_or(true);
        if self.follows.is_none() {
            (self.has_touchpad, self.has_trackpoint) = (was("touchpad"), was("trackpoint"));
        }
        self.chosen = saved["chosen"].as_str().map(str::to_owned);
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        match (self.has_touchpad, self.has_trackpoint) {
            (true, true) => &[
                "Buttons",
                "Pointers",
                "Motion",
                "Touchpad",
                "TrackPoint",
                "Hardware",
            ],
            (true, false) => &["Buttons", "Pointers", "Motion", "Touchpad", "Hardware"],
            (false, true) => &["Buttons", "Pointers", "Motion", "TrackPoint", "Hardware"],
            (false, false) => &["Buttons", "Pointers", "Motion", "Hardware"],
        }
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        let tab = match place {
            "motion" | "speed" | "acceleration" | "wheel" => Tab::Motion,
            "touchpad" | "touchpad.speed" | "tap" | "right-button" | "scrolling" => Tab::Touchpad,
            "trackpoint" | "trackpoint.speed" | "middle-button" => Tab::TrackPoint,
            "hardware" | "devices" => Tab::Hardware,
            "pointers" | "pointer-size" | "ctrl" => Tab::Pointers,
            _ => Tab::Buttons,
        };
        let tabs = Mouse::tabs(self);
        tabs.iter().position(|one| *one == tab).unwrap_or(0)
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        let tab = Mouse::tabs(self).get(tab).unwrap_or(&Tab::Hardware);
        view::mouse::view(self, *tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::mouse::event(self, event, desk, cx)
    }
}
