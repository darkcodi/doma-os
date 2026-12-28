//! What the session decides about power: the warnings of an empty battery, what the lid and the keys do, how fast the computer is, and
//! when charging stops.
//!
//! Every decision is in here, without a bus and without a clock, so tests let minutes pass and batteries run empty in no time.
//! [`Power`] is told what is new. Then [`Power::settle`] says what to do about it, and `session.rs` does that.
//!
//! **Sleep at a closed lid is logind's own work,** as it is where no session manager runs. The session only holds logind back while
//! the owner wants something else. So a session manager that hangs or crashes leaves nobody with a hot computer in a bag.
//! **Stay awake** can be such a wish, for as long as it is on, and then the lid is logind's again: if it is closed at that moment, the
//! computer sleeps at once.

use crate::machine::{Code, How, Refusal};
use crate::setup;
use doma_bus::types::{BatteryLevel, BatteryWarning, PowerNow, StaysAwake};
use doma_platform::power::{Battery, Charge, Level, ModeState, PowerState};
use doma_profile::{Percent, PowerAction, PowerMode};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant, SystemTime};

/// How long somebody has to answer before an empty battery puts the computer to sleep or turns it off.
pub const TO_ANSWER: Duration = Duration::from_secs(60);

/// What somebody asks for on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// This power mode for now, until somebody chooses the one of the profile again.
    Mode(PowerMode),
    /// Charge fully this once, or not after all.
    ChargeFully(bool),
    /// **Stay on**, although the battery is nearly empty.
    StayOn,
    /// **Stay awake** until then, or not any longer.
    StayAwake(Option<StaysAwake>),
    /// **Even with the lid closed**, or not.
    ClosedLid(bool),
}

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// `Power` on the bus answers something else from now on.
    Tell,
    /// The battery runs out, and nobody has answered.
    Leave(How),
    /// The lid is closed, and nobody sees anything. Never [`PowerAction::Sleep`].
    Lid(PowerAction),
    LimitCharging(bool),
    Run(PowerMode),
}

/// The lid, as the compositor sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lid {
    /// It is closed, and there is no other display.
    pub alone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Warning {
    ups: bool,
    level: BatteryLevel,
    then: PowerAction,
    /// When that happens.
    due: Option<Instant>,
    /// Somebody stays on.
    answered: bool,
    /// The time was up, and it has happened.
    acted: bool,
    /// How full the battery was then.
    percent: Option<u8>,
}

/// What another session manager has to know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Notes {
    pub for_now: Option<PowerMode>,
    pub charging_fully: bool,
    pub warning: Option<BatteryWarning>,
    pub awake: Option<StaysAwake>,
}

#[derive(Debug)]
pub struct Power {
    /// `None` without a profile. Then nothing happens by itself.
    wishes: Option<setup::Power>,
    /// Whether somebody who comes back has to type the password, plugged in and on battery.
    needs_password: [bool; 2],
    /// `None` until UPower has said something, or was found missing.
    computer: Option<PowerState>,
    modes: ModeState,
    /// `None` if nobody watches it: there is no compositor, or an older one.
    lid: Option<Lid>,
    /// What this closing of the lid has led to already.
    lid_did: Option<PowerAction>,
    /// The mode that somebody has chosen for now, and the one before it, in case the computer refuses.
    for_now: Option<PowerMode>,
    before: Option<PowerMode>,
    charging_fully: bool,
    /// The last one. It stays until the computer is plugged in, so that none comes twice.
    warning: Option<Warning>,
    /// **Stay awake**, and when that ends by itself.
    awake: Option<(StaysAwake, Option<Instant>)>,
    /// What was asked for, so that a computer that refuses isn't asked again and again.
    limit_asked: Option<bool>,
    /// The computer was told once that nobody wants charging to stop early.
    limit_cleared: bool,
    mode_asked: Option<PowerMode>,
    told: (PowerNow, Option<Instant>),
    to_answer: Duration,
}

impl Default for Power {
    fn default() -> Power {
        Power::go_on(Notes::default(), Instant::now(), 0)
    }
}

