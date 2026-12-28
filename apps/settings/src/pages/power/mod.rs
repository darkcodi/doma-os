//! Power Options, after Windows 2000: the power mode and the times, the alarms, the power meter, and what lid and buttons do.
//!
//! What counts is in the profile, and every click changes it at once.
//! What the batteries say comes from UPower, and what counts for the moment from the session manager. A computer without a
//! battery or a lid has nothing about them here.

mod words;

use super::devices::system::System;
use crate::desk::Desk;
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_bus::types::{PowerNow, StaysAwake};
use doma_platform::power::{Battery, PowerControl, PowerState};
use doma_profile::{Change, Minutes, Percent, PowerAction, PowerMode, Setup};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

pub use words::{Alarmed, OneShown};

/// The four tabs of a laptop. A UPS has its own tab just before Advanced.
pub const MODE_TAB: usize = 0;
pub const ALARMS_TAB: usize = 1;
pub const METER_TAB: usize = 2;
pub const ADVANCED_TAB: usize = 3;
const TABS: [&str; 4] = ["Power Mode", "Alarms", "Power Meter", "Advanced"];

/// The window of the page.
pub const ACTION: &str = "power.alarm-action";

/// After how long something can happen. One that isn't among them, from the command or another computer, joins them.
const TIMES: [Minutes; 13] = [
    Minutes::After(1),
    Minutes::After(2),
    Minutes::After(3),
    Minutes::After(5),
    Minutes::After(10),
    Minutes::After(15),
    Minutes::After(20),
    Minutes::After(30),
    Minutes::After(45),
    Minutes::After(60),
    Minutes::After(120),
    Minutes::After(300),
    Minutes::Never,
];

/// How long the session manager has to say what it knows, before the page goes on without it.
const TO_ANSWER: Duration = Duration::from_millis(500);

/// Below that, no alarm ever comes: at 2% the system turns the computer off, see `nix/modules/power.nix`.
const LEAST: u8 = 3;

/// The two columns of the first tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    PluggedIn,
    OnBattery,
}

/// What counts in one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values {
    pub mode: PowerMode,
    pub displays_off: Minutes,
    pub sleep: Minutes,
}

/// One of these with its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum New {
    Mode(PowerMode),
    DisplaysOff(Minutes),
    Sleep(Minutes),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alarm {
    Low,
    NearlyEmpty,
}

impl Alarm {
    pub const ALL: [Alarm; 2] = [Alarm::Low, Alarm::NearlyEmpty];

    /// In the IDs of its controls.
    pub fn id(self) -> &'static str {
        match self {
            Alarm::Low => "low",
            Alarm::NearlyEmpty => "nearly-empty",
        }
    }

    /// The end of its slider.
    pub fn most(self) -> u8 {
        match self {
            Alarm::Low => 50,
            Alarm::NearlyEmpty => 20,
        }
    }

    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Alarm::Low => ("power.low-battery", "power.when-low"),
            Alarm::NearlyEmpty => ("power.nearly-empty", "power.when-nearly-empty"),
        }
    }

    fn of(self, setup: &Setup) -> (Percent, PowerAction) {
        let power = &setup.power;
        match self {
            Alarm::Low => (power.low_battery, power.when_low),
            Alarm::NearlyEmpty => (power.nearly_empty, power.when_nearly_empty),
        }
    }

    /// Where it is if it has been off for as long as anybody knows.
    fn first(self) -> u8 {
        match self {
            Alarm::Low => 10,
            Alarm::NearlyEmpty => 5,
        }
    }
}

/// Whoever knows about power on this computer.
pub struct Parts {
    power: Arc<dyn doma_platform::power::Power>,
    /// `None` if nobody answers for the session.
    control: Option<Arc<dyn PowerControl>>,
}

pub enum Msg {
    Ready(Result<Parts, Fault>),
    State(Box<PowerState>),
    Now(PowerNow),
    /// Charging fully or staying awake was asked for.
    Asked(Result<(), String>),
}

pub struct Power {
    system: Arc<dyn System>,
    parts: Option<Parts>,
    starting: bool,
    visible: bool,
    follows: Vec<Watch>,
    state: PowerState,
    now: PowerNow,
    /// The computer has said what it has. Until then it is as it was the last time.
    known: bool,
    has_battery: bool,
    has_lid: bool,
    /// **Show each battery**.
    pub each: bool,
    /// The alarm whose window is open.
    open: Option<Alarm>,
    /// The alarm whose slider moves right now.
    moves: Option<(Alarm, u8)>,
    /// Where the sliders were before their alarms were switched off.
    before: [Option<u8>; 2],
}

