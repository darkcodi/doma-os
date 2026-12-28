//! Power Options, as in Windows 2000: the power schemes, the alarms, the power meter, and what lid and buttons do.
//!
//! What counts is in the profile, and every click changes it at once. A [scheme](doma_profile::SCHEMES) only lends its values.
//! What the batteries say comes from UPower, and what counts for the moment from the session manager. A computer without a
//! battery or a lid has nothing about them here.

mod words;

use super::devices::system::System;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_bus::types::{PowerNow, StaysAwake};
use doma_platform::power::{Battery, PowerControl, PowerState};
use doma_profile::{
    Change, Computers, Minutes, NamedScheme, Percent, PowerAction, SCHEMES, SchemeValues, Setup,
    Speed,
};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub use words::{Alarmed, OneShown};

/// The tabs. Without a battery, only the first and the last one are there, and a number that is too large leads to the last.
pub const SCHEMES_TAB: usize = 0;
pub const ALARMS_TAB: usize = 1;
pub const METER_TAB: usize = 2;
pub const ADVANCED_TAB: usize = 3;
const TABS: [&str; 4] = ["Power Schemes", "Alarms", "Power Meter", "Advanced"];

/// The windows of the page.
pub const SAVE_AS: &str = "power.save-as";
pub const DELETE: &str = "power.delete";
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

/// Below that, no alarm ever comes: at 2% the system turns the computer off, see `nix/modules/power.nix`.
const LEAST: u8 = 3;

/// What schemes that come with Doma are called on a computer without a battery. The profile has one name for each.
const WITHOUT_BATTERY: [(&str, &str); 2] = [("Laptop", "Normal"), ("Battery saver", "Power saver")];

/// The two columns of a scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    PluggedIn,
    OnBattery,
}

/// One line of a scheme, with its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum New {
    DisplaysOff(Minutes),
    Sleep(Minutes),
    Speed(Speed),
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