impl Power {
    /// Goes on from what another session manager knew. `today` is what a clock on the wall says, in seconds since 1970.
    pub fn go_on(notes: Notes, now: Instant, today: i64) -> Power {
        let warning = notes.warning.map(|warning| Warning {
            ups: warning.ups,
            level: warning.level,
            then: warning.then,
            due: warning
                .seconds
                .map(|seconds| now + Duration::from_secs(seconds.into())),
            answered: warning.answered,
            acted: false,
            percent: warning.percent,
        });
        Power {
            wishes: None,
            needs_password: [true; 2],
            computer: None,
            modes: ModeState::default(),
            lid: None,
            lid_did: None,
            for_now: notes.for_now,
            before: None,
            charging_fully: notes.charging_fully,
            warning,
            awake: notes.awake.map(|awake| ends(awake, now, today)),
            limit_asked: None,
            limit_cleared: false,
            mode_asked: None,
            told: (PowerNow::default(), None),
            to_answer: TO_ANSWER,
        }
    }

    pub fn notes(&self, now: Instant) -> Notes {
        let (told, due) = self.answer();
        Notes {
            for_now: self.for_now,
            charging_fully: self.charging_fully,
            warning: told.warning.map(|warning| BatteryWarning {
                seconds: seconds_until(due, now),
                ..warning
            }),
            awake: told.awake,
        }
    }

    /// Another time than a minute. For tests of whole systems and virtual screens.
    pub fn answer_within(&mut self, time: Duration) {
        self.to_answer = time;
    }

    // ---- What is known ----

    /// Without UPower, a computer counts as plugged in.
    pub fn on_battery(&self) -> bool {
        matches!(running_from(self.computer.as_ref()), Some((_, false)))
    }

    /// Also while nobody has said so.
    pub fn has_battery(&self) -> bool {
        let known = self.computer.as_ref().filter(|state| state.available);
        known.is_none_or(|state| state.battery.is_some())
    }

    fn lid_wish(&self) -> Option<PowerAction> {
        if self.awake.is_some_and(|(awake, _)| awake.closed_lid) {
            // The computer goes on, but nobody is there to look after it.
            return Some(match self.needs_password[usize::from(self.on_battery())] {
                true => PowerAction::Lock,
                false => PowerAction::Nothing,
            });
        }
        let wishes = self.wishes.as_ref()?;
        Some(match self.on_battery() {
            true => wishes.lid_on_battery,
            false => wishes.lid,
        })
    }

    /// Whether logind has to leave the lid to the session. `None` while nobody watches it.
    pub fn holds_the_lid(&self) -> Option<bool> {
        self.lid?;
        let wish = self.lid_wish();
        Some(wish.is_some_and(|wish| wish != PowerAction::Sleep))
    }

    /// The same for the key with the moon.
    pub fn holds_the_moon_key(&self) -> bool {
        self.moon_key() != PowerAction::Sleep
    }

    pub fn moon_key(&self) -> PowerAction {
        let wishes = self.wishes.as_ref();
        wishes.map_or(PowerAction::Sleep, |wishes| wishes.moon_key)
    }

    pub fn power_button(&self) -> PowerAction {
        let wishes = self.wishes.as_ref();
        wishes.map_or(PowerAction::Ask, |wishes| wishes.power_button)
    }

    /// Whether the display is darker than somebody has set it. `None` while nobody knows.
    pub fn is_darker(&self) -> Option<bool> {
        let (Some(wishes), Some(_)) = (&self.wishes, &self.computer) else {
            return None;
        };
        Some(wishes.darker && self.on_battery())
    }

    /// When to call [`Power::settle`], if nothing else happens first.
    pub fn deadline(&self) -> Option<Instant> {
        let sleeps = self.awake.and_then(|(_, due)| due);
        self.warning_due().into_iter().chain(sleeps).min()
    }

    fn warning_due(&self) -> Option<Instant> {
        self.warning.and_then(|warning| warning.due)
    }

    /// Whether nothing may happen because nobody is there.
    pub fn stays_awake(&self) -> bool {
        self.awake.is_some()
    }

    /// What `Power` answers, and when what the warning says happens.
    pub fn answer(&self) -> (PowerNow, Option<Instant>) {
        let warning = self.warning.map(|warning| BatteryWarning {
            ups: warning.ups,
            level: warning.level,
            then: warning.then,
            seconds: None,
            // There is nothing to ask any more, either way.
            answered: warning.answered || warning.acted,
            percent: warning.percent,
        });
        let now = PowerNow {
            modes: self.modes.modes.clone(),
            mode: self.modes.now,
            for_now: self.for_now,
            charging_fully: self.charging_fully,
            warning,
            awake: self.awake.map(|(awake, _)| awake),
        };
        (now, self.warning_due())
    }

