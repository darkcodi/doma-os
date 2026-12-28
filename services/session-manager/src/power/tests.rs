//! A made-up battery and a clock that this moves.

use super::*;
use crate::setup::Power as Wishes;
use doma_platform::power::ChargeLimit;
use doma_profile::Percent::{At, Never};
use doma_profile::PowerAction::{Lock, Nothing, ShutDown, Sleep};
use doma_profile::PowerMode::{Balanced, Performance, PowerSaver};

const SECOND: Duration = Duration::from_secs(1);

struct World {
    power: Power,
    now: Instant,
    battery: PowerState,
    /// Everything that was ordered, but not that something is new.
    orders: Vec<Order>,
    /// How often something was new for those who show it.
    told: usize,
}

impl World {
    /// A laptop that is plugged in and has a full battery.
    fn new(wishes: Wishes) -> World {
        let mut world = World {
            power: Power::default(),
            now: Instant::now(),
            battery: PowerState {
                available: true,
                plugged_in: true,
                battery: Some(Battery {
                    percent: 100,
                    charge: Charge::Full,
                    minutes: None,
                    level: Level::Fine,
                }),
                ..PowerState::default()
            },
            orders: Vec::new(),
            told: 0,
        };
        world.power.set_wishes(Some(wishes), world.now);
        world.say();
        world
    }

    fn settle(&mut self) {
        for order in self.power.settle(self.now) {
            match order {
                Order::Tell => self.told += 1,
                order => self.orders.push(order),
            }
        }
    }

    fn say(&mut self) {
        self.power.computer_is(self.battery.clone());
        self.settle();
    }

    fn plug(&mut self, plugged_in: bool) {
        self.battery.plugged_in = plugged_in;
        self.battery.battery.as_mut().unwrap().charge = match plugged_in {
            true => Charge::Charging,
            false => Charge::Discharging,
        };
        self.say();
    }

    fn percent(&mut self, percent: u8) {
        let battery = self.battery.battery.as_mut().unwrap();
        battery.percent = percent;
        battery.level = match percent {
            0..=2 => Level::Empty,
            _ => Level::Fine,
        };
        self.say();
    }

    fn wish(&mut self, change: impl FnOnce(&mut Wishes)) {
        let mut wishes = self.power.wishes.clone().unwrap();
        change(&mut wishes);
        self.power.set_wishes(Some(wishes), self.now);
        self.settle();
    }

    /// The clock goes on, and rings when something is due.
    fn pass(&mut self, time: Duration) {
        let end = self.now + time;
        while let Some(due) = self.power.deadline().filter(|due| *due <= end) {
            self.now = due.max(self.now);
            self.settle();
        }
        self.now = end;
        self.settle();
    }

    /// The level that shows, in how many seconds something happens, and whether there is nothing to ask any more.
    fn warning(&self) -> Option<(BatteryLevel, Option<u32>, bool)> {
        let (now, due) = self.power.answer();
        let warning = now.warning?;
        Some((
            warning.level,
            seconds_until(due, self.now),
            warning.answered,
        ))
    }

    fn orders(&mut self) -> Vec<Order> {
        std::mem::take(&mut self.orders)
    }
}

const LOW: BatteryLevel = BatteryLevel::Low;
const EMPTY: BatteryLevel = BatteryLevel::NearlyEmpty;
const GONE: BatteryLevel = BatteryLevel::Empty;
const GOES_TO_SLEEP: [Order; 1] = [Order::Leave(How::Sleep)];

#[test]
fn a_power_cut_keeps_the_ups_warnings() {
    let mut world = World::new(Wishes::default());
    world.battery.ups = world.battery.battery.take();
    world.say();
    assert!(!world.power.has_battery() && !world.power.on_battery());
    world.battery.plugged_in = false;
    world.battery.ups = Some(Battery {
        percent: 5,
        charge: Charge::Discharging,
        minutes: None,
        level: Level::Critical,
    });
    world.say();
    assert!(!world.power.on_battery());
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    assert!(world.power.answer().0.warning.unwrap().ups);
    world.battery.ups.as_mut().unwrap().level = Level::Empty;
    world.say();
    assert_eq!(world.warning(), Some((GONE, None, false)));
    world.battery.plugged_in = true;
    world.say();
    assert_eq!(world.warning(), None);
}