/// What the page has open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Open {
    /// The name for a scheme, as far as it is typed.
    SaveAs(String),
    /// Whether to delete the scheme with this name.
    Delete(String),
    Action(Alarm),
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
    /// A scheme was kept under a name of its own.
    Saved(String, Result<(), Fault>),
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
    /// The scheme that was chosen last. Several can have the same values.
    chosen: Option<String>,
    /// **Show each battery**.
    pub each: bool,
    open: Option<Open>,
    /// Why the scheme isn't saved.
    refused: Option<String>,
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
            chosen: None,
            each: true,
            open: None,
            refused: None,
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

    pub fn schemes(&self, desk: &Desk) -> Vec<NamedScheme> {
        desk.setup().map_or_else(Vec::new, doma_profile::schemes)
    }

    /// The scheme whose values count, or `None` if somebody has set others.
    pub fn scheme(&self, desk: &Desk) -> Option<NamedScheme> {
        doma_profile::scheme_in_force(desk.setup()?, self.chosen.as_deref())
    }

    /// What it is called in the window.
    pub fn title(&self, scheme: &NamedScheme) -> String {
        let here = WITHOUT_BATTERY
            .iter()
            .find(|(name, _)| !self.has_battery && scheme.comes_with_doma && *name == scheme.name);
        here.map_or_else(|| scheme.name.clone(), |(_, title)| (*title).to_owned())
    }

    /// The other way round, for a name that somebody types.
    fn name_of(&self, typed: &str) -> String {
        let here = WITHOUT_BATTERY
            .iter()
            .find(|(_, title)| !self.has_battery && *title == typed);
        here.map_or(typed, |(name, _)| name).to_owned()
    }

    /// Those that come with Doma stay.
    pub fn can_delete(&self, desk: &Desk) -> bool {
        self.scheme(desk)
            .is_some_and(|scheme| !scheme.comes_with_doma)
    }

    pub fn values(&self, when: When, desk: &Desk) -> Option<SchemeValues> {
        let values = doma_profile::values_in_force(desk.setup()?);
        Some(match when {
            When::PluggedIn => values.plugged_in,
            When::OnBattery => values.on_battery,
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

    /// The speeds that this computer has. If there is nothing to choose, none.
    pub fn speeds(&self, now: Speed) -> Vec<Speed> {
        if self.now.speeds.len() < 2 {
            return Vec::new();
        }
        let has = |speed: &Speed| self.now.speeds.contains(speed) || *speed == now;
        Speed::ALL.into_iter().filter(has).collect()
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
        match self.open {
            Some(Open::Action(alarm)) => Some(alarm),
            _ => None,
        }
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

    /// Whether **Stay awake** is on, and until when. The times of the schemes don't count meanwhile.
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

    /// The name that is being typed for a scheme.
    pub fn new_name(&self) -> Option<&str> {
        match &self.open {
            Some(Open::SaveAs(name)) => Some(name),
            _ => None,
        }
    }

    /// Why it isn't saved, or that it takes the place of another one.
    pub fn name_note(&self, desk: &Desk) -> Option<(bool, String)> {
        if let Some(why) = &self.refused {
            return Some((true, why.clone()));
        }
        let name = self.new_name()?.trim();
        let known = self.name_of(name);
        let same = self.schemes(desk).into_iter().any(|one| one.name == known);
        same.then(|| {
            let words = format!("There is a scheme “{name}” already. This one takes its place.");
            (false, words)
        })
    }

    /// The scheme that is about to be deleted.
    pub fn leaves(&self) -> Option<&str> {
        match &self.open {
            Some(Open::Delete(name)) => Some(name),
            _ => None,
        }
    }

    // What a person does.

    /// All of these settings belong to one computer.
    fn set(key: &str, value: impl Serialize, desk: &Desk) -> Change {
        Change::Set {
            key: key.into(),
            value: serde_json::to_value(value).unwrap_or_default(),
            computers: desk.reach(Reach::Here),
        }
    }

    pub fn choose_scheme(&mut self, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(scheme) = self.schemes(desk).into_iter().nth(at) {
            cx.apply(doma_profile::choose(
                &scheme.scheme,
                &desk.reach(Reach::Here),
            ));
            self.chosen = Some(scheme.name);
        }
    }

    /// Changes a value. It belongs to the scheme that shows, if one does.
    pub fn change(&mut self, when: When, new: New, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(setup) = desk.setup() else { return };
        let before = doma_profile::values_in_force(setup);
        let mut values = before;
        let column = match when {
            When::PluggedIn => &mut values.plugged_in,
            When::OnBattery => &mut values.on_battery,
        };
        match new {
            New::DisplaysOff(minutes) => column.displays_off = minutes,
            New::Sleep(minutes) => column.sleep = minutes,
            New::Speed(speed) => column.speed = speed,
        }
        if values == before {
            return;
        }
        let (away, power) = match when {
            When::PluggedIn => ("away", "power"),
            When::OnBattery => ("away-on-battery", "power-on-battery"),
        };
        let mut changes = vec![match new {
            New::DisplaysOff(minutes) => Self::set(&format!("{away}.displays-off"), minutes, desk),
            New::Sleep(minutes) => Self::set(&format!("{away}.sleep"), minutes, desk),
            New::Speed(speed) => Self::set(&format!("{power}.speed"), speed, desk),
        }];
        if let Some(scheme) = self.scheme(desk) {
            // Only here, as the time itself. The other computers would have a name for their times that means others.
            let (name, here) = (&scheme.name, desk.reach(Reach::Here));
            let is_here = !desk.several() || Self::is_only_here(name, desk);
            let first = SCHEMES.iter().find(|(first, _)| first == name);
            changes.extend(match first {
                Some((_, first)) if *first == values && !scheme.is_own => None,
                // As it came with Doma, so the profile needs to say nothing about it.
                Some((_, first)) if *first == values && is_here => {
                    Some(doma_profile::delete_scheme(name, here))
                }
                _ => Some(doma_profile::save_scheme(name, &values, here)),
            });
            // Another one may have the same values now.
            self.chosen = Some(scheme.name);
        }
        cx.apply(changes);
    }

    pub fn ask_for_name(&mut self, desk: &Desk) {
        let scheme = self.scheme(desk).filter(|scheme| !scheme.comes_with_doma);
        self.refused = None;
        self.open = Some(Open::SaveAs(
            scheme.map_or_else(String::new, |scheme| scheme.name),
        ));
    }

    pub fn type_name(&mut self, name: String) {
        self.refused = None;
        if let Some(Open::SaveAs(typed)) = &mut self.open {
            *typed = name;
        }
    }

    /// Whether this computer has values of its own for a scheme.
    fn is_only_here(name: &str, desk: &Desk) -> bool {
        desk.is_own(&format!("power-schemes.{name}"))
    }

    /// Takes them away, so that what is next is for all computers.
    fn same_as_others(name: &str, desk: &Desk) -> Option<Change> {
        Self::is_only_here(name, desk)
            .then(|| doma_profile::delete_scheme(name, desk.reach(Reach::Here)))
    }

    /// Keeps what counts now under the name that was typed, for all computers.
    pub fn save_as(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let name = self.name_of(self.new_name().unwrap_or_default().trim());
        let Some(setup) = desk.setup().filter(|_| !name.is_empty()) else {
            return;
        };
        let values = doma_profile::values_in_force(setup);
        let save = doma_profile::save_scheme(&name, &values, Computers::All);
        let changes = Self::same_as_others(&name, desk).into_iter().chain([save]);
        cx.apply_then(changes.collect(), move |result| {
            Msg::Saved(name.clone(), result)
        });
    }

    pub fn ask_to_delete(&mut self, desk: &Desk) {
        if self.can_delete(desk) {
            self.open = self.scheme(desk).map(|scheme| Open::Delete(scheme.name));
        }
    }

    /// Only its name goes. What counts on this computer stays as it is.
    pub fn delete(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(Open::Delete(name)) = self.open.take() {
            let delete = doma_profile::delete_scheme(&name, Computers::All);
            let changes = Self::same_as_others(&name, desk)
                .into_iter()
                .chain([delete]);
            cx.apply(changes.collect());
            self.chosen = None;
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
        self.open = Some(Open::Action(alarm));
    }

    pub fn set_action(&mut self, action: PowerAction, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(alarm) = self.alarm() {
            cx.apply(vec![Self::set(alarm.keys().1, action, desk)]);
        }
    }

    pub fn close_window(&mut self) {
        self.open = None;
        self.refused = None;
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
                    Msg::Ready(power.map(|power| Parts {
                        power,
                        control: control.ok(),
                    }))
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
            Msg::Saved(name, Ok(())) => {
                self.chosen = Some(name);
                if self.new_name().is_some() {
                    self.close_window();
                }
            }
            Msg::Saved(_, Err(fault)) => self.refused = Some(fault.text),
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let id = match place {
            "scheme" | "awake" | "displays-off" | "sleep" | "power-button" | "moon-key" => place,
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
            "scheme": self.chosen,
            "each": self.each,
        })
    }

    fn restore(&mut self, saved: &Value) {
        let was = |key: &str| saved[key].as_bool().unwrap_or(true);
        if !self.known {
            (self.has_battery, self.has_lid) = (was("battery"), was("lid"));
        }
        self.each = was("each");
        self.chosen = saved["scheme"].as_str().map(str::to_owned);
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        match self.has_battery {
            true => &TABS,
            false => &["Power Schemes", "Advanced"],
        }
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        match place {
            "lid" | "power-button" | "moon-key" | "darker" => ADVANCED_TAB,
            "level" | "stop-charging" if self.has_battery => METER_TAB,
            "low" | "nearly-empty" if self.has_battery => ALARMS_TAB,
            _ => SCHEMES_TAB,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, _: &ViewCx) -> View {
        let tab = match (self.has_battery, tab) {
            (false, 1) => ADVANCED_TAB,
            (_, tab) => tab,
        };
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