    // ---- News ----

    /// Whether the password is needed after nobody was there. The profile can turn that off.
    pub fn needs_password(&mut self, plugged_in: bool, on_battery: bool) {
        self.needs_password = [plugged_in, on_battery];
    }

    /// The profile is new or different.
    pub fn set_wishes(&mut self, wishes: Option<setup::Power>, now: Instant) {
        if self.wishes == wishes {
            return;
        }
        self.wishes = wishes;
        (self.limit_asked, self.mode_asked) = (None, None);
        let Some(wishes) = &self.wishes else {
            self.warning = None;
            return;
        };
        if !wishes.stop_charging_at_80 {
            self.charging_fully = false;
        }
        // A warning that shows goes by what counts now.
        let battery = running_from(self.computer.as_ref()).map(|(battery, _)| battery);
        self.warning = self
            .warning
            .filter(|warning| battery.is_none_or(|battery| wishes.reached(warning.level, battery)));
        if let Some(warning) = &mut self.warning
            && warning.then != wishes.then(warning.level)
        {
            warning.then = wishes.then(warning.level);
            // Whoever changes it now gets the whole time for it.
            warning.due = None;
            if warning.then != PowerAction::Nothing && !warning.answered {
                warning.due = Some(now + self.to_answer);
            }
        }
    }

    pub fn computer_is(&mut self, state: PowerState) {
        // UPower starts again. That says nothing about the computer.
        if !state.available && self.computer.is_some() {
            return;
        }
        let was_plugged_in = self.computer.as_ref().map(|before| before.plugged_in);
        let unplugged = was_plugged_in == Some(true) && !state.plugged_in;
        if unplugged || is_full(&state) {
            self.charging_fully = false;
        }
        if was_plugged_in != Some(state.plugged_in) {
            self.limit_asked = None;
        }
        self.computer = Some(state);
    }

    pub fn modes_are(&mut self, modes: ModeState) {
        if modes.modes.is_empty() {
            // Whoever comes back has forgotten it.
            self.mode_asked = None;
        }
        self.modes = modes;
    }

    /// `None`: nobody watches it any more.
    pub fn lid_is(&mut self, lid: Option<Lid>) {
        self.lid = lid;
        if lid.is_none_or(|lid| !lid.alone) {
            self.lid_did = None;
        }
    }

    /// The computer has slept. If it slept because of its battery and is still not plugged in, it asks again: somebody may want to
    /// save something, and in a bag it goes back to sleep. A minute that was cut short by a lid begins again, too.
    pub fn has_woken(&mut self, now: Instant, today: i64) {
        // An hour is over after an hour, also if the computer has slept through some of it.
        self.awake = self.awake.map(|(awake, _)| ends(awake, now, today));
        if let Some(warning) = &mut self.warning
            && (warning.acted || warning.due.is_some())
        {
            warning.acted = false;
            warning.due = Some(now + self.to_answer);
        }
    }

    // ---- What somebody asks for ----

