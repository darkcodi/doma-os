//! Date and time: what the clock says, where it has that from, and the time zone.
//!
//! The time zone and the switch for the internet are settings of the profile, and the session manager follows them. The time
//! itself is none: the page hands it to the computer.

pub mod tick;
pub mod typed;
pub mod zones;

use super::devices::system::System;
use super::scope::Scope;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Latest, Page, Watch};
use crate::service::Fault;
use crate::view;
use crate::words;
use doma_platform::region::{Region, RegionState};
use doma_profile::Change;
use doma_toolkit::{Event, Selection, Typed, View, ViewCx};
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use std::sync::Arc;
use std::time::Duration;
use zones::{Zone, Zones};

pub const ZONE: &str = "settings.time.zone";
pub const FIND: &str = "settings.time.find";
pub const AUTOMATIC: &str = "settings.time.automatic";
pub const DATE: &str = "settings.time.date";
pub const CLOCK: &str = "settings.time.clock";

const ZONE_KEY: &str = "system.time-zone";
const AUTOMATIC_KEY: &str = "system.automatic-time";

/// So long the computer has to follow the profile before the page says that it doesn't.
const PATIENCE: Duration = Duration::from_secs(10);

pub enum Msg {
    /// The clock of the computer can be asked from now on.
    Ready(Result<Arc<dyn Region>, Fault>),
    Seen(RegionState),
    Names(Vec<String>),
    Zones(Zones),
    /// Another minute, or somebody has set the clock.
    Minute,
    /// The clock was set, or wasn't.
    Set(u64, Asked, Result<(), String>),
    /// The computer had its time to follow.
    Late(u64),
}

/// What the clock should be set to, and what was in the field then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    to: Timestamp,
    typed: Option<String>,
}

/// A field that shows what is, until somebody types something else.
#[derive(Debug, Default)]
struct Field {
    typed: Option<String>,
    wrong: bool,
}

pub struct DateAndTime {
    pub scope: Scope,
    system: Arc<dyn System>,
    region: Option<Arc<dyn Region>>,
    starting: bool,
    visible: bool,
    follows: Option<Watch>,
    ticks: Option<Watch>,
    seen: RegionState,
    zones: Option<Zones>,
    find: String,
    /// What fits to `find`, as places in `zones`.
    found: Vec<usize>,
    /// The list has shown the zone that counts since the page was opened.
    shown: bool,
    /// The row that letters typed in the list have led to.
    pointed: Option<usize>,
    clock: Field,
    asked: Latest,
    refused: Option<String>,
    waits: Latest,
    late: bool,
    /// The month in the calendar, if it isn't the one of today, and the day the keyboard is at.
    month: Option<Date>,
    day: Option<Date>,
    /// On a virtual screen, where the time stands still, how far it was set.
    ahead: SignedDuration,
}

impl DateAndTime {
    pub fn new(system: Arc<dyn System>) -> DateAndTime {
        DateAndTime {
            scope: Scope::of_these(&[ZONE_KEY, AUTOMATIC_KEY]),
            system,
            region: None,
            starting: false,
            visible: false,
            follows: None,
            ticks: None,
            seen: RegionState::default(),
            zones: None,
            find: String::new(),
            found: Vec::new(),
            shown: false,
            pointed: None,
            clock: Field::default(),
            asked: Latest::default(),
            refused: None,
            waits: Latest::default(),
            late: false,
            month: None,
            day: None,
            ahead: SignedDuration::ZERO,
        }
    }

    // What there is to see.

    /// The time in the zone that the profile has. `None` until that is known.
    pub fn now(&self, desk: &Desk) -> Option<ZonedDateTime> {
        let zone = TimeZone::get(key(desk)?).ok()?;
        let now = desk.now().timestamp().checked_add(self.ahead).ok()?;
        Some(now.to_zoned_datetime(zone))
    }

    /// The zone that the profile has, once the list is there.
    pub fn zone(&self, desk: &Desk) -> Option<&Zone> {
        self.zones.as_ref()?.get(key(desk)?)
    }

    /// `Los Angeles, United States, UTC−8`.
    pub fn zone_words(&self, desk: &Desk) -> String {
        let (Some(zone), Some(now)) = (self.zone(desk), self.now(desk)) else {
            return String::new();
        };
        match zone.area.as_str() {
            "" => zone.city.clone(),
            _ => format!("{}, {}", zone.place(), zones::difference(now.offset())),
        }
    }

    pub fn typed(&self) -> &str {
        &self.find
    }

    /// How many zones the list shows. `None` until they are there.
    pub fn count(&self) -> Option<usize> {
        self.zones.as_ref().map(|_| self.found.len())
    }

