use crate::bus::Bus;
use crate::mock::{Mock, values};
use crate::{PATIENCE, contract, soon, until};
use doma_platform::power::{
    Battery, Charge, ChargeLimit, FakePower, Level, Modes, OneBattery, Power, PowerProfiles,
    PowerState, Turn, UPower,
};
use doma_profile::PowerMode;
use zbus::ObjectPath;

#[async_trait::async_trait]
trait World: Sync {
    fn power(&self) -> &dyn Power;
    async fn battery(&self, battery: Option<Battery>);
    async fn plug(&self, plugged_in: bool);
    async fn stop(&self);
}

contract!(
    a_computer_without_a_battery_is_plugged_in,
    follows_the_battery,
    survives_the_end_of_the_service,
);

fn battery(percent: u8, charge: Charge, minutes: Option<u32>, level: Level) -> Option<Battery> {
    Some(Battery {
        percent,
        charge,
        minutes,
        level,
    })
}

async fn a_computer_without_a_battery_is_plugged_in(world: &dyn World) {
    let state = world.power().state().borrow().clone();
    assert_eq!(
        state,
        PowerState {
            available: true,
            plugged_in: true,
            ..PowerState::default()
        }
    );
}

async fn follows_the_battery(world: &dyn World) {
    let mut state = world.power().state();
    let full = battery(100, Charge::Full, None, Level::Fine);
    world.battery(full).await;
    until(&mut state, |s| s.battery == full && s.plugged_in).await;
    world.plug(false).await;
    for next in [
        battery(82, Charge::Discharging, Some(120), Level::Fine),
        battery(9, Charge::Discharging, Some(15), Level::Low),
        battery(3, Charge::Discharging, None, Level::Critical),
        battery(2, Charge::Discharging, None, Level::Empty),
    ] {
        world.battery(next).await;
        until(&mut state, |s| s.battery == next && !s.plugged_in).await;
    }
    world.plug(true).await;
    for next in [
        battery(4, Charge::Charging, Some(100), Level::Critical),
        battery(80, Charge::Holding, None, Level::Fine),
    ] {
        world.battery(next).await;
        until(&mut state, |s| s.battery == next && s.plugged_in).await;
    }
    world.battery(None).await;
    until(&mut state, |s| s.battery.is_none()).await;
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let mut state = world.power().state();
    world
        .battery(battery(50, Charge::Discharging, None, Level::Fine))
        .await;
    until(&mut state, |s| s.battery.is_some()).await;
    world.stop().await;
    assert_eq!(
        until(&mut state, |s| !s.available).await,
        PowerState::default()
    );
}

struct Fake(FakePower);