    /// The rest happens in [`Power::settle`]. If that goes wrong, see [`Power::take_back`].
    pub fn ask(&mut self, ask: Ask, now: Instant, today: i64) -> Result<(), Refusal> {
        let refused = |text: &str| Err(Refusal::new(Code::Refused, text));
        let missing = |text: &str| Err(Refusal::new(Code::Unavailable, text));
        match ask {
            Ask::Mode(mode) if !self.modes.modes.contains(&mode) => {
                let title = mode.title();
                missing(&format!("This computer has no power mode \"{title}\"."))
            }
            Ask::Mode(mode) => {
                let own = self.mode_of_the_profile();
                self.before = self.for_now;
                self.for_now = Some(mode).filter(|mode| Some(*mode) != own);
                self.mode_asked = None;
                Ok(())
            }
            Ask::ChargeFully(false) => {
                self.charging_fully = false;
                Ok(())
            }
            Ask::ChargeFully(true) => {
                let state = self.computer.as_ref();
                let stops = self.wishes.as_ref().map(|it| it.stop_charging_at_80);
                if state.is_none_or(|state| state.charge_limit.is_none()) {
                    missing("This computer can't stop charging early, so it always charges fully.")
                } else if stops != Some(true) {
                    refused("Charging doesn't stop early here, so it charges fully anyway.")
                } else if state.is_some_and(is_full) {
                    refused("The battery is full already.")
                } else {
                    self.charging_fully = true;
                    self.limit_asked = None;
                    Ok(())
                }
            }
            Ask::StayOn => match &mut self.warning {
                Some(warning) => {
                    (warning.answered, warning.due) = (true, None);
                    Ok(())
                }
                None => refused("Nothing happens to this computer because of its battery."),
            },
            Ask::StayAwake(awake) => {
                // Another time says nothing about the lid.
                let closed_lid = self.awake.is_some_and(|(before, _)| before.closed_lid);
                self.awake = awake.map(|awake| {
                    let awake = StaysAwake {
                        closed_lid,
                        ..awake
                    };
                    ends(awake, now, today)
                });
                Ok(())
            }
            Ask::ClosedLid(on) => {
                let (awake, due) = self.awake.unzip();
                let awake = StaysAwake::with_closed_lid(awake, on);
                self.awake = awake.map(|awake| (awake, due.flatten()));
                Ok(())
            }
        }
    }

    /// The computer has refused what somebody asked for.
    pub fn take_back(&mut self, ask: Ask) {
        match ask {
            Ask::Mode(_) => self.for_now = self.before,
            Ask::ChargeFully(on) => self.charging_fully = !on,
            Ask::StayOn | Ask::StayAwake(_) | Ask::ClosedLid(_) => {}
        }
    }

    // ---- What follows ----

    pub fn settle(&mut self, now: Instant) -> Vec<Order> {
        let mut orders = Vec::new();
        self.look_at_the_battery(now);
        if let Some(warning) = &mut self.warning
            && warning.due.is_some_and(|due| due <= now)
        {
            (warning.due, warning.acted) = (None, true);
            orders.extend(match warning.then {
                PowerAction::ShutDown => Some(Order::Leave(How::ShutDown)),
                PowerAction::Nothing => None,
                _ => Some(Order::Leave(How::Sleep)),
            });
        }
        self.awake = self
            .awake
            .filter(|(_, due)| due.is_none_or(|due| due > now));
        orders.extend(self.lid_does().map(Order::Lid));
        orders.extend(self.limit().map(Order::LimitCharging));
        orders.extend(self.other_mode().map(Order::Run));
        let answer = self.answer();
        if answer != self.told {
            self.told = answer;
            orders.push(Order::Tell);
        }
        orders
    }

    fn look_at_the_battery(&mut self, now: Instant) {
        let Some((battery, ups)) = running_from(self.computer.as_ref()) else {
            // Plugged in, or there is none. While nobody knows, a warning from before stays.
            if self.computer.is_some() {
                self.warning = None;
            }
            return;
        };
        let Some(wishes) = &self.wishes else {
            return;
        };
        let levels = [
            BatteryLevel::Empty,
            BatteryLevel::NearlyEmpty,
            BatteryLevel::Low,
        ];
        let level = levels
            .into_iter()
            .find(|level| wishes.reached(*level, battery));
        // Each comes once, and an earlier one doesn't come after a later one.
        self.warning = self.warning.filter(|warning| warning.ups == ups);
        let had = self.warning.map(|warning| warning.level);
        if let Some(level) = level.filter(|level| had.is_none_or(|had| had < *level)) {
            let then = wishes.then(level);
            // Once it is empty, UPower turns the computer off by itself, and nobody can say no.
            let waits = then != PowerAction::Nothing && level != BatteryLevel::Empty;
            self.warning = Some(Warning {
                ups,
                level,
                then,
                due: waits.then(|| now + self.to_answer),
                answered: false,
                acted: false,
                percent: Some(battery.percent),
            });
        }
    }

