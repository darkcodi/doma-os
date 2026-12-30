//! The battery, the lid, the keys for power and the power mode, with made-up services.

use crate::stage::{Heard, Stage};
use crate::{EARLY, LATE};
use doma_bus::types::{BatteryLevel, BatteryWarning, PowerNow};
use doma_profile::{PowerAction, PowerMode};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;

/// Waits until `Power` answers something like this. Asks again only when the session manager says that it is different.
async fn until(stage: &Stage, what: &str, mut fits: impl FnMut(&PowerNow) -> bool) -> PowerNow {
    let session = stage.session().await;
    let mut changes = session.receive_power_changed().await.unwrap();
    let look = async {
        loop {
            let now: PowerNow = serde_json::from_str(&session.power().await.unwrap()).unwrap();
            if fits(&now) {
                return now;
            }
            changes.next().await.unwrap();
        }
    };
    match tokio::time::timeout(Duration::from_secs(20), look).await {
        Ok(now) => now,
        Err(_) => panic!("waited in vain until {what}\n{}", stage.log()),
    }
}

/// A session with these settings for power. Returns its compositor, which has said that the lid is open.
async fn signed_in(stage: &mut Stage, setup: Value) -> (Heard, Heard) {
    stage.build("a", LATE);
    stage.setup(setup);
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage.running("taskbar").await;
    lid(stage, &compositor, false);
    (service, compositor)
}

fn lid(stage: &Stage, compositor: &Heard, closed: bool) {
    stage.say(
        compositor,
        json!({"type": "lid", "closed": closed, "alone": closed}),
    );
}

fn key(stage: &Stage, compositor: &Heard, id: &str) {
    stage.say(compositor, json!({"type": "shortcut", "id": id}));
}

async fn held(stage: &mut Stage, what: &str) {
    let held = stage
        .find(what, |h| h.what == "inhibit" && h.data[0] == what)
        .await;
    assert_eq!(held.data[3], "block");
}

/// Everything that was said before has been read.
async fn settled(stage: &Stage) {
    stage.session().await.parts().await.unwrap();
}

#[tokio::test]
async fn a_new_profile_leaves_the_lid_and_the_moon_to_logind() {
    let mut stage = Stage::new().await;
    let (_, compositor) = signed_in(&mut stage, json!({"power": {}})).await;
    held(&mut stage, "handle-power-key").await;
    // The taskbar can be running before it owns the name that receives the power button.
    stage.named("os.doma.App.taskbar").await;
    lid(&stage, &compositor, true);
    key(&stage, &compositor, "XF86Sleep");
    // The next one is answered after that.
    key(&stage, &compositor, "XF86PowerOff");
    assert_eq!(
        stage.wait("taskbar", "action").await.data["name"],
        "power-button"
    );
    let ours = |h: &Heard| {
        h.what == "suspend"
            || h.what == "inhibit"
                && (h.data[0] == "handle-lid-switch" || h.data[0] == "handle-suspend-key")
    };
    assert!(!stage.has_heard(ours));
}

#[tokio::test]
async fn the_lid_and_the_keys_do_what_the_profile_says() {
    let mut stage = Stage::new().await;
    let setup = |lid: &str, moon: &str, button: &str| {
        json!({"power": {"lid": lid, "moon-key": moon, "power-button": button},
               "power-on-battery": {"lid": "sleep"}})
    };
    let (service, compositor) = signed_in(&mut stage, setup("lock", "nothing", "sleep")).await;
    held(&mut stage, "handle-lid-switch").await;
    held(&mut stage, "handle-suspend-key").await;
    key(&stage, &compositor, "XF86Sleep");
    settled(&stage).await;
    assert!(!stage.has_heard(|h| h.what == "suspend"));
    key(&stage, &compositor, "XF86PowerOff");
    stage.wait("logind", "suspend").await;
    let session = stage.session().await;
    lid(&stage, &compositor, true);
    stage.started("lock").await;
    assert!(session.locked().await.unwrap());

    // Taken along with a closed lid, it sleeps: logind does that once nobody holds it back.
    stage.plug(false).await;
    stage.let_go("handle-lid-switch").await;
    stage.plug(true).await;
    held(&mut stage, "handle-lid-switch").await;
    stage.setup(setup("sleep", "sleep", "nothing"));
    stage.order(&service, json!({"changed": ["power.lid"]}));
    stage.let_go("handle-lid-switch").await;
    stage.let_go("handle-suspend-key").await;

    // The lock screen would ask. This owner doesn't want to be asked.
    let always = |h: &Heard| {
        let list = h.data["line"]["list"].as_array();
        let button = |one: &&Value| one["keys"] == "XF86PowerOff";
        h.what == "set-shortcuts"
            && list.is_some_and(|list| list.iter().find(button).unwrap()["always"] == true)
    };
    stage
        .find("that the button is for the session", always)
        .await;
    stage.rest();
    key(&stage, &compositor, "XF86PowerOff");
    settled(&stage).await;
    assert!(!stage.has_heard(|h| h.what == "power-off" || h.what == "suspend"));
}