impl Fake {
    async fn new() -> Fake {
        Fake(FakePower::new())
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn power(&self) -> &dyn Power {
        &self.0
    }
    async fn battery(&self, battery: Option<Battery>) {
        self.0.battery(battery);
    }
    async fn plug(&self, plugged_in: bool) {
        self.0.plug(plugged_in);
    }
    async fn stop(&self) {
        self.0.stop();
    }
}

// UPower's stand-in. What it shows follows the documentation of its D-Bus interface.

const ROOT: &str = "/org/freedesktop/UPower";
const MANAGER: &str = "org.freedesktop.UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
const SUMMARY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

struct Real {
    bus: Bus,
    mock: Mock,
    power: UPower,
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let mock = Mock::new("org.freedesktop.UPower", None, |call| async move {
            match call.what.as_str() {
                "EnumerateDevices" => {
                    // The summary isn't among them.
                    let all: Vec<ObjectPath<'static>> = call.mock.read(|objects| {
                        let paths = objects.keys().filter(|path| path.contains("/battery_"));
                        paths.map(|path| path.clone().try_into().unwrap()).collect()
                    });
                    call.answer(&all).await;
                }
                "Device.EnableChargeThreshold" => {
                    let on: bool = call.message.body().deserialize().unwrap();
                    let name = "ChargeThresholdEnabled";
                    call.mock.set(&call.path, DEVICE, name, on.into()).await;
                    call.answer(&()).await;
                }
                what => panic!("{what} isn't needed"),
            }
        });
        let root = values([("OnBattery", false.into()), ("LidIsPresent", false.into())]);
        mock.add(ROOT, [(MANAGER, root)]).await;
        let summary = values([
            ("Type", 0u32.into()),
            ("IsPresent", false.into()),
            ("Percentage", 0f64.into()),
            ("State", 0u32.into()),
            ("TimeToEmpty", 0i64.into()),
            ("TimeToFull", 0i64.into()),
            ("WarningLevel", 1u32.into()),
        ]);
        mock.add(SUMMARY, [(DEVICE, summary)]).await;
        mock.start(&bus).await;
        let power = UPower::with_patience(&bus.connect().await, PATIENCE).await;
        Real { bus, mock, power }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn power(&self) -> &dyn Power {
        &self.power
    }
    async fn battery(&self, battery: Option<Battery>) {
        let set = |name, value| self.mock.set(SUMMARY, DEVICE, name, value);
        let Some(battery) = battery else {
            set("IsPresent", false.into()).await;
            return set("Type", 0u32.into()).await;
        };
        let state = match battery.charge {
            Charge::Charging => 1u32,
            Charge::Discharging => 2,
            Charge::Full => 4,
            Charge::Holding => 5,
        };
        let seconds = i64::from(battery.minutes.unwrap_or(0)) * 60;
        let (empty, full) = match battery.charge {
            Charge::Charging => (0, seconds),
            _ => (seconds, 0),
        };
        let level = match battery.level {
            Level::Fine => 1u32,
            Level::Low => 3,
            Level::Critical => 4,
            Level::Empty => 5,
        };
        set("Type", 2u32.into()).await;
        set("IsPresent", true.into()).await;
        set("Percentage", (f64::from(battery.percent) - 0.3).into()).await;
        set("State", state.into()).await;
        set("TimeToEmpty", empty.into()).await;
        set("TimeToFull", full.into()).await;
        set("WarningLevel", level.into()).await;
    }
    async fn plug(&self, plugged_in: bool) {
        self.mock
            .set(ROOT, MANAGER, "OnBattery", (!plugged_in).into())
            .await;
    }
    async fn stop(&self) {
        self.mock.stop().await;
    }
}

impl Real {
    /// A battery of the laptop is there from now on. `state` is a number of UPower.
    async fn put_in(&self, id: &str, percent: f64, state: u32, health: f64) {
        let path = path_of(id);
        let battery = values([
            ("NativePath", id.into()),
            ("Type", 2u32.into()),
            ("PowerSupply", true.into()),
            ("IsPresent", true.into()),
            ("Percentage", percent.into()),
            ("State", state.into()),
            ("Capacity", health.into()),
            ("ChargeThresholdSupported", true.into()),
            ("ChargeThresholdEnabled", false.into()),
            ("ChargeStartThreshold", 75u32.into()),
            ("ChargeEndThreshold", 80u32.into()),
        ]);
        self.mock.add(&path, [(DEVICE, battery)]).await;
        let added = ObjectPath::try_from(path).unwrap();
        self.mock.signal(ROOT, MANAGER, "DeviceAdded", &added).await;
    }

    async fn set(&self, id: &str, name: &str, value: zbus::Variant<'_>) {
        self.mock.set(&path_of(id), DEVICE, name, value).await;
    }
}

#[tokio::test]
async fn an_external_ups_is_separate_from_the_computers_battery() {
    soon(async {
        let real = Real::new().await;
        let mut state = real.power.state();
        let set = |name, value| real.mock.set(SUMMARY, DEVICE, name, value);
        set("Type", 3u32.into()).await;
        set("Percentage", 100f64.into()).await;
        set("State", 4u32.into()).await;
        set("IsPresent", true.into()).await;
        let full = battery(100, Charge::Full, None, Level::Fine);
        let desktop = until(&mut state, |s| s.ups == full).await;
        assert!(desktop.plugged_in && desktop.battery.is_none() && desktop.batteries.is_empty());
        real.put_in("BAT0", 100.0, 4, 90.0).await;
        real.put_in("BAT1", 72.0, 2, 90.0).await;
        real.plug(false).await;
        let both = until(&mut state, |s| s.batteries.len() == 2 && !s.plugged_in).await;
        assert!(!both.on_ups());
        assert_eq!(both.battery.unwrap().percent, 72);
        assert_eq!(both.ups, full);

        set("Type", 2u32.into()).await;
        let laptop = until(&mut state, |s| s.battery == full).await;
        assert!(laptop.ups.is_none());
    })
    .await;
}