    pub fn row(&self, at: usize) -> Option<&Zone> {
        self.zones.as_ref()?.at(*self.found.get(at)?)
    }

    fn row_with(&self, is: impl Fn(&Zone) -> bool) -> Option<usize> {
        (0..self.found.len()).find(|at| self.row(*at).is_some_and(&is))
    }

    /// The row of the zone that counts, and where the keyboard is.
    pub fn selection(&self, desk: &Desk) -> Selection {
        let chosen = self
            .zone(desk)
            .and_then(|zone| self.row_with(|row| row.key == zone.key));
        let mut selection = Selection::maybe(chosen);
        selection.lead = self.pointed.or(selection.lead);
        selection
    }

    /// The row of a city, for tests.
    pub fn row_named(&self, city: &str) -> Option<usize> {
        self.row_with(|zone| zone.city == city || zone.place() == city)
    }

    pub fn automatic(&self, desk: &Desk) -> Option<bool> {
        Some(desk.setup()?.system.automatic_time)
    }

    /// Whether somebody can set the clock now: the profile leaves it to them, and the computer has followed.
    pub fn by_hand(&self, desk: &Desk) -> bool {
        self.automatic(desk) == Some(false)
            && self.region.is_some()
            && self.seen.automatic != Some(true)
    }

    /// `24 December 2026`.
    pub fn date_words(&self, desk: &Desk) -> String {
        let now = self.now(desk);
        now.map_or_else(String::new, |now| words::whole_date(now.date()))
    }

    /// `14:05`, or what was typed.
    pub fn clock_words(&self, desk: &Desk) -> String {
        let now = || self.now(desk).map(|now| hours(now.time()));
        self.clock.typed.clone().or_else(now).unwrap_or_default()
    }

    /// What is wrong with the time that was typed.
    pub fn clock_problem(&self, desk: &Desk) -> Option<String> {
        let now = self.now(desk).filter(|_| self.clock.wrong)?.time();
        Some(format!("Write it like {}", hours(now)))
    }

    /// Why the computer does something else than the page says.
    pub fn problem(&self, desk: &Desk) -> Option<String> {
        if let Some(refused) = &self.refused {
            return Some(refused.clone());
        }
        if !self.late {
            return None;
        }
        let (wanted, automatic) = (key(desk)?, self.automatic(desk)?);
        if let Some(there) = self.seen.time_zone.as_deref().filter(|z| *z != wanted) {
            let city = self.zones.as_ref().and_then(|zones| zones.get(there));
            let city = city.map_or(there, |zone| zone.city.as_str());
            return Some(format!(
                "This computer still uses the time zone of {city}. It didn't follow the change."
            ));
        }
        match (automatic, self.seen.automatic) {
            (true, Some(false)) => Some("The time doesn't come from the internet yet.".into()),
            (false, Some(true)) => Some("The time still comes from the internet.".into()),
            _ => None,
        }
    }

    /// The first day of the month in the calendar.
    pub fn month(&self, desk: &Desk) -> Option<Date> {
        let now = || self.now(desk).map(|now| now.date());
        self.month.or_else(now).map(|day| day.first_of_month())
    }

    /// The day in the calendar that the keyboard is at.
    pub fn day(&self, desk: &Desk) -> Option<Date> {
        let month = self.month(desk)?;
        let today = self.now(desk)?.date();
        let day = self.day.unwrap_or(today);
        Some(match day.first_of_month() == month {
            true => day,
            false => month,
        })
    }

    // What a person does.

    pub fn choose(&mut self, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
        self.pointed = None;
        let Some(zone) = self.row(at).map(|zone| zone.key.clone()) else {
            return;
        };
        if self.zone(desk).is_some_and(|now| now.key == zone) {
            return;
        }
        self.month = None;
        self.change(ZONE_KEY, zone.into(), desk, cx);
    }

    /// `Return` in the field: the first of what was found.
    pub fn choose_first(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if !self.find.trim().is_empty() {
            self.choose(0, desk, cx);
        }
    }