impl Power {
    pub fn new(system: Arc<dyn System>) -> Power {
        Power {
            system,
            parts: None,
            starting: false,
            visible: false,
            follows: Vec::new(),
            state: PowerState::default(),
            now: PowerNow::default(),
            known: false,
            has_battery: true,
            has_lid: true,
            each: true,
            open: None,
            moves: None,
            before: [None; 2],
        }
    }

    // What there is to see.

    pub fn has_battery(&self) -> bool {
        self.has_battery
    }

    pub fn has_lid(&self) -> bool {
        self.has_lid
    }

    fn battery(&self) -> Option<&Battery> {
        self.state.battery.as_ref()
    }

    pub fn values(&self, when: When, desk: &Desk) -> Option<Values> {
        let setup = desk.setup()?;
        Some(match when {
            When::PluggedIn => Values {
                mode: setup.power.mode,
                displays_off: setup.away.displays_off,
                sleep: setup.away.sleep,
            },
            When::OnBattery => Values {
                mode: setup.power_on_battery.mode,
                displays_off: setup.away_on_battery.displays_off,
                sleep: setup.away_on_battery.sleep,
            },
        })
    }

    /// The times to choose from.
    pub fn times(now: Minutes) -> Vec<Minutes> {
        let mut times = TIMES.to_vec();
        if !times.contains(&now) {
            let length = |time: &Minutes| match time {
                Minutes::After(minutes) => *minutes,
                Minutes::Never => u32::MAX,
            };
            times.push(now);
            times.sort_by_key(length);
        }
        times
    }

    /// Whether this computer has a mode. As long as nobody has said so, it does.
    pub fn has_mode(&self, mode: PowerMode) -> bool {
        self.parts.is_none() || self.now.modes.contains(&mode)
    }

    /// Why a mode can't be chosen, or why another one counts than the marked one.
    pub fn mode_note(&self) -> Option<String> {
        self.parts.as_ref()?;
        let is_missing = |mode: &PowerMode| !self.now.modes.contains(mode);
        let missing: Vec<&str> = PowerMode::ALL
            .into_iter()
            .filter(is_missing)
            .map(PowerMode::title)
            .collect();
        if missing.len() == PowerMode::ALL.len() {
            return Some(
                "This computer always runs the same way, so there is no mode to choose.".into(),
            );
        }
        if !missing.is_empty() {
            return Some(format!(
                "This computer has no mode {}.",
                missing.join(" and no mode ")
            ));
        }
        let mode = self.now.for_now?.title();
        Some(format!(
            "{mode} counts until you sign out. It was chosen in the taskbar."
        ))
    }

    /// Whether an alarm is on, and at how many percent. If it is off, the slider stays where it was.
    pub fn level(&self, alarm: Alarm, desk: &Desk) -> Option<(bool, u8)> {
        let (percent, _) = alarm.of(desk.setup()?);
        let moved = self.moves.filter(|(moves, _)| *moves == alarm);
        Some(match (percent, moved) {
            (Percent::At(_), Some((_, percent))) => (true, percent),
            (Percent::At(percent), None) => (true, percent),
            (Percent::Never, _) => {
                let before = self.before[alarm as usize];
                (false, before.unwrap_or(alarm.first()))
            }
        })
    }

    /// The alarm whose window is open.
    pub fn alarm(&self) -> Option<Alarm> {
        self.open
    }

    pub fn action(&self, alarm: Alarm, desk: &Desk) -> Option<PowerAction> {
        Some(alarm.of(desk.setup()?).1)
    }

    /// Where charging stops if somebody wants that. `None` if this computer can't.
    pub fn stops_at(&self) -> Option<u8> {
        Some(self.state.charge_limit?.stops_at)
    }

    pub fn stops_charging(&self, desk: &Desk) -> Option<bool> {
        Some(desk.setup()?.power.stop_charging_at_80)
    }

    pub fn charges_fully(&self) -> bool {
        self.now.charging_fully
    }

    /// Whether **Stay awake** is on, and until when. The times of the profile don't count meanwhile.
    pub fn awake(&self) -> Option<StaysAwake> {
        self.now.awake
    }