fn path_of(id: &str) -> String {
    format!("{ROOT}/devices/battery_{id}")
}

fn turns(state: &PowerState) -> Vec<(&str, u8, Turn)> {
    let all = state.batteries.iter();
    all.map(|one| (one.id.as_str(), one.percent, one.turn))
        .collect()
}

#[tokio::test]
async fn each_battery_has_its_turn() {
    soon(async {
        let real = Real::new().await;
        let mut state = real.power.state();
        assert!(state.borrow().batteries.is_empty() && !state.borrow().has_lid);
        // A mouse has a battery, too.
        real.put_in("hidpp_0", 30.0, 2, 0.0).await;
        real.set("hidpp_0", "PowerSupply", false.into()).await;
        real.mock
            .set(ROOT, MANAGER, "LidIsPresent", true.into())
            .await;
        real.plug(false).await;
        real.put_in("BAT1", 46.2, 2, 74.4).await;
        real.put_in("BAT0", 80.0, 5, 91.0).await;
        let there = until(&mut state, |s| s.batteries.len() == 2 && s.has_lid).await;
        let one = |id: &str, percent, turn, health| OneBattery {
            id: id.into(),
            percent,
            turn,
            health: Some(health),
        };
        assert_eq!(
            there.batteries,
            [
                one("BAT0", 80, Turn::Waiting, 91),
                one("BAT1", 46, Turn::InUse, 74)
            ]
        );
        // One runs out, and the other one goes on. Not every battery says that it is empty.
        real.set("BAT1", "Percentage", 0.0.into()).await;
        real.set("BAT1", "State", 0u32.into()).await;
        real.set("BAT0", "State", 2u32.into()).await;
        let now = [("BAT0", 80, Turn::InUse), ("BAT1", 0, Turn::Empty)];
        until(&mut state, |s| turns(s) == now).await;
        // Plugged in, the full one waits for nothing. That is also so if it has as much as it may have.
        real.set("BAT1", "State", 1u32.into()).await;
        real.set("BAT0", "State", 5u32.into()).await;
        real.plug(true).await;
        let now = [("BAT0", 80, Turn::Waiting), ("BAT1", 0, Turn::Charging)];
        until(&mut state, |s| turns(s) == now).await;
        real.set("BAT0", "ChargeThresholdEnabled", true.into())
            .await;
        let now = [("BAT0", 80, Turn::Charged), ("BAT1", 0, Turn::Charging)];
        until(&mut state, |s| turns(s) == now).await;
        // Somebody takes one out.
        real.mock.quietly(|objects| {
            objects.remove(&path_of("BAT1"));
        });
        let gone = ObjectPath::try_from(path_of("BAT1")).unwrap();
        real.mock
            .signal(ROOT, MANAGER, "DeviceRemoved", &gone)
            .await;
        until(&mut state, |s| s.batteries.len() == 1).await;
        // It says nothing about its age.
        real.set("BAT0", "Capacity", 0.0.into()).await;
        until(&mut state, |s| s.batteries[0].health.is_none()).await;
    })
    .await;
}

#[tokio::test]
async fn one_switch_stops_all_batteries_early() {
    soon(async {
        let real = Real::new().await;
        let mut state = real.power.state();
        let refused = real.power.limit_charging(true).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            "Charging less than fully isn't supported here."
        );
        for id in ["BAT0", "BAT1"] {
            real.put_in(id, 50.0, 1, 90.0).await;
        }
        let limit = |on, stops_at| Some(ChargeLimit { on, stops_at });
        until(&mut state, |s| s.charge_limit == limit(false, 80)).await;
        real.power.limit_charging(true).await.unwrap();
        assert_eq!(state.borrow().charge_limit, limit(true, 80));
        // The computer has its own idea of where to stop.
        for id in ["BAT0", "BAT1"] {
            real.set(id, "ChargeEndThreshold", u32::MAX.into()).await;
        }
        real.set("BAT1", "ChargeEndThreshold", 90u32.into()).await;
        until(&mut state, |s| s.charge_limit == limit(true, 90)).await;
        // One of two goes back by itself, for example because it is a new one.
        real.set("BAT1", "ChargeThresholdEnabled", false.into())
            .await;
        until(&mut state, |s| s.charge_limit == limit(false, 90)).await;
        real.mock.fail(
            "org.freedesktop.UPower.GeneralError",
            "failed on setting charging threshold",
        );
        assert!(real.power.limit_charging(false).await.is_err());
        // The other one was asked all the same.
        let on = |id: &str| {
            real.mock
                .get::<bool>(&path_of(id), DEVICE, "ChargeThresholdEnabled")
        };
        assert_eq!((on("BAT0"), on("BAT1")), (Some(true), Some(false)));
    })
    .await;
}