    /// Once for each time that nobody sees anything because of the lid. It can also come later: another display was plugged out, or
    /// the computer runs from its battery now, and something else counts there.
    fn lid_does(&mut self) -> Option<PowerAction> {
        let wish = self.lid_wish()?;
        if !self.lid?.alone || self.lid_did == Some(wish) {
            return None;
        }
        self.lid_did = Some(wish);
        // logind has seen that the lid is closed, and sleeps as soon as nothing holds it back any more.
        (wish != PowerAction::Sleep).then_some(wish)
    }

    fn limit(&mut self) -> Option<bool> {
        let wishes = self.wishes.as_ref()?;
        let limit = self.computer.as_ref()?.charge_limit?;
        let wanted = wishes.stop_charging_at_80 && !self.charging_fully;
        // A laptop remembers a limit that Windows or another Linux has set, and UPower only knows of its own. So it says that none is
        // on while the battery stops at 60% for ever. Told that there is none, it takes away any.
        let is_unsure = !wanted && !self.limit_cleared;
        if limit.on == wanted && !is_unsure || self.limit_asked == Some(wanted) {
            return None;
        }
        self.limit_cleared |= !wanted;
        self.limit_asked = Some(wanted);
        Some(wanted)
    }

    /// What the computer does if it can't do this.
    fn possible(&self, mode: PowerMode) -> Option<PowerMode> {
        let mut modes = [mode, PowerMode::Balanced].into_iter();
        modes.find(|mode| self.modes.modes.contains(mode))
    }

    /// The mode that counts if nobody has chosen another one for now.
    fn mode_of_the_profile(&self) -> Option<PowerMode> {
        let wishes = self.wishes.as_ref()?;
        self.possible(match self.on_battery() {
            true => wishes.mode_on_battery,
            false => wishes.mode,
        })
    }

    /// Only when something else is wanted than before. Other programs may change it meanwhile.
    fn other_mode(&mut self) -> Option<PowerMode> {
        self.computer.as_ref()?;
        let mode = match self.for_now {
            Some(mode) => self.possible(mode),
            None => self.mode_of_the_profile(),
        }?;
        if self.mode_asked == Some(mode) {
            return None;
        }
        self.mode_asked = Some(mode);
        (self.modes.now != Some(mode)).then_some(mode)
    }
}

/// When **Stay awake** ends, on the clock that stands still while the computer sleeps.
fn ends(awake: StaysAwake, now: Instant, today: i64) -> (StaysAwake, Option<Instant>) {
    let left = |until: i64| Duration::from_secs(until.saturating_sub(today).max(0) as u64);
    // Nobody means a year that never comes.
    let due = awake.until.and_then(|until| now.checked_add(left(until)));
    (awake, due)
}

/// The battery or UPS, while the computer runs from it.
fn running_from(computer: Option<&PowerState>) -> Option<(Battery, bool)> {
    let state = computer.filter(|state| state.available && !state.plugged_in)?;
    let ups = state.on_ups();
    let source = if ups { state.ups } else { state.battery };
    source.map(|battery| (battery, ups))
}

/// Really, and not only as full as it may get.
fn is_full(state: &PowerState) -> bool {
    let Some(battery) = state.battery.filter(|_| state.plugged_in) else {
        return false;
    };
    battery.percent == 100 || battery.charge == Charge::Full && battery.percent >= 90
}

/// What a clock on the wall says, in seconds since 1970.
pub fn today() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// Rounded up, so that a minute begins with 60.
pub fn seconds_until(due: Option<Instant>, now: Instant) -> Option<u32> {
    let left = due?.saturating_duration_since(now);
    Some(
        left.as_millis()
            .div_ceil(1000)
            .try_into()
            .unwrap_or(u32::MAX),
    )
}

impl setup::Power {
    fn reached(&self, level: BatteryLevel, battery: Battery) -> bool {
        let at = match level {
            BatteryLevel::Low => self.low_battery,
            BatteryLevel::NearlyEmpty => self.nearly_empty,
            // That is for UPower to say, and no wish changes it.
            BatteryLevel::Empty => return battery.level == Level::Empty,
        };
        matches!(at, Percent::At(at) if battery.percent <= at)
    }

    fn then(&self, level: BatteryLevel) -> PowerAction {
        match level {
            BatteryLevel::Low => self.when_low,
            BatteryLevel::NearlyEmpty => self.when_nearly_empty,
            BatteryLevel::Empty => PowerAction::ShutDown,
        }
    }
}

#[cfg(test)]
mod tests;