/// Both levels, once each, and a minute after the second one.
#[test]
fn a_battery_runs_empty() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    for percent in (11..100).rev() {
        world.percent(percent);
        assert_eq!(world.warning(), None, "{percent}%");
    }
    world.percent(10);
    assert_eq!(world.warning(), Some((LOW, None, false)));
    let told = world.told;
    // It wavers, and goes on.
    for percent in [11, 10, 9, 8, 7, 6] {
        world.percent(percent);
        world.pass(100 * SECOND);
    }
    assert_eq!(world.told, told, "a warning comes once");
    world.percent(5);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.pass(20 * SECOND);
    world.percent(4);
    assert_eq!(world.warning(), Some((EMPTY, Some(40), false)));
    world.pass(39 * SECOND);
    assert_eq!(world.orders(), []);
    world.pass(SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    // It is on its way to sleep. There is nothing to answer any more, and it isn't asked twice.
    assert_eq!(world.warning(), Some((EMPTY, None, true)));
    world.percent(3);
    world.pass(1000 * SECOND);
    assert_eq!(world.orders(), []);
}

#[test]
fn it_stops_by_itself_when_it_is_plugged_in() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(5);
    world.pass(30 * SECOND);
    world.plug(true);
    assert_eq!(world.warning(), None);
    assert_eq!(world.power.deadline(), None);
    world.pass(1000 * SECOND);
    assert_eq!(world.orders(), []);
    // The next time, everything begins from the start.
    world.plug(false);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.plug(true);
    world.percent(9);
    world.plug(false);
    assert_eq!(world.warning(), Some((LOW, None, false)));
}

#[test]
fn whoever_stays_on_isnt_asked_again() {
    let mut world = World::new(Wishes::default());
    assert!(
        world.power.ask(Ask::StayOn, world.now, 0).is_err(),
        "nothing warns"
    );
    world.plug(false);
    world.percent(5);
    world.pass(59 * SECOND);
    world.power.ask(Ask::StayOn, world.now, 0).unwrap();
    world.settle();
    assert_eq!(world.warning(), Some((EMPTY, None, true)));
    for percent in [4, 3] {
        world.percent(percent);
        world.pass(1000 * SECOND);
    }
    world.power.has_woken(world.now, 0);
    world.pass(1000 * SECOND);
    assert_eq!((world.orders(), world.warning().unwrap().2), (vec![], true));
    // It is really empty, and that is news.
    world.percent(2);
    assert_eq!(world.warning(), Some((GONE, None, false)));
    world.percent(5);
    world.plug(true);
    world.plug(false);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
}

/// It fell asleep with 30% and lay in a drawer for two days. Nobody has seen the first warning, and the second one has its
/// whole minute.
#[test]
fn it_wakes_with_four_percent() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(30);
    world.power.has_woken(world.now, 0);
    world.settle();
    assert_eq!(world.warning(), None);
    world.percent(4);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.pass(60 * SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    // Somebody opens it once more, or something in a bag does.
    world.power.has_woken(world.now, 0);
    world.settle();
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.pass(60 * SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    // Plugged in while it slept.
    world.power.has_woken(world.now, 0);
    world.plug(true);
    world.pass(1000 * SECOND);
    assert_eq!((world.orders(), world.warning()), (vec![], None));
}

/// UPower turns the computer off 20 seconds after that and asks nobody. So nobody is promised a minute or a sleep.
#[test]
fn an_empty_battery_leaves_nothing_to_choose() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(5);
    world.pass(60 * SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    // Some hours later, somebody opens the lid.
    world.power.has_woken(world.now, 0);
    world.percent(2);
    assert_eq!(world.warning(), Some((GONE, None, false)));
    assert_eq!(world.power.answer().0.warning.unwrap().then, ShutDown);
    world.pass(1000 * SECOND);
    assert_eq!(world.orders(), []);
    // They have seen it.
    world.power.ask(Ask::StayOn, world.now, 0).unwrap();
    world.settle();
    world.percent(1);
    world.wish(|wishes| wishes.when_nearly_empty = Nothing);
    assert_eq!(world.warning(), Some((GONE, None, true)));
    world.plug(true);
    assert_eq!(world.warning(), None);
}

#[test]
fn a_lid_that_closes_in_the_middle_of_the_minute_doesnt_use_it_up() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(5);
    world.pass(50 * SECOND);
    world.power.has_woken(world.now, 0);
    world.settle();
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
}