const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
const PROFILES_AT: &str = "/org/freedesktop/UPower/PowerProfiles";

/// power-profiles-daemon's stand-in, as version 0.30 describes itself.
async fn profiles(bus: &Bus, cpu: &'static str, names: &[&'static str]) -> Mock {
    let mock = Mock::new(PROFILES, None, |call| async move {
        assert_eq!(call.what, "Set ActiveProfile");
        let value = call.value();
        call.mock.put(PROFILES_AT, PROFILES, "ActiveProfile", value);
        call.answer(&()).await;
        let now: String = call
            .mock
            .get(PROFILES_AT, PROFILES, "ActiveProfile")
            .unwrap();
        call.mock
            .set(PROFILES_AT, PROFILES, "ActiveProfile", now.into())
            .await;
    });
    let one = |name: &&'static str| {
        std::collections::HashMap::from([
            ("Profile", zbus::Variant::from(*name)),
            ("CpuDriver", cpu.into()),
            ("PlatformDriver", "placeholder".into()),
            ("Driver", "multiple".into()),
        ])
    };
    let all: Vec<_> = names.iter().map(one).collect();
    let service = values([
        ("ActiveProfile", "balanced".into()),
        ("Profiles", all.into()),
    ]);
    mock.add(PROFILES_AT, [(PROFILES, service)]).await;
    mock.start(bus).await;
    mock
}

#[tokio::test]
async fn a_computer_has_the_modes_that_make_a_difference() {
    soon(async {
        let bus = Bus::start();
        let connection = bus.connect().await;
        let modes = PowerProfiles::with_patience(&connection, PATIENCE).await;
        let mut state = modes.state();
        assert!(state.borrow().modes.is_empty());
        assert!(modes.choose(PowerMode::PowerSaver).await.is_err());

        let mock = profiles(&bus, "intel_pstate", &["power-saver", "balanced"]).await;
        let there = until(&mut state, |s| s.now.is_some()).await;
        assert_eq!(there.modes, [PowerMode::PowerSaver, PowerMode::Balanced]);
        assert_eq!(there.now, Some(PowerMode::Balanced));
        modes.choose(PowerMode::PowerSaver).await.unwrap();
        assert_eq!(state.borrow().now, Some(PowerMode::PowerSaver));
        assert_eq!(
            modes
                .choose(PowerMode::Performance)
                .await
                .unwrap_err()
                .to_string(),
            "This computer has no power mode \"Performance\"."
        );
        mock.stop().await;
        until(&mut state, |s| s.modes.is_empty()).await;

        // Names with nothing behind them are no choice.
        let names = ["power-saver", "balanced"];
        let _mock = profiles(&bus, "placeholder", &names).await;
        let modes = PowerProfiles::with_patience(&connection, PATIENCE).await;
        assert!(modes.state().borrow().modes.is_empty());
    })
    .await;
}

#[tokio::test]
async fn wavering_estimates_wake_nobody() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.power.state();
        real.plug(false).await;
        real.battery(battery(70, Charge::Discharging, Some(200), Level::Fine))
            .await;
        until(&mut state, |s| {
            s.battery.is_some_and(|b| b.minutes == Some(200))
        })
        .await;
        for seconds in [11_900i64, 12_100, 11_800] {
            real.mock
                .set(SUMMARY, DEVICE, "TimeToEmpty", seconds.into())
                .await;
        }
        real.mock
            .set(SUMMARY, DEVICE, "UpdateTime", 7u64.into())
            .await;
        real.plug(true).await;
        // The first thing that is new is the plug.
        state.changed().await.unwrap();
        assert!(state.borrow().plugged_in);
        drop(real.bus);
    })
    .await;
}