    /// `Return` in the list while it doesn't have the zone that counts: where the letters have led to, or the first.
    pub fn choose_pointed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        match self.pointed {
            Some(at) => self.choose(at, desk, cx),
            None => self.choose_first(desk, cx),
        }
    }

    pub fn search(&mut self, typed: String, desk: &Desk, cx: &mut Cx<Msg>) {
        self.find = typed;
        self.look_up();
        if self.find.trim().is_empty() {
            self.reveal(desk, cx);
        } else if !self.found.is_empty() {
            cx.reveal(ZONE, 0);
        }
    }

    /// Letters typed in the list lead to a city. `Return` chooses it.
    pub fn point_to(&mut self, typed: &Typed, desk: &Desk, cx: &mut Cx<Msg>) {
        let from = self.selection(desk).lead;
        let name = |at: usize| self.row(at).map_or("", |zone| zone.city.as_str());
        if let Some(at) = typed.find(from, self.found.len(), name) {
            self.pointed = Some(at);
            cx.reveal(ZONE, at);
        }
    }

    pub fn set_automatic(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.automatic(desk).is_none_or(|now| now == on) {
            return;
        }
        self.forget_typed();
        self.change(AUTOMATIC_KEY, on.into(), desk, cx);
    }

    pub fn type_clock(&mut self, text: String) {
        self.clock = Field {
            typed: Some(text),
            wrong: false,
        };
    }

    /// `Esc` in the field: what is there again.
    pub fn forget_typed(&mut self) {
        self.clock = Field::default();
        self.refused = None;
    }

    /// `Return` in the field, or the keyboard goes elsewhere.
    pub fn typing_ends(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(now) = self.now(desk).filter(|_| self.by_hand(desk)) else {
            return;
        };
        let time = match &self.clock.typed {
            None => Some(now.time()),
            // It is the minute that shows, and not its beginning.
            Some(text) if *text == hours(now.time()) => Some(now.time()),
            Some(text) => typed::time(text),
        };
        self.clock.wrong = time.is_none();
        let Some(time) = time else { return };
        if time == now.time() {
            return self.forget_typed();
        }
        self.set(now.date(), time, &now, cx);
    }

    /// A day in the calendar.
    pub fn set_date(&mut self, date: Date, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(now) = self.now(desk).filter(|_| self.by_hand(desk)) else {
            return;
        };
        self.go_to_day(date, cx);
        if date != now.date() {
            self.set(date, now.time(), &now, cx);
        }
    }

    /// The keyboard goes to another day, which may be in another month.
    pub fn go_to_day(&mut self, date: Date, cx: &mut Cx<Msg>) {
        self.month = Some(date);
        self.day = Some(date);
        cx.focus(view::time::day_id(date));
    }

    /// Another page of the calendar. The clock stays as it is until somebody chooses a day.
    pub fn turn_to_month(&mut self, year: i16, month: i8) {
        if let Ok(first) = Date::new(year, month, 1) {
            self.month = Some(first);
        }
    }

    fn set(&mut self, date: Date, time: Time, now: &ZonedDateTime, cx: &mut Cx<Msg>) {
        let (Some(region), Ok(to)) = (
            self.region.clone(),
            date.to_datetime(time)
                .to_zoned_datetime(now.time_zone().clone()),
        ) else {
            return;
        };
        self.refused = None;
        let id = self.asked.next();
        let asked = Asked {
            to: to.timestamp(),
            typed: self.clock.typed.clone(),
        };
        cx.ask(async move {
            let result = region.set_time(asked.to).await;
            Msg::Set(id, asked, result.map_err(|error| error.to_string()))
        });
    }

    /// For which computers the changes count.
    pub fn count_for(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        let Some(system) = desk.setup().map(|setup| setup.system.clone()) else {
            return;
        };
        match reach {
            Reach::Here => self.scope.only_here(),
            Reach::All => self.scope.for_all(desk, cx, |key| {
                let value = match key {
                    ZONE_KEY => system.time_zone.clone().into(),
                    AUTOMATIC_KEY => system.automatic_time.into(),
                    _ => return None,
                };
                Some(Change::Set {
                    key: key.into(),
                    value,
                    computers: desk.reach(Reach::All),
                })
            }),
        }
    }

    pub fn same_as_others(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.month = None;
        self.scope.same_as_others(desk, cx);
        self.wait(cx);
    }

    fn change(&mut self, key: &str, value: serde_json::Value, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Change::Set {
            key: key.into(),
            value,
            computers: self.scope.computers(desk),
        }]);
        self.wait(cx);
    }

    /// The computer needs a moment to follow the profile.
    fn wait(&mut self, cx: &mut Cx<Msg>) {
        self.late = false;
        cx.after(PATIENCE, Msg::Late(self.waits.next()));
    }

    fn look_up(&mut self) {
        self.pointed = None;
        let zones = self.zones.as_ref();
        self.found = zones.map_or_else(Vec::new, |zones| zones.find(&self.find));
    }

    fn reveal(&self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(at) = self.selection(desk).lead {
            // With what is around it, and not at the edge. If only a few rows fit, the nearest ones win.
            let last = self.found.len().saturating_sub(1);
            // From below, so that the list begins with a whole row.
            cx.reveal(ZONE, last);
            for by in [2, 1] {
                cx.reveal(ZONE, at.saturating_sub(by));
                cx.reveal(ZONE, (at + by).min(last));
            }
        }
    }

    /// Once, as soon as both the zones and the profile are there. Later, the list stays where the person has it.
    fn show_zone(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if !self.shown && self.zone(desk).is_some() {
            self.shown = true;
            self.reveal(desk, cx);
        }
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(region) = self.region.clone() else {
            if !std::mem::replace(&mut self.starting, true) {
                let region = self.system.region();
                cx.ask(async move { Msg::Ready(region.await) });
            }
            return;
        };
        let mut state = region.state();
        self.follows = Some(cx.watch(|tell| async move {
            loop {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::Seen(now));
                if state.changed().await.is_err() {
                    return;
                }
            }
        }));
        self.look_at_zones(cx);
    }

    /// Each time the page opens or the clock is set: summer time may have begun since.
    fn look_at_zones(&self, cx: &mut Cx<Msg>) {
        if let Some(region) = self.region.clone() {
            cx.ask(async move { Msg::Names(region.time_zones().await.unwrap_or_default()) });
        }
    }

    fn load(&self, names: Vec<String>, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = desk.now().timestamp();
        let now = now.checked_add(self.ahead).unwrap_or(now);
        cx.block(move || Msg::Zones(Zones::load(names, now)));
    }
}