/// logind sleeps then, as if there were no session manager.
#[tokio::test]
async fn a_compositor_that_doesnt_know_the_lid_leaves_it_to_logind() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({"power": {"lid": "nothing", "moon-key": "nothing"}}));
    stage.sign_in("a").await;
    stage.started("compositor").await;
    held(&mut stage, "handle-suspend-key").await;
    settled(&stage).await;
    assert!(!stage.has_heard(|h| h.what == "inhibit" && h.data[0] == "handle-lid-switch"));
}

#[tokio::test]
async fn a_battery_that_is_nearly_empty_asks_and_stops_when_it_is_plugged_in() {
    let mut stage = Stage::new().await;
    stage.plug(false).await;
    signed_in(&mut stage, json!({"power": {}, "power-on-battery": {}})).await;
    until(&stage, "it saves power", |now| {
        now.mode == Some(PowerMode::PowerSaver)
    })
    .await;
    stage.battery(10.0).await;
    let low = BatteryWarning {
        ups: false,
        level: BatteryLevel::Low,
        then: PowerAction::Nothing,
        seconds: None,
        answered: false,
        percent: Some(10),
    };
    until(&stage, "it is low", |now| now.warning == Some(low)).await;
    stage.battery(5.2).await;
    let empty = |now: &PowerNow| {
        now.warning
            .is_some_and(|warning| warning.level == BatteryLevel::NearlyEmpty)
    };
    let warning = until(&stage, "it is nearly empty", empty)
        .await
        .warning
        .unwrap();
    assert_eq!(warning.then, PowerAction::Sleep);
    assert!((50..=60).contains(&warning.seconds.unwrap()), "{warning:?}");
    stage.plug(true).await;
    until(&stage, "nothing warns", |now| now.warning.is_none()).await;
    let session = stage.session().await;
    let refused = session.stay_on().await.unwrap_err().to_string();
    assert!(
        refused.contains("Nothing happens to this computer"),
        "{refused}"
    );

    // The next desktop knows that somebody has stayed on.
    stage.plug(false).await;
    until(&stage, "it asks again", empty).await;
    session.stay_on().await.unwrap();
    let answered = |now: &PowerNow| {
        now.warning
            .is_some_and(|warning| warning.answered && warning.seconds.is_none())
    };
    until(&stage, "it is answered", answered).await;
    let b = stage.build("b", LATE);
    session.replace(b.to_str().unwrap()).await.unwrap();
    assert_eq!(stage.manager_from(), "b");
    stage.battery(4.0).await;
    until(&stage, "it is still answered", |now| {
        now.mode.is_some() && answered(now)
    })
    .await;
}

#[tokio::test]
async fn without_an_answer_the_computer_sleeps_whoever_objects() {
    let mut stage = Stage::new().await;
    stage.answer_within = Some(1);
    let blender = ("sleep", "Blender", "It renders", "block", 1000, 1);
    let (what, who, why, mode, user, pid) = blender;
    let blender = (what.into(), who.into(), why.into(), mode.into(), user, pid);
    stage.world.inhibitors.lock().unwrap().push(blender);
    signed_in(&mut stage, json!({"power": {}})).await;
    stage.plug(false).await;
    stage.battery(5.0).await;
    let flags = stage.wait("logind", "suspend").await.data;
    assert_eq!(flags, 16, "SD_LOGIND_SKIP_INHIBITORS");
}

