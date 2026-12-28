use crate::bus::Bus;
use crate::mock::{Mock, values};
use crate::{PATIENCE, contract, until};
use doma_platform::power::{Battery, Charge, FakePower, Level, Power, PowerState, UPower};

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
            panic!("nothing but reading is needed, and not {}", call.what)
        });
        mock.add(ROOT, [(MANAGER, values([("OnBattery", false.into())]))])
            .await;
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
    use doma_profile::Speed;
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
        power.save_power(true).await.unwrap();
        assert!(state.borrow().saving);
        assert_eq!(state.borrow().speed, Some(Speed::SavePower));
        assert_eq!(power.script().calls(), ["stay-on", "save-power:on"]);
    }

    /// A session manager that can save power, and nothing else.
    struct Manager(Arc<Mutex<PowerNow>>);

    #[zbus::interface(name = "os.doma.Session1")]
    impl Manager {
        fn power(&self) -> String {
            serde_json::to_string(&*self.0.lock().unwrap()).unwrap()
        }
        async fn save_power(
            &self,
            on: bool,
            #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
        ) {
            self.0.lock().unwrap().saving = on;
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
            assert!(power.save_power(true).await.is_err());

            let now = PowerNow {
                speeds: vec![Speed::AsNeeded, Speed::SavePower],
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
            until(&mut state, |now| now.speeds.len() == 2).await;
            power.save_power(true).await.unwrap();
            until(&mut state, |now| now.saving).await;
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