/// The name of the time zone in the profile.
fn key(desk: &Desk) -> Option<&str> {
    Some(desk.setup()?.system.time_zone.as_str())
}

fn hours(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// The day that a key goes to in the calendar.
pub fn day_after(key: doma_toolkit::Key, day: Date) -> Option<Date> {
    use doma_toolkit::Key;
    let by = match key {
        Key::Left => (-1).days(),
        Key::Right => 1.day(),
        Key::Up => (-7).days(),
        Key::Down => 7.days(),
        Key::PageUp => (-1).month(),
        Key::PageDown => 1.month(),
        Key::Home => return Some(day.first_of_month()),
        Key::End => return Some(day.last_of_month()),
        _ => return None,
    };
    day.checked_add(by).ok()
}

impl Page for DateAndTime {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "time"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.follow(cx);
        self.wait(cx);
        if !desk.time_stands_still() {
            let ticks = cx.watch(|tell| tick::minutes(move || tell.send(Msg::Minute)));
            self.ticks = Some(ticks);
        }
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.show_zone(desk, cx);
    }

    /// Whoever types a time and goes to another page means it.
    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.typing_ends(desk, cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.follows = None;
        self.ticks = None;
        self.waits.forget();
        self.late = false;
        self.shown = false;
        self.forget_typed();
        self.month = None;
        self.day = None;
        self.find.clear();
        self.look_up();
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(Ok(region)) => {
                self.region = Some(region);
                if self.visible {
                    self.follow(cx);
                }
            }
            Msg::Ready(Err(fault)) => {
                self.starting = false;
                self.refused = Some(fault.text);
                // The profile can be changed without it.
                self.load(Vec::new(), desk, cx);
            }
            Msg::Seen(state) => {
                let known = self.seen.automatic;
                self.seen = state;
                if known != self.seen.automatic {
                    self.forget_typed();
                }
            }
            Msg::Names(names) => self.load(names, desk, cx),
            Msg::Zones(zones) => {
                self.zones = Some(zones);
                self.look_up();
                self.show_zone(desk, cx);
            }
            // Asking for a view again is all there is to do.
            Msg::Minute => {}
            Msg::Set(id, asked, result) => match result {
                Ok(()) => {
                    if desk.time_stands_still() {
                        self.ahead = asked.to.duration_since(desk.now().timestamp());
                    }
                    if self.clock.typed == asked.typed {
                        self.clock = Field::default();
                    }
                    self.look_at_zones(cx);
                }
                Err(text) if self.asked.is(id) => self.refused = Some(text),
                Err(_) => {}
            },
            Msg::Late(id) => self.late |= self.waits.is(id),
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let id = match place {
            "zone" | "find" => FIND,
            "automatic" => AUTOMATIC,
            "clock" if self.by_hand(desk) => CLOCK,
            "date" if self.by_hand(desk) => return self.day(desk).map(view::time::day_id),
            // There is nothing to set before this is off.
            "clock" | "date" => AUTOMATIC,
            _ => return None,
        };
        Some(id.into())
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        match id {
            FIND => !self.find.is_empty(),
            CLOCK => self.clock.typed.is_some(),
            _ => false,
        }
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["Date and time", "Time zone"]
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        usize::from(matches!(place, "zone" | "find"))
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::time::view(self, tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::time::event(self, event, desk, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        self.row_named(name).filter(|_| list == ZONE)
    }
}

#[cfg(test)]
mod tests;