#[test]
fn the_levels_and_what_happens_are_those_of_the_profile() {
    let mut world = World::new(Wishes {
        low_battery: At(20),
        when_low: Sleep,
        nearly_empty: At(3),
        when_nearly_empty: ShutDown,
        ..Wishes::default()
    });
    world.plug(false);
    world.percent(20);
    assert_eq!(world.warning(), Some((LOW, Some(60), false)));
    world.power.ask(Ask::StayOn, world.now, 0).unwrap();
    world.settle();
    world.percent(4);
    assert_eq!(world.warning(), Some((LOW, None, true)));
    // That was the answer for the first one only.
    world.percent(3);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.pass(60 * SECOND);
    assert_eq!(world.orders(), [Order::Leave(How::ShutDown)]);

    let mut world = World::new(Wishes {
        low_battery: Never,
        nearly_empty: Never,
        ..Wishes::default()
    });
    world.plug(false);
    world.percent(3);
    assert_eq!(world.warning(), None);
    // The other way round there is only one.
    world.wish(|wishes| (wishes.low_battery, wishes.nearly_empty) = (At(5), At(8)));
    assert_eq!(world.warning().unwrap().0, EMPTY);
    // Nobody can want no warning of the end.
    world.wish(|wishes| (wishes.low_battery, wishes.nearly_empty) = (Never, Never));
    world.percent(2);
    assert_eq!(world.warning().unwrap().0, GONE);
}

#[test]
fn a_change_in_the_middle_of_the_minute_counts() {
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(5);
    world.pass(50 * SECOND);
    world.wish(|wishes| wishes.when_nearly_empty = ShutDown);
    assert_eq!(world.warning(), Some((EMPTY, Some(60), false)));
    world.wish(|wishes| wishes.when_nearly_empty = Nothing);
    assert_eq!(world.warning(), Some((EMPTY, None, false)));
    world.wish(|wishes| wishes.when_nearly_empty = Sleep);
    world.wish(|wishes| wishes.nearly_empty = At(3));
    // It isn't nearly empty any more, but still low.
    assert_eq!(world.warning(), Some((LOW, None, false)));
    world.pass(1000 * SECOND);
    assert_eq!(world.orders(), []);
}

/// UPower gives one number for both. While one is empty, the other one still has something.
#[test]
fn of_two_batteries_the_sum_counts() {
    use doma_platform::power::{OneBattery, Turn};
    let mut world = World::new(Wishes::default());
    let one = |id: &str, percent, turn| OneBattery {
        id: id.into(),
        percent,
        turn,
        health: None,
    };
    world.battery.batteries = vec![one("BAT0", 0, Turn::Empty), one("BAT1", 60, Turn::InUse)];
    world.plug(false);
    world.percent(33);
    assert_eq!(world.warning(), None);
    world.battery.batteries[1].percent = 9;
    world.percent(5);
    assert_eq!(world.warning().unwrap().0, EMPTY);
}

#[test]
fn a_computer_without_a_battery_never_warns() {
    let mut world = World::new(Wishes::default());
    world.battery = PowerState {
        available: true,
        plugged_in: true,
        ..PowerState::default()
    };
    world.say();
    assert!(!world.power.has_battery() && !world.power.on_battery());
    // UPower says that it runs from a battery that isn't there.
    world.battery.plugged_in = false;
    world.say();
    world.pass(1000 * SECOND);
    assert_eq!((world.orders(), world.warning()), (vec![], None));
    assert!(
        world
            .power
            .ask(Ask::ChargeFully(true), world.now, 0)
            .is_err()
    );
}