    /// Whether somebody answers for the session.
    pub fn has_session(&self) -> bool {
        self.parts
            .as_ref()
            .is_some_and(|parts| parts.control.is_some())
    }

    /// What the lid does, plugged in and on battery.
    pub fn lid(&self, desk: &Desk) -> Option<(PowerAction, PowerAction)> {
        let setup = desk.setup()?;
        Some((setup.power.lid, setup.power_on_battery.lid))
    }

    // What a person does.

    fn set(key: &str, value: impl Serialize, desk: &Desk) -> Change {
        Change::Set {
            key: key.into(),
            value: serde_json::to_value(value).unwrap_or_default(),
            computers: desk.this_computer(),
        }
    }

    pub fn change(&mut self, when: When, new: New, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(before) = self.values(when, desk) else {
            return;
        };
        let (away, power) = match when {
            When::PluggedIn => ("away", "power"),
            When::OnBattery => ("away-on-battery", "power-on-battery"),
        };
        let (key, value, is_new) = match new {
            New::Mode(mode) => (format!("{power}.mode"), json!(mode), mode != before.mode),
            New::DisplaysOff(time) => (
                format!("{away}.displays-off"),
                time.into(),
                time != before.displays_off,
            ),
            New::Sleep(time) => (format!("{away}.sleep"), time.into(), time != before.sleep),
        };
        if is_new {
            cx.apply(vec![Self::set(&key, value, desk)]);
        }
    }

    pub fn switch_alarm(&mut self, alarm: Alarm, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some((_, percent)) = self.level(alarm, desk) else {
            return;
        };
        self.before[alarm as usize] = Some(percent);
        let percent = if on {
            Percent::At(percent)
        } else {
            Percent::Never
        };
        cx.apply(vec![Self::set(alarm.keys().0, percent, desk)]);
    }

    /// The knob of an alarm moves. Nothing is written before it is let go.
    pub fn slide(&mut self, alarm: Alarm, to: f64) {
        let percent = to.round().clamp(f64::from(LEAST), f64::from(alarm.most()));
        let percent = percent as u8;
        self.moves = Some((alarm, percent));
    }

    pub fn let_go(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some((alarm, percent)) = self.moves.take() else {
            return;
        };
        if self.level(alarm, desk) != Some((true, percent)) {
            cx.apply(vec![Self::set(alarm.keys().0, Percent::At(percent), desk)]);
        }
    }

    pub fn show_action(&mut self, alarm: Alarm) {
        self.open = Some(alarm);
    }

    pub fn set_action(&mut self, action: PowerAction, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(alarm) = self.alarm() {
            cx.apply(vec![Self::set(alarm.keys().1, action, desk)]);
        }
    }

    pub fn close_window(&mut self) {
        self.open = None;
    }

    pub fn set_stops_charging(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Self::set("power.stop-charging-at-80", on, desk)]);
    }

    /// Charges fully this once, or stops at 80% again.
    pub fn charge_fully(&mut self, on: bool, cx: &mut Cx<Msg>) {
        let control = self.parts.as_ref().and_then(|parts| parts.control.clone());
        if let Some(control) = control {
            cx.ask(async move {
                let asked = control.charge_fully(on).await;
                Msg::Asked(asked.map_err(|error| error.to_string()))
            });
        }
    }

    /// Until somebody turns it off, or not any longer.
    pub fn stay_awake(&mut self, on: bool, cx: &mut Cx<Msg>) {
        let control = self.parts.as_ref().and_then(|parts| parts.control.clone());
        if let Some(control) = control {
            cx.ask(async move {
                let asked = control.stay_awake(on, 0).await;
                Msg::Asked(asked.map_err(|error| error.to_string()))
            });
        }
    }

    /// The same whether it is plugged in or not.
    pub fn set_lid(&mut self, action: PowerAction, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(
            ["power.lid", "power-on-battery.lid"]
                .map(|key| Self::set(key, action, desk))
                .into(),
        );
    }

    pub fn set_power_button(&mut self, action: PowerAction, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Self::set("power.power-button", action, desk)]);
    }

    pub fn set_moon_key(&mut self, action: PowerAction, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Self::set("power.moon-key", action, desk)]);
    }

    pub fn set_darker(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Self::set("power-on-battery.darker", on, desk)]);
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(parts) = &self.parts else {
            if !std::mem::replace(&mut self.starting, true) {
                let power = self.system.power();
                let control = self.system.power_control();
                cx.ask(async move {
                    let (power, control) = tokio::join!(power, control);
                    let control = control.ok();
                    // The desktop answers at once. Only if it has nothing to say, there is nothing to wait for, and until then the
                    // window would say for a moment that there are no modes.
                    if let Some(control) = &control {
                        let mut now = control.state();
                        let says = now.wait_for(|now| *now != PowerNow::default());
                        let _ = tokio::time::timeout(TO_ANSWER, says).await;
                    }
                    Msg::Ready(power.map(|power| Parts { power, control }))
                });
            }
            return;
        };
        // What is known already is there with the first picture.
        let mut state = parts.power.state();
        let first = state.borrow_and_update().clone();
        let mut follows = vec![cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::State(Box::new(now)));
            }
        })];
        if let Some(control) = &parts.control {
            let mut now = control.state();
            self.now = now.borrow_and_update().clone();
            follows.push(cx.watch(|tell| async move {
                while now.changed().await.is_ok() {
                    let now = now.borrow_and_update().clone();
                    tell.send(Msg::Now(now));
                }
            }));
        }
        self.follows = follows;
        self.take(first);
    }

    fn take(&mut self, state: PowerState) {
        self.known = true;
        self.has_battery = state.available && state.battery.is_some();
        self.has_lid = state.has_lid;
        self.state = state;
        if !self.has_battery && self.alarm().is_some() {
            self.open = None;
        }
    }
}