#[tokio::test]
async fn a_mode_is_chosen_for_now_and_a_battery_charged_fully_when_somebody_asks() {
    let mut stage = Stage::new().await;
    let setup = json!({"power": {"stop-charging-at-80": true}});
    signed_in(&mut stage, setup).await;
    assert_eq!(stage.wait("upower", "limit").await.data, true);
    let session = stage.session().await;
    let there = until(&stage, "the modes are known", |now| now.mode.is_some()).await;
    assert_eq!(there.modes, [PowerMode::PowerSaver, PowerMode::Balanced]);

    session.choose_power_mode("power-saver").await.unwrap();
    assert_eq!(stage.wait("modes", "runs").await.data, "power-saver");
    until(&stage, "it saves power", |now| {
        now.for_now == Some(PowerMode::PowerSaver) && now.mode == now.for_now
    })
    .await;
    assert!(session.choose_power_mode("performance").await.is_err());
    session.choose_power_mode("balanced").await.unwrap();
    assert_eq!(stage.wait("modes", "runs").await.data, "balanced");
    until(&stage, "the profile counts again", |now| {
        now.for_now.is_none()
    })
    .await;

    session.charge_fully(true).await.unwrap();
    assert_eq!(stage.wait("upower", "limit").await.data, false);
    until(&stage, "it charges fully", |now| now.charging_fully).await;
    stage.plug(false).await;
    assert_eq!(stage.wait("upower", "limit").await.data, true);
    until(&stage, "only once", |now| !now.charging_fully).await;
}

#[tokio::test]
async fn the_compositor_hears_that_the_computer_stays_awake() {
    let mut stage = Stage::new().await;
    signed_in(&mut stage, json!({"power": {}})).await;
    let session = stage.session().await;
    session.stay_awake(true, 60).await.unwrap();
    awake(&mut stage, true).await;
    let now = until(&stage, "it stays awake", |now| now.awake.is_some()).await;
    let until_then = now.awake.unwrap().until.unwrap();
    let left = until_then - seconds_since_1970();
    assert!((3500..=3600).contains(&left), "{left}");
    // Another time begins anew, and nothing cuts off a whole day.
    session.stay_awake(true, 24 * 60).await.unwrap();
    let now = until(&stage, "it is a day", |now| {
        now.awake.is_some_and(|awake| awake.minutes == 24 * 60)
    });
    let left = now.await.awake.unwrap().until.unwrap() - seconds_since_1970();
    assert!((86_300..=86_400).contains(&left), "{left}");
    session.stay_awake(false, 0).await.unwrap();
    awake(&mut stage, false).await;
    until(&stage, "it doesn't any more", |now| now.awake.is_none()).await;
}

async fn awake(stage: &mut Stage, displays: bool) {
    let line = json!({"type": "keep-awake", "displays": displays, "sleep": false});
    let what = line.to_string();
    let told = |h: &Heard| h.who == "compositor" && h.data["line"] == line;
    stage.find(&what, told).await;
}

fn seconds_since_1970() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

#[tokio::test]
async fn a_computer_that_cant_says_so() {
    let mut stage = Stage::new().await;
    stage.has_no_battery();
    signed_in(&mut stage, json!({"power": {"stop-charging-at-80": true}})).await;
    until(&stage, "the modes are known", |now| now.mode.is_some()).await;
    let session = stage.session().await;
    let refused = session.charge_fully(true).await.unwrap_err().to_string();
    assert!(refused.contains("can't stop charging early"), "{refused}");
    assert!(!stage.has_heard(|h| h.who == "upower"));
}

/// logind looks at a closed lid again as soon as nothing holds it, see `crates/machines/src/tests/power.rs`.
#[tokio::test]
async fn nothing_holds_a_closed_lid_once_the_computer_may_sleep_again() {
    let mut stage = Stage::new().await;
    let (_, compositor) = signed_in(&mut stage, json!({"power": {}})).await;
    let session = stage.session().await;
    session.stay_awake(true, 60).await.unwrap();
    session.stay_awake_with_closed_lid(true).await.unwrap();
    held(&mut stage, "handle-lid-switch").await;
    let now = until(&stage, "the lid does nothing", |now| {
        now.awake.is_some_and(|awake| awake.closed_lid)
    });
    assert_eq!(now.await.awake.unwrap().minutes, 60);
    lid(&stage, &compositor, true);
    // It goes on behind a lock.
    stage.started("lock").await;
    assert!(session.locked().await.unwrap());
    session.stay_awake(false, 0).await.unwrap();
    stage.let_go("handle-lid-switch").await;

    // The same if the session manager dies meanwhile, whoever else is left of the session.
    session.stay_awake_with_closed_lid(true).await.unwrap();
    held(&mut stage, "handle-lid-switch").await;
    settled(&stage).await;
    assert!(!stage.has_heard(|h| h.what == "suspend"));
    let manager = rustix::process::Pid::from_raw(stage.pid() as i32).unwrap();
    rustix::process::kill_process(manager, rustix::process::Signal::KILL).unwrap();
    stage.let_go("handle-lid-switch").await;
}