#[tokio::test]
async fn the_laptop_of_the_pictures_can_stop_charging_early() {
    let power = FakePower::laptop();
    let state = power.state();
    assert_eq!(state.borrow().batteries.len(), 2);
    power.limit_charging(true).await.unwrap();
    assert!(state.borrow().charge_limit.unwrap().on);
    assert_eq!(power.script().calls(), ["limit-charging:on"]);
    let desktop = FakePower::new();
    assert!(desktop.limit_charging(true).await.is_err());
}

mod control {
    use crate::bus::Bus;
    use crate::{soon, until};
    use doma_bus::types::{BatteryLevel, PowerNow};
    use doma_bus::{Error, SESSION};
    use doma_platform::power::{FakePowerControl, PowerControl, SessionPower};
    use doma_profile::PowerMode;
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn the_fake_warns_until_somebody_stays_on() {
        let power = FakePowerControl::new();
        let state = power.state();
        power.warn(BatteryLevel::NearlyEmpty);
        assert_eq!(state.borrow().warning.unwrap().seconds, Some(60));
        power.stay_on().await.unwrap();
        let warning = state.borrow().warning.unwrap();
        assert!(warning.answered && warning.seconds.is_none());
        power.choose_mode(PowerMode::PowerSaver).await.unwrap();
        assert_eq!(state.borrow().for_now, Some(PowerMode::PowerSaver));
        assert_eq!(state.borrow().mode, Some(PowerMode::PowerSaver));
        assert_eq!(power.script().calls(), ["stay-on", "mode:power-saver"]);
    }

    /// A session manager that can change the power mode, and nothing else.
    struct Manager(Arc<Mutex<PowerNow>>);

    #[zbus::interface(name = "os.doma.Session1")]
    impl Manager {
        fn power(&self) -> String {
            serde_json::to_string(&*self.0.lock().unwrap()).unwrap()
        }
        async fn choose_power_mode(
            &self,
            mode: String,
            #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
        ) {
            let mode = PowerMode::ALL.into_iter().find(|one| one.name() == mode);
            self.0.lock().unwrap().for_now = mode;
            Manager::power_changed(&emitter).await.unwrap();
        }
        fn stay_on(&self) -> Result<(), Error> {
            Err(Error::Refused("Nothing warns.".into()))
        }
        #[zbus(signal)]
        async fn power_changed(
            emitter: &zbus::object_server::SignalEmitter<'_>,
        ) -> zbus::Result<()>;
    }

    #[tokio::test]
    async fn it_follows_the_session_manager_that_is_there() {
        soon(async {
            let bus = Bus::start();
            let power = SessionPower::start(&bus.connect().await).await.unwrap();
            let mut state = power.state();
            assert_eq!(*state.borrow(), PowerNow::default());
            assert!(power.choose_mode(PowerMode::PowerSaver).await.is_err());

            let now = PowerNow {
                modes: vec![PowerMode::PowerSaver, PowerMode::Balanced],
                ..PowerNow::default()
            };
            let manager = bus.connect().await;
            let served = Manager(Arc::new(Mutex::new(now)));
            manager
                .object_server()
                .at(SESSION.path, served)
                .await
                .unwrap();
            manager.request_name(SESSION.bus).await.unwrap();
            until(&mut state, |now| now.modes.len() == 2).await;
            power.choose_mode(PowerMode::PowerSaver).await.unwrap();
            let saves = Some(PowerMode::PowerSaver);
            until(&mut state, |now| now.for_now == saves).await;
            let refused = power.stay_on().await.unwrap_err();
            assert_eq!(refused.to_string(), "Nothing warns.");
            // The one before the last update doesn't know it.
            assert!(power.charge_fully(true).await.is_err());
            manager.release_name(SESSION.bus).await.unwrap();
            until(&mut state, |now| *now == PowerNow::default()).await;
        })
        .await;
    }
}