impl Page for Power {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "power"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.follow(cx);
    }

    fn hide(&mut self) {
        // Out of sight, nobody follows the battery.
        self.visible = false;
        self.follows.clear();
        self.parts = None;
        self.moves = None;
        self.close_window();
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(Ok(parts)) => {
                self.starting = false;
                if self.visible {
                    self.parts = Some(parts);
                    self.follow(cx);
                }
            }
            Msg::Ready(Err(fault)) => {
                self.starting = false;
                cx.report(fault);
            }
            Msg::State(state) => self.take(*state),
            Msg::Now(now) => self.now = now,
            Msg::Asked(Ok(())) => {}
            Msg::Asked(Err(why)) => cx.report(Fault::new(why)),
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let id = match place {
            "mode" => {
                let now = self.values(When::PluggedIn, desk)?.mode;
                return Some(format!("settings.power.mode.{}", now.name()));
            }
            "awake" | "displays-off" | "sleep" | "power-button" | "moon-key" => place,
            "lid" if self.has_lid => place,
            "level" | "stop-charging" | "low" | "nearly-empty" if self.has_battery => match place {
                "level" => "each",
                "low" => "low.on",
                "nearly-empty" => "nearly-empty.on",
                place => place,
            },
            _ => return None,
        };
        Some(format!("settings.power.{id}"))
    }

    fn save(&self) -> Value {
        json!({
            "battery": self.has_battery,
            "lid": self.has_lid,
            "each": self.each,
        })
    }

    fn restore(&mut self, saved: &Value) {
        let was = |key: &str| saved[key].as_bool().unwrap_or(true);
        if !self.known {
            (self.has_battery, self.has_lid) = (was("battery"), was("lid"));
        }
        self.each = was("each");
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        match (self.has_battery, self.state.ups.is_some()) {
            (true, true) => &["Power Mode", "Alarms", "Power Meter", "UPS", "Advanced"],
            (true, false) => &TABS,
            (false, true) => &["Power Mode", "UPS", "Advanced"],
            (false, false) => &["Power Mode", "Advanced"],
        }
    }

    fn tab_of(&self, place: &str, desk: &Desk) -> usize {
        match place {
            "lid" | "power-button" | "moon-key" | "darker" => self.tabs(desk).len() - 1,
            "level" | "stop-charging" if self.has_battery => METER_TAB,
            "low" | "nearly-empty" if self.has_battery => ALARMS_TAB,
            _ => MODE_TAB,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, _: &ViewCx) -> View {
        let last = self.tabs(desk).len() - 1;
        if tab == last - 1
            && let Some(ups) = self.state.ups
        {
            let source = if self.state.plugged_in {
                "Mains power"
            } else {
                self.source()
            };
            return view::power::ups(ups, source);
        }
        let tab = if tab >= last { ADVANCED_TAB } else { tab };
        view::power::view(self, tab, desk)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::power::event(self, event, desk, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::power::windows(self)
    }

    fn window_view(&self, _: &str, desk: &Desk, _: &ViewCx) -> View {
        view::power::window(self, desk)
    }
}