#[test]
fn without_a_profile_or_upower_nothing_happens_by_itself() {
    let mut world = World::new(Wishes::default());
    world.power.set_wishes(None, world.now);
    world.plug(false);
    world.percent(1);
    world.power.lid_is(Some(Lid { alone: true }));
    world.pass(1000 * SECOND);
    assert_eq!((world.orders(), world.warning()), (vec![], None));
    assert_eq!(world.power.holds_the_lid(), Some(false));

    // UPower ends for a moment, and the minute goes on.
    let mut world = World::new(Wishes::default());
    world.plug(false);
    world.percent(5);
    world.power.computer_is(PowerState::default());
    world.pass(60 * SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    assert!(world.power.on_battery());

    let mut power = Power::default();
    assert!(power.has_battery(), "nobody has said so yet");
    power.computer_is(PowerState::default());
    assert!(!power.on_battery());
}

fn with_a_lid(wishes: Wishes) -> World {
    let mut world = World::new(wishes);
    world.power.lid_is(Some(Lid { alone: false }));
    world.settle();
    world
}

impl World {
    fn lid(&mut self, alone: bool) -> Vec<Order> {
        self.power.lid_is(Some(Lid { alone }));
        self.settle();
        self.orders()
    }
}

#[test]
fn sleep_at_a_closed_lid_is_left_to_logind() {
    let mut world = with_a_lid(Wishes::default());
    assert_eq!(world.power.holds_the_lid(), Some(false));
    assert_eq!(world.lid(true), []);
}

#[test]
fn the_lid_does_what_it_should_once_for_each_time() {
    for (wish, order) in [
        (Lock, vec![Order::Lid(Lock)]),
        (ShutDown, vec![Order::Lid(ShutDown)]),
        (Nothing, vec![Order::Lid(Nothing)]),
    ] {
        let mut world = with_a_lid(Wishes {
            lid: wish,
            ..Wishes::default()
        });
        assert_eq!(world.power.holds_the_lid(), Some(true));
        assert_eq!(world.lid(true), order);
        world.percent(99);
        assert_eq!(world.lid(true), [], "once");
        // It opens, and closes with another display in place. That one goes later.
        assert_eq!(world.lid(false), []);
        assert_eq!(world.lid(false), []);
        assert_eq!(world.lid(true), order);
    }
}

/// Plugged in, it goes on with a closed lid. Whoever takes it along then doesn't want a hot bag.
#[test]
fn unplugged_with_a_closed_lid_it_does_what_counts_on_battery() {
    let mut world = with_a_lid(Wishes {
        lid: Nothing,
        ..Wishes::default()
    });
    world.lid(true);
    world.plug(false);
    // logind sleeps as soon as nobody holds it back.
    assert_eq!(world.power.holds_the_lid(), Some(false));
    assert_eq!(world.orders(), []);
    world.plug(true);
    world.wish(|wishes| wishes.lid_on_battery = Lock);
    world.plug(false);
    assert_eq!(world.orders().last(), Some(&Order::Lid(Lock)));
    // Without a compositor nobody knows how the lid is.
    world.power.lid_is(None);
    assert_eq!(world.power.holds_the_lid(), None);
}

#[test]
fn only_what_isnt_sleep_is_taken_from_logind() {
    let mut world = World::new(Wishes::default());
    assert!(!world.power.holds_the_moon_key());
    world.wish(|wishes| wishes.moon_key = Nothing);
    assert!(world.power.holds_the_moon_key());
}

fn modes(all: &[PowerMode], now: PowerMode) -> ModeState {
    ModeState {
        modes: all.to_vec(),
        now: Some(now),
    }
}

impl World {
    /// The computer does what it is told.
    fn runs(&mut self) -> Option<PowerMode> {
        self.settle();
        let mode = self.orders().into_iter().find_map(|order| match order {
            Order::Run(mode) => Some(mode),
            _ => None,
        })?;
        let all = self.power.modes.modes.clone();
        self.power.modes_are(modes(&all, mode));
        self.settle();
        Some(mode)
    }
}

#[test]
fn the_mode_follows_the_plug_and_whoever_chooses_one_for_now() {
    let mut world = World::new(Wishes::default());
    let save = Ask::Mode(PowerSaver);
    let refused = world.power.ask(save, world.now, 0).unwrap_err();
    assert_eq!(refused.code, Code::Unavailable);
    world
        .power
        .modes_are(modes(&[Balanced, PowerSaver], Balanced));
    assert_eq!(world.runs(), None, "it is like that already");
    world.plug(false);
    assert_eq!(world.runs(), Some(PowerSaver));
    world.plug(true);
    assert_eq!(world.runs(), Some(Balanced));
    world.power.ask(save, world.now, 0).unwrap();
    assert_eq!(world.runs(), Some(PowerSaver));
    world.plug(false);
    world.plug(true);
    assert_eq!(world.runs(), None, "it saves power until somebody ends it");
    let (now, _) = world.power.answer();
    assert_eq!((now.for_now, now.mode), (Some(PowerSaver), now.for_now));
    // The one of the profile ends it, whichever that is at this moment.
    world.power.ask(Ask::Mode(Balanced), world.now, 0).unwrap();
    assert_eq!(world.runs(), Some(Balanced));
    assert_eq!(world.power.answer().0.for_now, None);
    world.plug(false);
    assert_eq!(world.runs(), Some(PowerSaver));
    world.power.ask(Ask::Mode(Balanced), world.now, 0).unwrap();
    assert_eq!(world.runs(), Some(Balanced));
    assert_eq!(world.power.answer().0.for_now, Some(Balanced));
    world.power.ask(save, world.now, 0).unwrap();
    assert_eq!(world.runs(), Some(PowerSaver));
    world.plug(true);
    assert_eq!(world.runs(), Some(Balanced));
    // Another program has something else in mind. It isn't fought.
    world
        .power
        .modes_are(modes(&[Balanced, PowerSaver], PowerSaver));
    assert_eq!(world.runs(), None);
    // A mode that this computer doesn't have.
    world.wish(|wishes| wishes.mode = Performance);
    assert_eq!(world.runs(), Some(Balanced));
    // The service starts again, and has forgotten everything.
    world.plug(false);
    assert_eq!(world.runs(), Some(PowerSaver));
    world.power.modes_are(ModeState::default());
    assert_eq!(world.runs(), None);
    world
        .power
        .modes_are(modes(&[Balanced, PowerSaver], Balanced));
    assert_eq!(world.runs(), Some(PowerSaver));
    // The computer has refused.
    let other = Ask::Mode(Balanced);
    world.power.ask(other, world.now, 0).unwrap();
    world.power.take_back(other);
    assert_eq!(world.power.answer().0.for_now, None);
}

fn can_stop(on: bool) -> Option<ChargeLimit> {
    Some(ChargeLimit { on, stops_at: 80 })
}

impl World {
    fn limits(&mut self) -> Option<bool> {
        self.settle();
        let on = self.orders().into_iter().find_map(|order| match order {
            Order::LimitCharging(on) => Some(on),
            _ => None,
        })?;
        self.battery.charge_limit = can_stop(on);
        self.say();
        Some(on)
    }
}

#[test]
fn charging_stops_early_except_for_once() {
    let mut world = World::new(Wishes {
        stop_charging_at_80: true,
        ..Wishes::default()
    });
    let refused = world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap_err();
    assert_eq!(refused.code, Code::Unavailable, "this computer can't");
    world.battery.charge_limit = can_stop(false);
    world.percent(60);
    assert_eq!(world.limits(), Some(true));
    world.battery.battery.as_mut().unwrap().charge = Charge::Holding;
    world.percent(80);

    world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap();
    assert_eq!(world.limits(), Some(false));
    assert!(world.power.answer().0.charging_fully);
    // As full as it was allowed to be. That isn't full.
    world.battery.battery.as_mut().unwrap().charge = Charge::Full;
    world.say();
    assert_eq!(world.limits(), None);
    world.battery.battery.as_mut().unwrap().charge = Charge::Charging;
    world.percent(99);
    assert_eq!(world.limits(), None);
    world.percent(100);
    assert_eq!(world.limits(), Some(true));
    assert!(!world.power.answer().0.charging_fully);
    let refused = world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap_err();
    assert_eq!(refused.code, Code::Refused, "it is full");

    // Asked for on battery, it waits for the plug, and ends with the next time that somebody takes it out.
    world.plug(false);
    world.percent(50);
    world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap();
    assert_eq!(world.limits(), Some(false));
    world.plug(true);
    world.percent(70);
    assert_eq!(world.limits(), None);
    world.plug(false);
    assert_eq!(world.limits(), Some(true));
    world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap();
    assert_eq!(world.limits(), Some(false));
    world
        .power
        .ask(Ask::ChargeFully(false), world.now, 0)
        .unwrap();
    assert_eq!(world.limits(), Some(true));

    world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap();
    assert_eq!(world.limits(), Some(false));
    world.wish(|wishes| wishes.stop_charging_at_80 = false);
    assert_eq!(world.limits(), None);
    let refused = world
        .power
        .ask(Ask::ChargeFully(true), world.now, 0)
        .unwrap_err();
    assert_eq!(refused.code, Code::Refused, "it always does");
}

/// Windows or TLP has told the laptop to stop at 60%, and its own controller remembers that. UPower then says where charging stops, and
/// that this is off, because it hasn't done it itself.
#[test]
fn a_limit_of_another_system_goes_if_nobody_wants_one() {
    let mut world = World::new(Wishes::default());
    world.battery.charge_limit = Some(ChargeLimit {
        on: false,
        stops_at: 60,
    });
    for percent in [58, 59, 60] {
        world.percent(percent);
    }
    assert_eq!(world.orders(), [Order::LimitCharging(false)]);
    // Once is enough: what the plug does and what is wished for changes nothing about that.
    world.plug(false);
    world.plug(true);
    assert_eq!(world.orders(), []);
    world.wish(|wishes| wishes.stop_charging_at_80 = true);
    assert_eq!(world.limits(), Some(true));
    world.wish(|wishes| wishes.stop_charging_at_80 = false);
    assert_eq!(world.limits(), Some(false));
}

/// Or it would ask forever, each time that the battery says something.
#[test]
fn a_computer_that_refuses_is_asked_once() {
    let mut world = World::new(Wishes {
        stop_charging_at_80: true,
        ..Wishes::default()
    });
    world.battery.charge_limit = can_stop(false);
    for percent in [60, 61, 62] {
        world.percent(percent);
    }
    assert_eq!(world.orders(), [Order::LimitCharging(true)]);
    // And once more after something has happened that may make a difference.
    world.plug(false);
    world.plug(true);
    let again = world.orders();
    assert_eq!(again, [Order::LimitCharging(true); 2]);
}

#[test]
fn the_display_is_darker_on_battery() {
    let mut power = Power::default();
    assert_eq!(power.is_darker(), None);
    power.set_wishes(Some(Wishes::default()), Instant::now());
    assert_eq!(power.is_darker(), None, "nobody knows");
    let mut world = World::new(Wishes::default());
    assert_eq!(world.power.is_darker(), Some(false));
    world.plug(false);
    assert_eq!(world.power.is_darker(), Some(true));
    world.wish(|wishes| wishes.darker = false);
    assert_eq!(world.power.is_darker(), Some(false));
}

/// Nobody is warned twice because the desktop was replaced in between.
#[test]
fn another_session_manager_goes_on() {
    let mut world = World::new(Wishes::default());
    world
        .power
        .modes_are(modes(&[Balanced, PowerSaver], Balanced));
    let save = Ask::Mode(PowerSaver);
    world.power.ask(save, world.now, 0).unwrap();
    world.plug(false);
    world.percent(5);
    world.pass(20 * SECOND);
    let notes = serde_json::to_string(&world.power.notes(world.now)).unwrap();
    world.power = Power::go_on(serde_json::from_str(&notes).unwrap(), world.now, 0);
    world.power.set_wishes(Some(Wishes::default()), world.now);
    world.settle();
    assert_eq!(world.warning(), Some((EMPTY, Some(40), false)));
    world.percent(4);
    assert_eq!(world.warning(), Some((EMPTY, Some(40), false)));
    assert_eq!(world.power.answer().0.for_now, Some(PowerSaver));
    world.orders();
    world.pass(40 * SECOND);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    // Notes from one that knew nothing of this.
    let old: Notes = serde_json::from_str("{}").unwrap();
    assert_eq!(old, Notes::default());
}

#[test]
fn a_time_awake_is_over_when_it_is_also_if_the_computer_slept() {
    const MINUTE: Duration = Duration::from_secs(60);
    let mut world = World::new(Wishes::default());
    let awake = |world: &World| world.power.answer().0.awake;
    let forever = Some(StaysAwake::default());
    world.told = 0;
    let ask = |world: &mut World, awake: Option<StaysAwake>, today: i64| {
        world.power.ask(Ask::StayAwake(awake), world.now, today)
    };
    ask(&mut world, forever, 1000).unwrap();
    world.settle();
    assert_eq!((awake(&world), world.told), (forever, 1));
    world.pass(600 * MINUTE);
    assert!(world.power.stays_awake() && world.power.deadline().is_none());

    let hour = Some(StaysAwake::since(1000, 60));
    ask(&mut world, hour, 1000).unwrap();
    world.pass(20 * MINUTE);
    // Somebody has closed the lid for half an hour, which only the clock on the wall has noticed.
    world.power.has_woken(world.now, 1000 + 50 * 60);
    world.pass(9 * MINUTE);
    assert_eq!(awake(&world), hour);
    // Another session manager knows when it is over, too.
    let notes = serde_json::to_string(&world.power.notes(world.now)).unwrap();
    let notes = serde_json::from_str(&notes).unwrap();
    world.power = Power::go_on(notes, world.now, 1000 + 59 * 60);
    world.told = 0;
    world.pass(30 * SECOND);
    assert_eq!((awake(&world), world.told), (hour, 1));
    world.pass(30 * SECOND);
    assert_eq!((awake(&world), world.told), (None, 2));

    // A whole day, of which the computer sleeps through the night, and in the evening the desktop is replaced.
    let day = Some(StaysAwake::since(0, 24 * 60));
    ask(&mut world, day, 0).unwrap();
    world.pass(9 * 60 * MINUTE);
    let notes = world.power.notes(world.now);
    assert_eq!(notes.awake, day);
    world.power = Power::go_on(notes, world.now, 9 * 3600);
    world.power.has_woken(world.now, 23 * 3600);
    world.pass(59 * MINUTE);
    assert_eq!(awake(&world), day);
    world.pass(MINUTE);
    assert_eq!(awake(&world), None);

    // An empty battery counts as always.
    ask(&mut world, forever, 0).unwrap();
    world.power.set_wishes(Some(Wishes::default()), world.now);
    world.plug(false);
    world.percent(5);
    world.pass(MINUTE);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
    ask(&mut world, None, 0).unwrap();
    assert!(!world.power.stays_awake());
}

/// The computer goes on with a closed lid for as long as it stays awake, and locks, because nobody is there.
#[test]
fn a_closed_lid_only_locks_while_the_computer_stays_awake() {
    const MINUTE: Duration = Duration::from_secs(60);
    let ask = |world: &mut World, ask: Ask| {
        world.power.ask(ask, world.now, 0).unwrap();
        world.settle();
    };
    let lid = |world: &World| world.power.answer().0.awake.map(|awake| awake.closed_lid);
    for (wish, then) in [
        (Sleep, vec![]),
        // It is locked already.
        (Lock, vec![]),
        (ShutDown, vec![Order::Lid(ShutDown)]),
    ] {
        let mut world = with_a_lid(Wishes {
            lid: wish,
            lid_on_battery: wish,
            ..Wishes::default()
        });
        let held = world.power.holds_the_lid();
        let awake = |minutes| Ask::StayAwake(Some(StaysAwake::since(0, minutes)));
        let done = |world: &mut World| {
            // logind has the lid again, and sees that it is closed.
            assert_eq!(world.power.holds_the_lid(), held);
            assert!(!world.power.stays_awake());
            world.orders()
        };

        // Without the tick, it does what the profile says.
        ask(&mut world, awake(60));
        assert_eq!(
            (lid(&world), world.power.holds_the_lid()),
            (Some(false), held)
        );

        // The tick changes only the lid, and another time only the time.
        world.pass(20 * MINUTE);
        let due = world.power.deadline();
        ask(&mut world, Ask::ClosedLid(true));
        assert_eq!((lid(&world), world.power.deadline()), (Some(true), due));
        ask(&mut world, awake(15));
        assert_eq!(lid(&world), Some(true));
        // With another display, somebody still sees something.
        assert_eq!(world.lid(false), []);
        assert_eq!(world.lid(true), [Order::Lid(Lock)]);
        assert_eq!(world.power.holds_the_lid(), Some(true));
        assert!(world.power.stays_awake());

        // The time ends in a bag.
        world.pass(14 * MINUTE);
        assert_eq!(world.power.holds_the_lid(), Some(true));
        assert_eq!(world.orders(), [], "once");
        world.pass(MINUTE);
        assert_eq!(done(&mut world), then);

        // Somebody ends it in there. It isn't remembered for the next time.
        world.lid(false);
        ask(&mut world, Ask::ClosedLid(true));
        assert_eq!(lid(&world), Some(true));
        assert_eq!(world.power.deadline(), None, "until somebody ends it");
        world.lid(true);
        ask(&mut world, Ask::StayAwake(None));
        assert_eq!(done(&mut world), then);
        ask(&mut world, awake(0));
        assert_eq!(
            (lid(&world), world.power.holds_the_lid()),
            (Some(false), held)
        );

        // Only the tick goes.
        ask(&mut world, Ask::ClosedLid(true));
        world.orders();
        ask(&mut world, Ask::ClosedLid(false));
        assert_eq!(
            (lid(&world), world.power.holds_the_lid()),
            (Some(false), held)
        );
        assert_eq!(world.orders(), then);
        ask(&mut world, Ask::StayAwake(None));
        ask(&mut world, Ask::ClosedLid(false));
        assert_eq!(lid(&world), None, "turning it off begins nothing");
    }
}

#[test]
fn a_closed_lid_locks_once_for_each_time_and_only_where_a_password_is_needed() {
    let awake = |plugged_in, on_battery| {
        let mut world = with_a_lid(Wishes::default());
        world.power.needs_password(plugged_in, on_battery);
        world.power.ask(Ask::ClosedLid(true), world.now, 0).unwrap();
        world.settle();
        world.orders();
        world
    };
    let mut world = awake(true, true);
    for _ in 0..2 {
        assert_eq!(world.lid(true), [Order::Lid(Lock)]);
        assert_eq!(world.lid(true), []);
        assert_eq!(world.lid(false), [], "not when it opens");
    }

    // At the desk no password is needed, and on the train it is.
    let mut world = awake(false, true);
    assert_eq!(world.lid(true), [Order::Lid(Nothing)]);
    assert_eq!(world.power.holds_the_lid(), Some(true));
    world.plug(false);
    world.settle();
    assert_eq!(world.orders().last(), Some(&Order::Lid(Lock)));

    let mut world = awake(false, false);
    assert_eq!(world.lid(true), [Order::Lid(Nothing)]);
    world.plug(false);
    world.settle();
    assert!(!world.orders().contains(&Order::Lid(Lock)));
    assert!(world.power.stays_awake());

    // Whoever has chosen that the lid does nothing has meant it.
    let mut world = with_a_lid(Wishes {
        lid: Nothing,
        ..Wishes::default()
    });
    assert_eq!(world.lid(true), [Order::Lid(Nothing)]);
}

#[test]
fn the_wish_for_the_lid_goes_on_with_another_session_manager_and_ends_during_sleep() {
    let mut world = with_a_lid(Wishes::default());
    world
        .power
        .ask(Ask::StayAwake(Some(StaysAwake::since(0, 60))), world.now, 0)
        .unwrap();
    world.power.ask(Ask::ClosedLid(true), world.now, 0).unwrap();
    let notes = serde_json::to_string(&world.power.notes(world.now)).unwrap();
    world.power = Power::go_on(serde_json::from_str(&notes).unwrap(), world.now, 600);
    world.power.set_wishes(Some(Wishes::default()), world.now);
    assert_eq!(world.power.holds_the_lid(), None, "it goes on being held");
    world.lid(true);
    assert_eq!(world.power.holds_the_lid(), Some(true));
    // One of a version that knew nothing about the lid leaves it to logind.
    let old = r#"{"awake":{"until":3600}}"#;
    let old = Power::go_on(serde_json::from_str(old).unwrap(), world.now, 0);
    assert_eq!(
        old.answer().0.awake.map(|awake| awake.closed_lid),
        Some(false)
    );

    // Its battery has put it to sleep, and it wakes up in the bag after the hour is over.
    world.power.has_woken(world.now, 3600);
    world.settle();
    assert_eq!(world.power.holds_the_lid(), Some(false));
    assert!(!world.power.stays_awake());
}

#[test]
fn an_empty_battery_counts_also_with_a_closed_lid() {
    let mut world = with_a_lid(Wishes::default());
    world.power.ask(Ask::ClosedLid(true), world.now, 0).unwrap();
    world.lid(true);
    world.plug(false);
    world.percent(5);
    world.orders();
    world.pass(TO_ANSWER);
    assert_eq!(world.orders(), GOES_TO_SLEEP);
}
