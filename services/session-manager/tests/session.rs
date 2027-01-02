//! The real session manager with fake parts in real processes.

#![cfg(feature = "manager")]

mod power;
mod stage;

use futures_util::StreamExt;
use serde_json::json;
use stage::{Heard, PARTS, Stage};
use std::time::Duration;

/// Not a test: one of the fake parts. The tests start this program again, with only this function in it.
#[test]
#[ignore = "played by the tests in processes of their own"]
fn fake_part() {
    stage::fake::run();
}

/// Everything but the greeter, and no app proxy: what there is until M7.
const EARLY: &[&str] = &[
    "profile-service",
    "compositor",
    "lock",
    "taskbar",
    "explorer",
];

#[tokio::test]
async fn signing_in_starts_everything_in_order() {
    let mut stage = Stage::new().await;
    stage.build("a", PARTS);
    stage.setup(json!({}));
    *stage.world.systemd.lock().unwrap() = vec!["LANG=C".into(), "XDG_CURRENT_DESKTOP=Old".into()];
    stage.sign_in("a").await;

    // logind first: if this were the real one, the test must not go on.
    let delay = stage.wait("logind", "inhibit").await;
    assert_eq!(delay.data[0], "sleep");
    assert_eq!(delay.data[3], "delay");
    let environment = stage.wait("systemd", "environment").await.data.to_string();
    for assignment in [
        "WAYLAND_DISPLAY=wayland-doma-0",
        "XDG_CURRENT_DESKTOP=Doma",
        "XDG_SESSION_TYPE=wayland",
        "LANG=C",
    ] {
        assert!(environment.contains(assignment), "{environment}");
    }

    let compositor = stage.started("compositor").await;
    let proxy = stage.started("app-proxy").await;
    let taskbar = stage.started("taskbar").await;
    let unit = stage.wait("systemd", "start").await;
    assert_eq!(unit.data, "doma-session.target");

    let run = stage.path("run");
    let at = |name: &str| run.join(name).to_string_lossy().into_owned();
    assert_eq!(taskbar.env("WAYLAND_DISPLAY"), at("doma/wayland-shell"));
    assert_eq!(taskbar.env("XDG_CURRENT_DESKTOP"), "Doma");
    assert_eq!(taskbar.env("DISPLAY"), ":7", "from the ready line");
    assert_eq!(compositor.env("WAYLAND_DISPLAY"), "", "it has no outer one");
    assert_eq!(taskbar.env("NOTIFY_SOCKET"), "");
    assert_eq!(
        proxy.option("--compositor"),
        Some(&*at("doma/wayland-direct"))
    );
    let state = stage.path("home/.local/state/doma/windows");
    assert_eq!(compositor.option("--state"), state.to_str());
    assert!(!compositor.has("--locked") && !compositor.has("--screen-fd"));

    // Each program has exactly the descriptors that it was promised.
    let promised = |part: &Heard, options: &[&str]| {
        let mut numbers: Vec<i64> = options
            .iter()
            .map(|option| part.option(option).unwrap().parse().unwrap())
            .collect();
        numbers.sort_unstable();
        json!(numbers)
    };
    let sorted = |part: &Heard| {
        let mut numbers: Vec<i64> = serde_json::from_value(part.data["fds"].clone()).unwrap();
        numbers.sort_unstable();
        json!(numbers)
    };
    assert_eq!(
        sorted(&compositor),
        promised(
            &compositor,
            &["--wayland-fd", "--shell-fd", "--desktop-fd", "--ready-fd"]
        )
    );
    assert_eq!(
        sorted(&proxy),
        promised(&proxy, &["--listen-fd", "--ready-fd"])
    );
    assert_eq!(sorted(&taskbar), json!([]));

    // The conversation begins as documented.
    let hello = stage.wait("compositor", "hello").await;
    assert_eq!(hello.data["line"]["app"], "session");
    assert_eq!(hello.data["line"]["version"], 1);
    let watch = stage.wait("compositor", "watch").await;
    assert_eq!(
        watch.data["line"]["what"],
        json!(["lock", "shortcuts", "lid", "full-screen"])
    );

    let parts = stage.parts().await;
    assert_eq!(parts["taskbar"].state, "running");
    assert_eq!(parts["taskbar"].pid, Some(taskbar.pid));
    assert_eq!(parts["lock"].state, "stopped");
    assert!(!parts.contains_key("explorer"), "nobody has opened it");
    let build = stage.session().await.build().await.unwrap();
    assert_eq!(build, stage.path("store/a").to_string_lossy());
}

#[tokio::test]
async fn the_bus_gives_the_environment_to_what_it_starts() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.program(&stage.path("bin/activated"), "activated", "", "");
    std::fs::write(
        stage.path("services/org.example.Activated.service"),
        format!(
            "[D-BUS Service]\nName=org.example.Activated\nExec={}\n",
            stage.path("bin/activated").display()
        ),
    )
    .unwrap();
    let bus = zbus::fdo::DBusProxy::new(&stage.bus).await.unwrap();
    bus.reload_config().await.unwrap();
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    // It never takes its name, so nobody waits for the answer.
    let call = bus.start_service_by_name("org.example.Activated".try_into().unwrap(), 0);
    let activated = tokio::select! {
        activated = stage.started("activated") => activated,
        answer = call => panic!("{answer:?}"),
    };
    assert_eq!(activated.env("WAYLAND_DISPLAY"), "wayland-doma-0");
    assert_eq!(activated.env("XDG_CURRENT_DESKTOP"), "Doma");
}

#[tokio::test]
async fn a_service_that_the_bus_knows_is_started_by_the_bus() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.program(&stage.path("bin/service"), "profile-service", "bus", "");
    std::fs::write(
        stage.path("services/os.doma.Profile.service"),
        format!(
            "[D-BUS Service]\nName=os.doma.Profile\nExec={}\n",
            stage.path("bin/service").display()
        ),
    )
    .unwrap();
    let bus = zbus::fdo::DBusProxy::new(&stage.bus).await.unwrap();
    bus.reload_config().await.unwrap();
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    assert_eq!(service.build, "bus", "there must not be a second one");
    stage.started("taskbar").await;
    assert_eq!(
        stage.running("profile-service").await.pid,
        Some(service.pid)
    );

    stage.order(&service, json!({"crash": true}));
    let again = stage.started("profile-service").await;
    assert_eq!(again.build, "bus");
    assert_ne!(again.pid, service.pid);
    assert_eq!(stage.running("profile-service").await.pid, Some(again.pid));

    let manager = stage.pid();
    kill(manager, rustix::process::Signal::TERM);
    stage.wait("profile-service", "asked to stop").await;
    assert!(stage.ended().await);
}

fn kill(pid: u32, signal: rustix::process::Signal) {
    let pid = rustix::process::Pid::from_raw(pid as i32).unwrap();
    rustix::process::kill_process(pid, signal).unwrap();
}

#[tokio::test]
async fn an_app_waits_in_line_while_there_is_no_compositor() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor=hang"]);
    stage.sign_in("a").await;
    let first = stage.started("compositor").await;
    let mut early = stage.app().await;
    assert_eq!(early.talk().await, "a/compositor");
    stage.build("a", &["compositor"]);
    stage.order(&first, json!({"crash": true}));
    stage.wait("compositor", "gone").await;
    // Nobody may be there yet. The socket is all the same.
    let mut app = stage.app().await;
    assert_eq!(app.talk().await, "a/compositor");
    let second = stage.started("compositor").await;
    assert_ne!(first.pid, second.pid);
}

#[tokio::test]
async fn a_socket_that_a_compositor_ruined_works_again() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor=break-socket"]);
    stage.sign_in("a").await;
    stage.started("compositor").await;
    stage.build("a", &["compositor"]);
    stage.wait("compositor", "gone").await;
    // The first may be followed by a second one of its kind, if that was on its way already.
    stage
        .find("a good compositor", |h| {
            h.who == "compositor" && h.what == "hello"
        })
        .await;
    assert_eq!(stage.app().await.talk().await, "a/compositor");
}

#[tokio::test]
async fn a_part_that_crashes_comes_back() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    // A part can report its start before the bus delivers even its first "starting".
    // Subscribe before sign-in so both starts are always in the queue.
    let session = doma_bus::SessionProxy::new(&stage.bus).await.unwrap();
    let mut changes = session.receive_part_changed().await.unwrap();
    stage.sign_in("a").await;
    let taskbar = stage.started("taskbar").await;
    stage.order(&taskbar, json!({"crash": true}));
    let again = stage.started("taskbar").await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    for (state, pid, restarts) in [
        ("stopped", None, 0),
        ("starting", None, 0),
        ("running", Some(taskbar.pid), 0),
        ("starting", None, 1),
        ("running", Some(again.pid), 1),
    ] {
        loop {
            let change = tokio::time::timeout_at(deadline, changes.next())
                .await
                .unwrap()
                .unwrap();
            let part: doma_bus::types::Part =
                serde_json::from_str(&change.args().unwrap().part).unwrap();
            if part.name == "taskbar" {
                assert_eq!(
                    (part.state.as_str(), part.pid, part.restarts),
                    (state, pid, restarts)
                );
                break;
            }
        }
    }

    session.restart("taskbar").await.unwrap();
    let third = stage.started("taskbar").await;
    assert_eq!(stage.parts().await["taskbar"].pid, Some(third.pid));
    let e = session.restart("nothing").await.unwrap_err().to_string();
    assert!(e.contains("os.doma.Error.NotFound"), "{e}");
}

#[tokio::test]
async fn a_compositor_that_cant_run_ends_the_session_with_its_reason() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor=fail", "taskbar"]);
    stage.sign_in("a").await;
    assert!(!stage.ended().await);
    let log = stage.log();
    assert!(log.contains("No display is connected."), "{log}");
    let tries = stage.rest();
    let tries = tries
        .iter()
        .filter(|h| h.who == "compositor" && h.what == "started");
    assert_eq!(tries.count(), 3);
    assert!(!stage.path("run/wayland-doma-0").exists());
}

// ---- Locked ----

#[tokio::test]
async fn a_locked_session_stays_locked_when_its_compositor_crashes() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    session.lock().await.unwrap();
    assert!(session.locked().await.unwrap());
    stage.wait("compositor", "lock").await;
    let lock = stage.started("lock").await;
    let trusted = stage.wait("compositor", "lock-screen").await;
    assert_eq!(trusted.data["line"]["pid"], lock.pid);
    assert_eq!(stage.wait("logind", "locked-hint").await.data, true);

    stage.order(&compositor, json!({"crash": true}));
    let second = stage.started("compositor").await;
    assert!(second.has("--locked"));
    // The lock screen crashes as well.
    stage.order(&lock, json!({"crash": true}));
    let lock = stage.started("lock").await;
    assert!(session.locked().await.unwrap());

    // Signed in: the compositor says so, and the lock screen goes.
    stage.say(&second, json!({"type": "lock", "state": "open"}));
    stage.wait("lock", "asked to stop").await;
    let _ = lock;
    assert_eq!(stage.wait("logind", "locked-hint").await.data, false);
    assert!(!session.locked().await.unwrap());
    stage.order(&second, json!({"crash": true}));
    assert!(!stage.started("compositor").await.has("--locked"));
}

#[tokio::test]
async fn the_last_line_of_a_dying_compositor_counts() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor=die-covering", "lock"]);
    stage.sign_in("a").await;
    stage.started("compositor").await;
    // logind asks this time, for example because the lid was closed.
    loginctl_lock(&stage).await;
    let second = stage.started("compositor").await;
    assert!(second.has("--locked"));
    assert!(stage.session().await.locked().await.unwrap());
}

async fn loginctl_lock(stage: &Stage) {
    stage.session().await.parts().await.unwrap();
    // Only once the session listens, which it does before the compositor starts.
    stage
        .bus
        .emit_signal(
            Option::<&str>::None,
            "/org/freedesktop/login1/session/_31",
            "org.freedesktop.login1.Session",
            "Lock",
            &(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn an_unlock_from_logind_opens_nothing() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("compositor").await;
    let session = stage.session().await;
    session.lock().await.unwrap();
    stage
        .bus
        .emit_signal(
            Option::<&str>::None,
            "/org/freedesktop/login1/session/_31",
            "org.freedesktop.login1.Session",
            "Unlock",
            &(),
        )
        .await
        .unwrap();
    // The bus keeps the order, so this answer comes after the signal.
    session.parts().await.unwrap();
    assert!(session.locked().await.unwrap());
}

#[tokio::test]
async fn nothing_is_locked_without_a_lock_screen() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor"]);
    stage.sign_in("a").await;
    stage.wait("compositor", "watch").await;
    let session = stage.session().await;
    let e = session.lock().await.unwrap_err().to_string();
    assert!(e.contains("no lock screen"), "{e}");
    let e = session.preview_screen_saver().await.unwrap_err();
    assert!(e.to_string().contains("Nothing here can show"), "{e}");
    assert!(!session.locked().await.unwrap());
}

// ---- Replacing ----

const LATE: &[&str] = &[
    "profile-service",
    "app-proxy",
    "compositor",
    "lock",
    "taskbar",
    "explorer",
];

#[tokio::test]
async fn a_new_desktop_takes_over_while_apps_stay_connected() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    assert_eq!(app.talk().await, "a/app-proxy");
    let session = stage.session().await;
    let files = session.open("explorer", &[], "").await.unwrap();
    assert_eq!(stage.started("explorer").await.pid, files);
    session.lock().await.unwrap();
    stage.started("lock").await;

    session.replace(b.to_str().unwrap()).await.unwrap();
    let compositor = stage
        .find("the new compositor", |h| {
            h.who == "compositor" && h.what == "started" && h.build == "b"
        })
        .await;
    assert!(compositor.has("--locked"), "a locked session stays covered");
    assert_eq!(compositor.data["saved"], "a\n", "it finds the saved state");
    assert_eq!(app.talk().await, "a/app-proxy", "the same connection");
    // New apps go through the proxy of the new build. The old one stays for as long as it has some.
    stage.wait("app-proxy", "retired").await;
    assert_eq!(stage.app().await.talk().await, "b/app-proxy");
    assert!(!stage.has_heard(|h| h.who == "app-proxy" && h.what == "gone"));
    drop(app);
    let gone = stage.wait("app-proxy", "gone").await;
    assert_eq!(gone.build, "a");
    for part in ["taskbar", "explorer", "lock", "profile-service"] {
        stage
            .find(part, |h| {
                h.who == part && h.what == "started" && h.build == "b"
            })
            .await;
    }
    assert!(session.locked().await.unwrap());
    assert_eq!(session.build().await.unwrap(), b.to_string_lossy());
    let kept = stage.path("home/.local/state/doma/before/1/windows/trace");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "a\n");
}

#[tokio::test]
async fn a_new_desktop_that_doesnt_start_leaves_the_old_one() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let bad = stage.build(
        "bad",
        &[
            "profile-service",
            "app-proxy",
            "compositor=fail",
            "taskbar",
            "explorer",
        ],
    );
    let slow = stage.build("slow", &["app-proxy", "compositor=hang"]);
    stage.describe(
        "slow",
        &[(
            "role = \"compositor\"",
            "role = \"compositor\"\nready-within = 0.5",
        )],
    );
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    let session = stage.session().await;
    session.open("explorer", &[], "").await.unwrap();

    for (build, why) in [
        (bad, "No display is connected."),
        (slow, "wasn't ready after 0.5 seconds"),
    ] {
        stage.rest();
        let e = session.replace(build.to_str().unwrap()).await.unwrap_err();
        let e = e.to_string();
        assert!(e.contains("os.doma.Error.Failed") && e.contains(why), "{e}");
        let compositor = stage
            .find("the old compositor", |h| {
                h.who == "compositor" && h.what == "started" && h.build == "a"
            })
            .await;
        // Exactly what it left, and nothing that the other one may have added.
        let saved = compositor.data["saved"].as_str().unwrap();
        assert!(
            !saved.is_empty() && saved.lines().all(|l| l == "a"),
            "{saved}"
        );
        for part in ["taskbar", "explorer"] {
            stage
                .find(part, |h| {
                    h.who == part && h.what == "started" && h.build == "a"
                })
                .await;
        }
        let notice = stage.wait("notifications", "notify").await;
        assert!(
            notice
                .data
                .as_str()
                .unwrap()
                .contains("previous desktop is back")
        );
        assert_eq!(app.talk().await, "a/app-proxy");
        assert!(session.build().await.unwrap().ends_with("store/a"));
    }
}

#[tokio::test]
async fn a_new_desktop_that_uncovers_a_locked_session_is_thrown_out() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", &["app-proxy", "compositor=uncover", "lock"]);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    session.lock().await.unwrap();
    let e = session.replace(b.to_str().unwrap()).await.unwrap_err();
    assert!(
        e.to_string().contains("although the screen was locked"),
        "{e}"
    );
    assert!(session.locked().await.unwrap());
    let back = stage
        .find("the old compositor", |h| {
            h.who == "compositor" && h.what == "started" && h.build == "a" && h.has("--locked")
        })
        .await;
    assert!(back.has("--locked"));
}

// ---- Another session manager ----

#[tokio::test]
async fn another_session_manager_goes_on_in_the_same_process() {
    let mut stage = Stage::new().await;
    let parts = [LATE, &["settings"]].concat();
    stage.build("a", &parts);
    let b = stage.build("b", &parts);
    install(&stage);
    stage.setup(json!({
        "startup": [{"open": "blender"}],
        "shortcut": [{"keys": "Super+B", "open": "blender"}],
    }));
    *stage.world.systemd.lock().unwrap() = vec!["LANG=C".into(), "XDG_CURRENT_DESKTOP=Old".into()];
    stage.sign_in("a").await;
    let old = stage.started("compositor").await;
    let blender = stage.started("blender").await;
    let mut app = stage.app().await;
    assert_eq!(app.talk().await, "a/app-proxy");
    let session = stage.session().await;
    session.open("explorer", &[], "").await.unwrap();
    stage.started("explorer").await;
    session.lock().await.unwrap();
    stage.started("lock").await;
    let pid = stage.pid();
    assert_eq!(stage.manager_from(), "a");
    let mut owners = zbus::fdo::DBusProxy::new(&stage.bus)
        .await
        .unwrap()
        .receive_name_owner_changed_with_args(&[(0, "os.doma.Session")])
        .await
        .unwrap();
    stage.rest();

    let replaced = {
        let (session, b) = (session.clone(), b.clone());
        tokio::spawn(async move { session.replace(b.to_str().unwrap()).await })
    };
    // In the middle of it, somebody connects to the compositor, and somebody opens an app.
    stage
        .find("the end of the old compositor", |h| {
            h.pid == old.pid && h.what == "gone"
        })
        .await;
    let mut waits = stage.connect("run/doma/desktop.sock").await;
    let opened = {
        let session = session.clone();
        tokio::spawn(async move { session.open("settings", &[], "").await })
    };
    replaced.await.unwrap().unwrap();
    waits.write(r#"{"type":"watch","what":["lock"]}"#).await;
    assert!(waits.read().await.contains("abandoned"));
    let compositor = stage
        .find("the new compositor", |h| {
            h.who == "compositor" && h.what == "started" && h.build == "b"
        })
        .await;
    assert!(compositor.has("--locked"), "a locked session stays covered");
    let settings = opened.await.unwrap().unwrap();
    assert_eq!(stage.started("settings").await.pid, settings);

    // Another program in the same process, and nobody on the bus has seen it go.
    assert!(!stage.log().contains("is a new one"), "{}", stage.log());
    assert_eq!(
        (stage.pid(), stage.manager_from().as_str()),
        (pid, "b"),
        "{}",
        stage.log()
    );
    assert!(futures_util::FutureExt::now_or_never(owners.next()).is_none());
    assert!(session.locked().await.unwrap());
    assert_eq!(session.build().await.unwrap(), b.to_string_lossy());
    assert_eq!(app.talk().await, "a/app-proxy", "the same connection");
    assert!(stage.delays("sleep") && stage.delays("shutdown"));
    assert!(!stage.has_heard(|h| h.what == "inhibit" || h.who == "blender"));
    for part in ["taskbar", "explorer", "lock"] {
        stage
            .find(part, |h| {
                h.who == part && h.what == "started" && h.build == "b"
            })
            .await;
    }

    // It knows the apps that the other one has started, and the shortcuts.
    stage.order(&blender, json!({"exit": 0}));
    stage.wait("blender", "gone").await;
    stage.say(&compositor, json!({"type": "lock", "state": "open"}));
    stage
        .find("that the session is open", |h| {
            h.what == "locked-hint" && h.data == false
        })
        .await;
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+B"}));
    let again = stage.started("blender").await;
    assert!(
        !std::path::Path::new(&format!("/proc/{}", blender.pid)).exists(),
        "nobody has collected the app that ended"
    );

    // And it ends the session as the other one would have, with the proxy from before.
    stage.wait("app-proxy", "retired").await;
    assert_eq!(stage.app().await.talk().await, "b/app-proxy");
    session.leave("sign-out").await.unwrap();
    stage
        .find("the end of the app", |h| {
            h.pid == again.pid && h.what == "asked to stop"
        })
        .await;
    assert!(stage.ended().await);
    for build in ["a", "b"] {
        stage
            .find("the end of both proxies", |h| {
                h.who == "app-proxy" && h.what == "gone" && h.build == build
            })
            .await;
    }
    let mut systemd = stage.world.systemd.lock().unwrap().clone();
    systemd.sort();
    assert_eq!(systemd, ["LANG=C", "XDG_CURRENT_DESKTOP=Old"]);
    assert!(!stage.path("run/wayland-doma-0").exists());
}

#[tokio::test]
async fn back_and_forth_the_session_manager_is_always_that_of_the_build() {
    let mut stage = Stage::new().await;
    let a = stage.build("a", LATE);
    let b = stage.build("b", LATE);
    let bad = stage.build("bad", &["profile-service", "app-proxy", "compositor=fail"]);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    let session = stage.session().await;
    for (build, from) in [(&b, "b"), (&a, "a"), (&b, "b")] {
        session.replace(build.to_str().unwrap()).await.unwrap();
        assert_eq!(stage.manager_from(), from, "{}", stage.log());
    }
    // The new one finds out that its own build doesn't start, and gives the session back.
    let e = session.replace(bad.to_str().unwrap()).await.unwrap_err();
    let e = e.to_string();
    assert!(e.contains("No display is connected."), "{e}");
    assert_eq!(stage.manager_from(), "b", "{}", stage.log());
    assert!(
        stage
            .log()
            .contains("bad/bin/doma-session-manager takes over")
    );
    assert!(session.build().await.unwrap().ends_with("store/b"));
    assert_eq!(app.talk().await, "a/app-proxy");
}

#[tokio::test]
async fn a_build_that_fails_while_its_app_proxy_starts_gives_everything_back() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    let session = stage.session().await;
    // The compositor gives up before the proxy is ready, whatever the computer is busy with.
    for proxy in ["hang", "crash"] {
        let bad = stage.build(proxy, &["compositor=fail", &format!("app-proxy={proxy}")]);
        let soon = ("role = \"proxy\"", "role = \"proxy\"\nready-within = 0.5");
        stage.describe(proxy, &[soon]);
        let e = session.replace(bad.to_str().unwrap()).await.unwrap_err();
        assert!(e.to_string().contains("No display is connected."), "{e}");
        let says = format!("{proxy}/bin/doma-session-manager takes over");
        assert!(stage.log().contains(&says), "{}", stage.log());
        assert_eq!(stage.manager_from(), "a", "{}", stage.log());
        assert_eq!(app.talk().await, "a/app-proxy", "the same connection");
        assert_eq!(stage.app().await.talk().await, "a/app-proxy");
    }
}

#[tokio::test]
async fn a_session_manager_that_cant_go_on_leaves_the_old_one() {
    let mut stage = Stage::new().await;
    stage.build(
        "a",
        &["app-proxy=old", "profile-service", "compositor", "taskbar"],
    );
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    let session = stage.session().await;
    for (build, script, says) in [
        (
            "refuses",
            r#"echo '{"can": false, "why": "Too new for me."}' > /proc/self/fd/$4"#,
            "Too new for me.",
        ),
        ("crashes", "kill -SEGV $$", "ended by signal 11"),
        ("older", "exit 2", "ended with code 2"),
        // It is gone when it is its turn.
        (
            "vanishes",
            r#"echo '{"can": true}' > /proc/self/fd/$4; rm "$0""#,
            "No such file",
        ),
    ] {
        let next = stage.build(build, LATE);
        stage.manager_of(build, script);
        session.replace(next.to_str().unwrap()).await.unwrap();
        assert_eq!(stage.manager_from(), "a");
        assert!(stage.log().contains(says), "{build}: {}", stage.log());
        assert_eq!(
            session.build().await.unwrap(),
            next.to_string_lossy(),
            "the desktop is another one all the same"
        );
        assert_eq!(app.talk().await, "a/app-proxy");
        // This proxy is an old one, too, and can't make room for another.
        assert_eq!(stage.app().await.talk().await, "a/app-proxy");
    }
}

#[tokio::test]
async fn a_session_manager_that_breaks_after_all_gives_the_session_back() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let mut app = stage.app().await;
    let session = stage.session().await;
    session.lock().await.unwrap();
    let pid = stage.pid();
    for does in ["give-up", "panic"] {
        let next = stage.build(does, LATE);
        let program = next.join("bin/doma-session-manager");
        stage.program(&program, "session-manager", does, does);
        let replaced = session.replace(next.to_str().unwrap()).await;
        assert!(replaced.is_ok(), "{replaced:?}\n{}", stage.log());
        let says = format!("{does}/bin/doma-session-manager takes over");
        assert!(stage.log().contains(&says), "{}", stage.log());
        assert_eq!((stage.pid(), stage.manager_from().as_str()), (pid, "a"));
        assert_eq!(session.build().await.unwrap(), next.to_string_lossy());
        assert!(session.locked().await.unwrap());
        assert_eq!(app.talk().await, "a/app-proxy");
        let new = stage.app().await.talk().await;
        assert_eq!(new, format!("{does}/app-proxy"));
        assert!(stage.delays("sleep") && stage.delays("shutdown"));
    }
    session.leave("sign-out").await.unwrap();
    assert!(stage.ended().await);
    assert!(!stage.path("run/wayland-doma-0").exists());
}

#[tokio::test]
async fn what_happens_between_two_session_managers_isnt_lost() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    stage.manager_waits("b");
    stage.setup(json!({}));
    *stage.world.systemd.lock().unwrap() = vec!["LANG=C".into()];
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    let replace = |to: &std::path::Path| {
        let (session, to) = (session.clone(), to.to_owned());
        tokio::spawn(async move { session.replace(to.to_str().unwrap()).await })
    };

    // The lid closes. The computer waits until nobody can see the session.
    let replaced = replace(&b);
    let go_on = stage.between().await;
    *stage.world.sleeps.lock().unwrap() = true;
    go_on();
    stage.let_go("sleep").await;
    assert!(session.locked().await.unwrap());
    replaced.await.unwrap().unwrap();
    *stage.world.sleeps.lock().unwrap() = false;

    // The computer goes down. Everything is cleared away as always.
    session
        .replace(stage.path("store/a").to_str().unwrap())
        .await
        .unwrap();
    let _replaced = replace(&b);
    let go_on = stage.between().await;
    kill(stage.pid(), rustix::process::Signal::TERM);
    go_on();
    assert!(stage.ended().await, "{}", stage.log());
    assert_eq!(*stage.world.systemd.lock().unwrap(), ["LANG=C"]);
    assert!(!stage.path("run/wayland-doma-0").exists());
}

#[tokio::test]
async fn many_replacements_in_a_row_leave_nothing_behind() {
    let mut stage = Stage::new().await;
    let builds = ["a", "b", "c"].map(|name| stage.build(name, LATE));
    install(&stage);
    stage.setup(json!({"startup": [{"open": "blender"}]}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let blender = stage.started("blender").await;
    let mut app = stage.app().await;
    assert_eq!(app.talk().await, "a/app-proxy");
    let session = stage.session().await;
    session.open("explorer", &[], "").await.unwrap();
    let open = |stage: &Stage| {
        let open = std::fs::read_dir(format!("/proc/{}/fd", stage.pid()));
        open.unwrap().count()
    };
    let mut before = None;
    for round in 0..12 {
        if round == 6 {
            session.lock().await.unwrap();
        }
        let next = &builds[(round + 1) % 3];
        session.replace(next.to_str().unwrap()).await.unwrap();
        assert_eq!(session.locked().await.unwrap(), round >= 6);
        assert_eq!(app.talk().await, "a/app-proxy");
        if round == 2 {
            before = Some(open(&stage));
        }
    }
    let parts = stage.running("taskbar").await;
    assert_eq!(stage.manager_from(), "a", "{}", stage.log());
    let taskbar = stage
        .find("the last Taskbar", |h| Some(h.pid) == parts.pid)
        .await;
    assert_eq!(taskbar.data["fds"], json!([]), "nothing leaks into a part");
    let children = stage.children();
    assert!(
        children.iter().all(|(_, state)| *state != 'Z'),
        "{children:?}"
    );
    assert!(children.iter().any(|(pid, _)| *pid == blender.pid));
    // One for the app from the beginning, and one for new ones.
    let proxies = stage.rest();
    let proxies = |what: &str| {
        let of = proxies.iter().filter(|h| h.who == "app-proxy");
        of.filter(|h| h.what == what).count()
    };
    assert_eq!(proxies("started") - proxies("gone"), 2);
    assert!(
        open(&stage) <= before.unwrap() + 3,
        "{} {before:?}",
        open(&stage)
    );

    // If it dies, all of them still go with it.
    kill(stage.pid(), rustix::process::Signal::KILL);
    for _ in 0..2 {
        stage.wait("app-proxy", "gone").await;
    }
}

#[tokio::test]
async fn builds_that_cant_take_over_are_refused_before_anything_stops() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    let b = stage.build("b", LATE);
    let newer = stage.build("newer", LATE);
    stage.describe("newer", &[("version = 1", "version = 2")]);
    let empty = stage.build("empty", &["explorer"]);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    for (build, error, why) in [
        (b.as_path(), "Refused", "next sign-in"),
        (newer.as_path(), "Refused", "Sign in again"),
        (empty.as_path(), "Refused", "doma-compositor is missing"),
        (&stage.path("store/none"), "NotFound", "no Doma build"),
        (&stage.path("home"), "Refused", "Nix store"),
    ] {
        let e = session.replace(build.to_str().unwrap()).await.unwrap_err();
        let e = e.to_string();
        assert!(
            e.contains(&format!("os.doma.Error.{error}")) && e.contains(why),
            "{e}"
        );
    }
    assert!(!stage.has_heard(|h| h.what == "asked to stop"));
}

// ---- Leaving ----

#[tokio::test]
async fn signing_out_stops_everything_in_order_and_leaves_nothing() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    *stage.world.systemd.lock().unwrap() = vec!["LANG=C".into(), "XDG_CURRENT_DESKTOP=Old".into()];
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    session.open("explorer", &[], "").await.unwrap();
    stage.started("explorer").await;
    session.leave("sign-out").await.unwrap();
    assert!(stage.ended().await);

    let rest = stage.rest();
    let at = |who: &str| {
        rest.iter()
            .position(|h| h.who == who && h.what == "asked to stop")
            .unwrap_or_else(|| panic!("{who} wasn't asked to stop"))
    };
    assert!(at("explorer") < at("compositor") && at("taskbar") < at("compositor"));
    // Nobody sees how the parts go one by one.
    let stays = rest
        .iter()
        .position(|h| h.who == "compositor" && h.what == "stay");
    assert!(stays.is_some_and(|stays| stays < at("compositor")));
    assert!(at("compositor") < at("profile-service"));
    let stopped = rest.iter().find(|h| h.who == "systemd" && h.what == "stop");
    assert_eq!(stopped.unwrap().data, "doma-session.target");
    let mut systemd = stage.world.systemd.lock().unwrap().clone();
    systemd.sort();
    assert_eq!(systemd, ["LANG=C", "XDG_CURRENT_DESKTOP=Old"]);
    let left: Vec<_> = std::fs::read_dir(stage.path("run"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["doma"]);
    assert_eq!(
        std::fs::read_dir(stage.path("run/doma")).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn shutting_down_waits_for_apps_and_for_nobody_else_who_objects() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    *stage.world.inhibitors.lock().unwrap() = vec![(
        "shutdown:sleep".into(),
        "Doma Updates".into(),
        "The system is being switched".into(),
        "block".into(),
        0,
        1,
    )];
    let e = session.leave("shut-down").await.unwrap_err().to_string();
    assert!(e.contains("os.doma.Error.Busy"), "{e}");
    assert!(
        e.contains("Doma Updates asks to wait: The system is being switched."),
        "{e}"
    );
    assert!(session.leave("explode").await.is_err());
    assert_eq!(stage.parts().await["taskbar"].state, "running");

    // The owner has the last word.
    session.leave("shut-down-anyway").await.unwrap();
    let off = stage.wait("logind", "power-off").await;
    assert_eq!(off.data, 16);
    let order = stage.rest();
    assert!(
        order
            .iter()
            .any(|h| h.who == "compositor" && h.what == "gone")
    );
    // It stays until the computer ends it, so that the greeter doesn't appear in between.
    assert!(
        stage
            .manager
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none()
    );
    kill(stage.pid(), rustix::process::Signal::TERM);
    assert!(stage.ended().await);
}

#[tokio::test]
async fn the_computer_sleeps_only_once_the_session_is_covered() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    session.leave("sleep").await.unwrap();
    let order: Vec<_> = stage.rest();
    let at = |who: &str, what: &str| {
        order
            .iter()
            .position(|h| h.who == who && h.what == what)
            .unwrap()
    };
    assert!(at("compositor", "lock") < at("logind", "suspend"));
    assert!(session.locked().await.unwrap());

    // Now logind says that it is about to happen, as it also does when the lid closes.
    assert!(stage.delays("sleep"));
    let bus = stage.bus.clone();
    let sleeping = |start: bool| {
        let bus = bus.clone();
        async move {
            bus.emit_signal(
                Option::<&str>::None,
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "PrepareForSleep",
                &(start,),
            )
            .await
            .unwrap();
        }
    };
    let compositor = order.iter().find(|h| h.who == "compositor").unwrap();
    // The first time it sleeps, and the second time a driver refuses. logind says the same about both, and it stays locked.
    for _ in 0..2 {
        sleeping(true).await;
        stage.let_go("sleep").await;
        sleeping(false).await;
        stage
            .find("the next delay", |h| {
                h.who == "logind" && h.what == "inhibit" && h.data[0] == "sleep"
            })
            .await;
        assert!(stage.delays("sleep") && stage.delays("shutdown"));
        assert!(session.locked().await.unwrap());
        // Nobody has come, and the compositor says that it is time again.
        stage.say(compositor, json!({"type": "sleep"}));
        stage.wait("logind", "suspend").await;
    }
    assert!(!stage.has_heard(|h| h.what == "locked-hint" && h.data == false));
}

#[tokio::test]
async fn when_the_computer_goes_down_apps_can_still_save() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    assert!(stage.delays("shutdown"));
    stage
        .bus
        .emit_signal(
            Option::<&str>::None,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "PrepareForShutdown",
            &(true,),
        )
        .await
        .unwrap();
    stage.wait("taskbar", "asked to stop").await;
    stage.let_go("shutdown").await;
    assert!(stage.has_heard(|h| h.who == "compositor" && h.what == "gone"));
    assert!(stage.ended().await);
}

#[tokio::test]
async fn if_the_session_manager_dies_nothing_is_left_behind() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    for part in ["taskbar", "profile-service"] {
        stage.started(part).await;
    }
    kill(stage.pid(), rustix::process::Signal::KILL);
    for part in ["compositor", "taskbar", "app-proxy", "profile-service"] {
        stage.wait(part, "asked to stop").await;
        stage.wait(part, "gone").await;
    }
    // The next session finds old sockets, and starts all the same.
    stage.manager.take().unwrap().wait().await.unwrap();
    assert!(stage.path("run/wayland-doma-0").exists());
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    assert_eq!(stage.app().await.talk().await, "a/app-proxy");
}

// ---- The profile and apps ----

fn install(stage: &Stage) {
    stage.program(&stage.path("bin/blender-4"), "blender", "", "");
    let folder = stage.path("share/applications");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("org.blender.Blender.desktop"),
        "[Desktop Entry]\nType=Application\nName=Blender\nExec=blender-4 --open %f\n",
    )
    .unwrap();
}

#[tokio::test]
async fn startup_entries_and_shortcuts_come_from_the_profile() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    install(&stage);
    stage.program(&stage.path("bin/tool"), "tool", "", "");
    stage.setup(json!({
        "startup": [{"open": "explorer"}, {"open": "blender"}, {"run": "tool one 'two three'"}, {"open": "gimp"}],
        "shortcut": [{"keys": "Super+B", "open": "blender"}, {"keys": "Super+T", "run": "tool four"}],
    }));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    let service = stage.started("profile-service").await;
    stage.started("explorer").await;
    let blender = stage.started("blender").await;
    // An ordinary app, with the ordinary socket. It mustn't depend on the compositor behind the proxy.
    assert_eq!(blender.env("WAYLAND_DISPLAY"), "wayland-doma-0");
    assert_eq!(blender.data["args"], json!(["--open"]));
    assert_eq!(blender.data["fds"], json!([]));
    let scope = stage.wait("systemd", "scope").await;
    assert!(
        scope.data["name"]
            .as_str()
            .unwrap()
            .starts_with("app-doma-")
    );
    let tool = stage.started("tool").await;
    assert_eq!(tool.data["args"], json!(["one", "two three"]));
    let notice = stage.wait("notifications", "notify").await;
    assert!(
        notice
            .data
            .as_str()
            .unwrap()
            .contains("\"gimp\" isn't installed")
    );

    let list = stage
        .find("the shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+B"
        })
        .await;
    let list = list.data["line"]["list"].as_array().unwrap();
    assert_eq!(list[1], json!({"id": "Super+T", "keys": "Super+T"}));
    let same = list.iter().filter(|line| line["keys"] == "Super+T");
    assert_eq!(same.count(), 1, "the one that opens Terminal gives way");
    // Below them the ones that Doma has from the start.
    assert_eq!(list[2]["keys"], "Super+Q");
    let on_the_keyboard = list
        .iter()
        .filter(|line| line["keys"].as_str().unwrap().starts_with("XF86"));
    assert_eq!((list.len(), on_the_keyboard.count()), (60, 47));
    for keys in ["Shift+Print", "Alt+Shift+3", "Alt+Shift+4"] {
        assert!(list.contains(&json!({"id": keys, "keys": keys})));
    }
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+B"}));
    let blender = stage.started("blender").await;
    assert_eq!(blender.env("XDG_ACTIVATION_TOKEN"), "token-from-compositor");
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+T"}));
    assert_eq!(stage.started("tool").await.data["args"], json!(["four"]));

    // The owner changes one.
    stage.setup(json!({"shortcut": [{"keys": "Super+X", "open": "explorer"}]}));
    stage.order(&service, json!({"changed": ["shortcut.Super+B"]}));
    let changed = stage
        .find("the new shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+X"
        })
        .await;
    let changed = changed.data["line"]["list"].to_string();
    assert!(!changed.contains("Super+B"), "{changed}");

    // Another desktop gets the shortcuts, but the startup entries have had their turn.
    let session = stage.session().await;
    session.replace(b.to_str().unwrap()).await.unwrap();
    stage
        .find("the shortcuts in the new desktop", |h| {
            h.build == "b"
                && h.what == "set-shortcuts"
                && h.data["line"]["list"][0]["id"] == "Super+X"
        })
        .await;
    assert!(!stage.has_heard(|h| h.who == "tool" && h.what == "started"));
}

#[tokio::test]
async fn what_doma_does_itself_is_a_shortcut_away() {
    let mut stage = Stage::new().await;
    let build = stage.build("a", EARLY);
    stage.program(&build.join("bin/doma-portal"), "portal", "a", "");
    stage.setup(json!({"shortcut": [
        {"keys": "Super+L", "do": "lock"}, {"keys": "Super+N", "do": "next-window"},
        {"keys": "Super+H", "do": "minimize-window"}, {"keys": "Super+3", "do": "nothing"},
        {"keys": "Print", "do": "screenshot"},
    ]}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage
        .find("the shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+L"
        })
        .await;
    for (keys, id, does) in [
        ("Super+Q", 7, "close"),
        ("Super+H", 7, "minimize"),
        ("Super+N", 4, "activate"),
    ] {
        stage.say(&compositor, json!({"type": "shortcut", "id": keys}));
        let line = stage.wait("compositor", "window").await.data["line"].clone();
        assert_eq!(line, json!({"type": "window", "id": id, "do": does}));
    }
    // This one is turned off.
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+3"}));
    stage.say(&compositor, json!({"type": "shortcut", "id": "Print"}));
    let portal = stage.started("portal").await;
    assert_eq!(portal.data["args"], json!(["picture"]));
    let louder = json!({"type": "shortcut", "id": "XF86AudioRaiseVolume"});
    stage.say(&compositor, louder);
    assert_eq!(
        stage.wait("taskbar", "action").await.data["name"],
        "volume-up"
    );
    // The list with what several displays show. The key with a projector can't be held, so the list stays open.
    for (keys, name) in [("Super+P", "project"), ("XF86Display", "project-stays")] {
        stage.say(&compositor, json!({"type": "shortcut", "id": keys}));
        assert_eq!(stage.wait("taskbar", "action").await.data["name"], name);
    }
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+L"}));
    stage.started("lock").await;
    assert!(stage.session().await.locked().await.unwrap());
    // Behind the lock screen, only the keys for the computer itself do something.
    stage.say(&compositor, json!({"type": "shortcut", "id": "Print"}));
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+P"}));
    let brighter = json!({"type": "shortcut", "id": "XF86MonBrightnessUp"});
    stage.say(&compositor, brighter);
    assert_eq!(
        stage.wait("taskbar", "action").await.data["name"],
        "brightness-up"
    );
    assert!(!stage.has_heard(|h| h.who == "portal" && h.what == "started"));
}

/// An app that is only there for this test. Its program is `bin/PROGRAM`, and it is heard as that.
fn app(stage: &Stage, id: &str, program: &str, more: &str) {
    stage.program(&stage.path(&format!("bin/{program}")), program, "", "");
    let folder = stage.path("share/applications");
    std::fs::create_dir_all(&folder).unwrap();
    let text =
        format!("[Desktop Entry]\nType=Application\nName={program}\nExec={program} %u\n{more}");
    std::fs::write(folder.join(format!("{id}.desktop")), text).unwrap();
}

#[tokio::test]
async fn keys_with_a_picture_do_what_it_shows() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    app(&stage, "os.doma.settings", "doma-settings", "");
    app(&stage, "os.doma.search", "doma-search", "");
    app(
        &stage,
        "firefox",
        "firefox",
        "MimeType=text/html;x-scheme-handler/https;\n",
    );
    // Somebody else's calculator isn't the one that is meant.
    app(
        &stage,
        "org.example.Calculator",
        "other-calculator",
        "Categories=Calculator;\n",
    );
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage
        .find("the shortcuts", |h| h.what == "set-shortcuts")
        .await;
    let press = |stage: &Stage, key: &str| {
        stage.say(&compositor, json!({"type": "shortcut", "id": key}));
    };

    // Without the app for it, a key does nothing and says nothing.
    press(&stage, "XF86Calculator");
    press(&stage, "XF86Mail");
    for (key, program, args) in [
        ("XF86Tools", "doma-settings", json!([])),
        ("XF86Search", "doma-search", json!([])),
        (
            "XF86DisplayToggle",
            "doma-settings",
            json!(["doma:settings/displays"]),
        ),
        ("XF86WWW", "firefox", json!([])),
    ] {
        press(&stage, key);
        let started = stage.started(program).await;
        assert_eq!(started.data["args"], args, "{key}");
        let token = started.env("XDG_ACTIVATION_TOKEN");
        assert_eq!(token, "token-from-compositor", "{key} comes to the front");
    }
    assert!(!stage.has_heard(|h| h.who == "other-calculator" || h.what == "notify"));

    app(&stage, "os.doma.calculator", "doma-calculator", "");
    press(&stage, "XF86Calculator");
    let calculator = stage.started("doma-calculator").await;
    assert_eq!(
        calculator.env("XDG_ACTIVATION_TOKEN"),
        "token-from-compositor"
    );

    // The compositor has the touchpad, and the taskbar shows what became of it.
    press(&stage, "XF86TouchpadToggle");
    let line = stage.wait("compositor", "touchpad").await.data["line"].clone();
    assert_eq!(line, json!({"type": "touchpad"}));
    stage.say(&compositor, json!({"type": "touchpad", "on": false}));
    let shown = stage.wait("taskbar", "action").await;
    assert_eq!(shown.data["name"], "touchpad-off");

    // Behind the lock screen, nothing opens. What the computer itself does goes on.
    press(&stage, "Super+L");
    stage.started("lock").await;
    assert!(stage.session().await.locked().await.unwrap());
    for key in ["XF86Tools", "XF86WWW", "XF86NotificationCenter", "Print"] {
        press(&stage, key);
    }
    for (key, name) in [
        ("XF86WLAN", "show-wifi"),
        ("XF86KbdBrightnessUp", "keyboard-light-up"),
    ] {
        press(&stage, key);
        assert_eq!(stage.wait("taskbar", "action").await.data["name"], name);
    }
    let opens = ["doma-settings", "firefox", "portal"];
    assert!(!stage.has_heard(|h| h.what == "started" && opens.contains(&&*h.who)));
}

#[tokio::test]
async fn the_power_button_asks() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage.running("taskbar").await;
    // It runs a moment before anybody can ask it something.
    stage.named("os.doma.App.taskbar").await;
    // logind would turn it off without a word.
    let held = stage
        .find("that logind leaves the button alone", |h| {
            h.what == "inhibit" && h.data[0] == "handle-power-key"
        })
        .await;
    assert_eq!(held.data[3], "block");
    let press = |stage: &Stage| {
        stage.say(
            &compositor,
            json!({"type": "shortcut", "id": "XF86PowerOff"}),
        );
    };
    press(&stage);
    assert_eq!(
        stage.wait("taskbar", "action").await.data["name"],
        "power-button"
    );
    assert!(!stage.has_heard(|h| h.what == "power-off"));
}

#[tokio::test]
async fn the_power_button_turns_the_computer_off_if_nobody_asks() {
    let mut stage = Stage::new().await;
    stage.build("a", &["profile-service", "compositor", "lock"]);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage
        .find("the shortcuts", |h| h.what == "set-shortcuts")
        .await;
    stage.say(
        &compositor,
        json!({"type": "shortcut", "id": "XF86PowerOff"}),
    );
    stage.wait("logind", "power-off").await;
}

/// The compositor only sends it while no lock screen could ask.
#[tokio::test]
async fn the_power_button_works_without_a_lock_screen() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+L"}));
    stage.started("lock").await;
    assert!(stage.session().await.locked().await.unwrap());
    stage.say(
        &compositor,
        json!({"type": "shortcut", "id": "XF86PowerOff"}),
    );
    stage.wait("logind", "power-off").await;
}

/// In a preview, the window outside presses it to end everything.
#[tokio::test]
async fn a_preview_leaves_the_power_button_to_logind() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.start("a", &["--power-button-ends"]).await;
    stage.started("taskbar").await;
    stage
        .find("another hold", |h| {
            h.what == "inhibit" && h.data[0] == "shutdown"
        })
        .await;
    assert!(!stage.has_heard(|h| h.what == "inhibit" && h.data[0] == "handle-power-key"));
}

#[tokio::test]
async fn the_keyboard_is_the_one_the_system_was_built_with() {
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor=fail", "greeter"]);
    let keyboard = |of: &Heard| {
        ["--keyboard", "--keyboard-variant"].map(|name| of.option(name).unwrap_or("").to_owned())
    };
    std::fs::write(
        stage.path("system/doma/setup.json"),
        r#"{"system":{"keyboard":"us(intl),de"}}"#,
    )
    .unwrap();
    stage.sign_in("a").await;
    // It fails each time. The last try is without anything that could be the reason.
    for expected in [["us,de", "intl,"], ["us,de", "intl,"], ["us", ""]] {
        assert_eq!(keyboard(&stage.started("compositor").await), expected);
    }
    assert!(!stage.ended().await);

    let greeter = stage.path("persistent/doma/greeter");
    std::fs::create_dir_all(&greeter).unwrap();
    std::fs::write(
        greeter.join("greeter.json"),
        r#"{"version":1,"keyboard":"fr"}"#,
    )
    .unwrap();
    let persistent = stage.path("persistent");
    let persistent = persistent.to_str().unwrap();
    stage
        .start("a", &["--greeter", "--persistent", persistent])
        .await;
    assert_eq!(keyboard(&stage.started("compositor").await), ["fr", ""]);
}

#[tokio::test]
async fn shortcuts_do_nothing_while_locked() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.program(&stage.path("bin/tool"), "tool", "", "");
    stage.setup(json!({"shortcut": [{"keys": "Super+T", "run": "tool"}]}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage
        .find("the shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+T"
        })
        .await;
    let session = stage.session().await;
    session.lock().await.unwrap();
    stage.started("lock").await;
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+T"}));
    // Lines keep their order, so once this one has arrived, the shortcut has as well.
    stage.say(&compositor, json!({"type": "lock", "state": "open"}));
    stage.wait("lock", "asked to stop").await;
    session.parts().await.unwrap();
    assert!(!stage.has_heard(|h| h.who == "tool"));
}

#[tokio::test]
async fn without_a_profile_the_welcome_window_opens() {
    let mut stage = Stage::new().await;
    stage.build("a", &["profile-service", "compositor", "welcome"]);
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    stage.started("welcome").await;

    // The welcome window has made one. Its shortcuts work without signing in again.
    stage.setup(json!({"shortcut": [{"keys": "Super+E", "open": "explorer"}]}));
    stage.order(&service, json!({"changed": ["name"]}));
    stage
        .find("the shortcuts of the new profile", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+E"
        })
        .await;
}

#[tokio::test]
async fn without_a_profile_service_the_recorded_setup_counts_and_the_owner_hears_about_it() {
    let mut stage = Stage::new().await;
    stage.build("a", &["profile-service=crash", "compositor", "explorer"]);
    std::fs::write(
        stage.path("system/doma/setup.json"),
        r#"{"startup":[{"open":"explorer"}]}"#,
    )
    .unwrap();
    stage.sign_in("a").await;
    stage.started("explorer").await;
    let texts: Vec<_> = [
        stage.wait("notifications", "notify").await,
        stage.wait("notifications", "notify").await,
    ]
    .iter()
    .map(|h| h.data.as_str().unwrap().to_owned())
    .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("copy from when this version was built")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("\"profile-service\" stopped working")),
        "{texts:?}"
    );
}

#[tokio::test]
async fn opening_an_app_that_runs_hands_it_the_files() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    // Without the desktop part, which would open the files itself.
    let desktop = "program = \"doma-explorer\"\narguments";
    stage.describe("a", &[(desktop, "program = \"doma-nothing\"\narguments")]);
    install(&stage);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    let pid = session
        .open("explorer", &["~/Projects"], "t")
        .await
        .unwrap();
    let files = stage.started("explorer").await;
    assert_eq!(files.pid, pid);
    let projects = stage.path("home/Projects");
    assert_eq!(files.data["args"], json!([projects]));
    assert_eq!(files.env("XDG_ACTIVATION_TOKEN"), "t");

    assert_eq!(
        session.open("explorer", &["~/a b"], "t").await.unwrap(),
        pid
    );
    let opened = stage.wait("explorer", "open").await;
    let address = format!("file://{}/a%20b", stage.path("home").display());
    assert_eq!(opened.data["explorer"], json!([address]));
    assert_eq!(opened.data["token"], true);
    assert_eq!(session.open("explorer", &[], "").await.unwrap(), pid);
    stage.wait("explorer", "activate").await;

    // Closed by the owner: it stays closed, until it is opened again.
    stage.order(&files, json!({"exit": 0}));
    stage.wait("explorer", "gone").await;
    let asked = std::time::Instant::now();
    let again = session.open("explorer", &[], "").await.unwrap();
    assert_ne!(again, pid);
    // Its end says enough. Nobody waits for an answer that can't come.
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(stage.started("explorer").await.pid, again);

    let blender = session.open("blender", &["~/x.blend"], "").await.unwrap();
    let blender_heard = stage.started("blender").await;
    assert_eq!(blender_heard.pid, blender);
    assert_eq!(
        blender_heard.data["args"],
        json!(["--open", stage.path("home/x.blend")])
    );
    let e = session.open("../../bin/sh", &[], "").await.unwrap_err();
    assert!(e.to_string().contains("os.doma.Error.NotFound"), "{e}");

    // Third-party apps are asked to end at sign-out, and don't hold it up.
    session.leave("sign-out").await.unwrap();
    stage.wait("blender", "asked to stop").await;
    assert!(stage.ended().await);
}

#[tokio::test]
async fn search_opens_although_it_always_runs() {
    let mut stage = Stage::new().await;
    stage.build("a", &["profile-service", "compositor", "search"]);
    stage.setup(json!({"shortcut": [{"keys": "Super+S", "open": "search"}]}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    let search = stage.started("search").await;
    let session = stage.session().await;
    let pid = session.open("search", &[], "").await.unwrap();
    assert_eq!(pid, search.pid);
    stage.wait("search", "activate").await;
    stage
        .find("the shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+S"
        })
        .await;
    stage.say(&compositor, json!({"type": "shortcut", "id": "Super+S"}));
    stage.wait("search", "activate").await;
    // Other parts aren't for opening.
    let e = session.open("compositor", &[], "").await.unwrap_err();
    assert!(e.to_string().contains("NotFound"), "{e}");
}

#[tokio::test]
async fn displays_night_light_and_keyboard_follow_the_profile() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    let displays =
        json!([{"name": "Dell U2723QE 7H3K", "x": 0, "y": 0, "width": 3840, "height": 2160}]);
    std::fs::write(stage.path("displays.json"), displays.to_string()).unwrap();
    let together = json!({"Dell U2723QE 7H3K + eDP-1": "duplicate"});
    std::fs::write(stage.path("projection.json"), together.to_string()).unwrap();
    // The same time twice is always night, whenever this runs.
    let setup = |on: bool, keyboard: &str| {
        json!({"system": {"keyboard": keyboard},
               "night-light": {"on": on, "warmth": 2700, "from": "20:00", "to": "20:00"}})
    };
    stage.setup(setup(true, "us"));
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    let sent = stage.wait("compositor", "set-displays").await;
    assert_eq!(sent.data["line"]["displays"], displays);
    assert_eq!(sent.data["line"]["projection"], together);
    let sent = stage.wait("compositor", "night-light").await;
    assert_eq!(sent.data["line"]["warmth"], 2700);

    // The owner changes the layouts. The next version of the system isn't built yet.
    stage.setup(setup(true, "us,de(neo)"));
    stage.order(&service, json!({"changed": ["system.keyboard"]}));
    let sent = stage.wait("compositor", "set-keyboard").await;
    assert_eq!(
        sent.data["line"],
        json!({"type": "set-keyboard", "layouts": "us,de", "variants": ",neo"})
    );

    // The same line has how the keys behave.
    let mut held = setup(true, "us,de(neo)");
    held["keyboard"] = json!({"repeat-after": 250});
    stage.setup(held);
    stage.order(&service, json!({"changed": ["keyboard.repeat-after"]}));
    let sent = stage.wait("compositor", "set-keyboard").await;
    assert_eq!(sent.data["line"]["keys"]["repeat-after"], 250);

    // Another compositor knows nothing of all that.
    let session = stage.session().await;
    session.replace(b.to_str().unwrap()).await.unwrap();
    let compositor = stage
        .find("the new compositor", |h| {
            h.build == "b" && h.who == "compositor" && h.what == "started"
        })
        .await;
    assert_eq!(compositor.option("--keyboard"), Some("us,de"));
    let sent = stage.wait("compositor", "set-keyboard").await;
    assert_eq!(sent.build, "b");
    assert_eq!(sent.data["line"]["keys"]["repeat-after"], 250);
    let sent = stage.wait("compositor", "set-displays").await;
    assert_eq!(sent.build, "b");
    let sent = stage.wait("compositor", "night-light").await;
    assert_eq!(sent.data["line"]["warmth"], 2700);

    stage.setup(setup(false, "us,de(neo)"));
    let service = stage
        .find("the new profile service", |h| {
            h.build == "b" && h.who == "profile-service" && h.what == "started"
        })
        .await;
    stage.order(&service, json!({"changed": ["night-light.on"]}));
    let sent = stage.wait("compositor", "night-light").await;
    assert_eq!(sent.data["line"], json!({"type": "night-light"}));
}

/// Waits until the compositor has been told exactly this.
async fn told(stage: &mut Stage, line: serde_json::Value) -> Heard {
    let what = line.to_string();
    stage
        .find(&what, |h| h.who == "compositor" && h.data["line"] == line)
        .await
}

fn awake(displays: bool, sleep: bool) -> serde_json::Value {
    json!({"type": "keep-awake", "displays": displays, "sleep": sleep})
}

#[tokio::test]
async fn what_happens_when_nobody_is_there_follows_the_profile_and_the_plug() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    let setup = |displays_off: serde_json::Value| {
        json!({
            "away": {"picture": 5, "password": 10, "displays-off": displays_off, "sleep": "never"},
            "away-on-battery": {"picture": "never", "password": 2, "displays-off": 3, "sleep": 30}
        })
    };
    stage.setup(setup(json!(15)));
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    let line = |off: u32| json!({"type": "away", "picture": 300, "password": 600, "displays-off": off, "after-sleep": true});
    told(&mut stage, line(900)).await;
    stage.plug(false).await;
    let battery = json!({"type": "away", "password": 120, "displays-off": 180, "sleep": 1800, "after-sleep": true});
    told(&mut stage, battery.clone()).await;
    stage.plug(true).await;
    told(&mut stage, line(900)).await;
    stage.setup(setup(json!(20)));
    stage.order(&service, json!({"changed": ["away.displays-off"]}));
    told(&mut stage, line(1200)).await;

    // Another compositor knows nothing of that.
    stage.plug(false).await;
    told(&mut stage, battery.clone()).await;
    let session = stage.session().await;
    session.replace(b.to_str().unwrap()).await.unwrap();
    assert_eq!(told(&mut stage, battery).await.build, "b");
}

/// The owner has turned the password off, for everything that this computer can run from.
#[tokio::test]
async fn without_a_password_sleeping_locks_nothing() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let setup = |on_battery: serde_json::Value| json!({"away": {"password": "never"}, "away-on-battery": {"password": on_battery}});
    stage.setup(setup(json!(10)));
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    // Somebody may open it on a train.
    told(&mut stage, json!({"type": "away", "after-sleep": true})).await;
    stage.setup(setup(json!("never")));
    stage.order(&service, json!({"changed": ["away-on-battery.password"]}));
    told(&mut stage, json!({"type": "away"})).await;
    let session = stage.session().await;
    session.leave("sleep").await.unwrap();
    stage.wait("logind", "suspend").await;
    assert!(!session.locked().await.unwrap());
    session.lock().await.unwrap();
    assert!(session.locked().await.unwrap());

    let mut stage = Stage::new().await;
    stage.has_no_battery();
    stage.build("a", LATE);
    stage.setup(setup(json!(10)));
    stage.sign_in("a").await;
    told(&mut stage, json!({"type": "away"})).await;
}

/// **Preview** in Display Properties. It locks nothing.
#[tokio::test]
async fn the_screen_saver_can_be_looked_at() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    session.preview_screen_saver().await.unwrap();
    stage.wait("compositor", "preview").await;
    assert!(!session.locked().await.unwrap());

    let mut stage = Stage::new().await;
    let older = LATE.iter().map(|part| match *part {
        "compositor" => "compositor=know-no-preview",
        other => other,
    });
    stage.build("a", &older.collect::<Vec<_>>());
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let session = stage.session().await;
    let e = session.preview_screen_saver().await.unwrap_err();
    assert!(e.to_string().contains("isn't supported here"), "{e}");
}

/// Nobody has a password yet, for example while Doma is being installed.
#[tokio::test]
async fn without_a_profile_nothing_happens_by_itself() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.sign_in("a").await;
    let nothing = json!({"type": "away", "after-sleep": true});
    told(&mut stage, nothing.clone()).await;
    let other = |h: &Heard| h.data["line"]["type"] == "away" && h.data["line"] != nothing;
    stage.started("taskbar").await;
    assert!(!stage.has_heard(other));
}

#[tokio::test]
async fn other_programs_keep_the_computer_awake_until_they_end() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let b = stage.build("b", LATE);
    // Another session manager goes on with it.
    stage.setup(json!({}));
    stage.sign_in("a").await;
    told(&mut stage, awake(false, false)).await;
    let session = stage.session().await;
    let address = format!("unix:path={}", stage.path("bus").display());
    let app = || async {
        let builder = zbus::connection::Builder::address(address.as_str());
        builder.build().await.unwrap()
    };
    let screen_saver = Some("org.freedesktop.ScreenSaver");
    let power = Some("org.freedesktop.PowerManagement");
    let (video, music) = (app().await, app().await);
    let playing = &("Browser", "Playing a video");
    let answer = video
        .call_method(
            screen_saver,
            "/ScreenSaver",
            screen_saver,
            "Inhibit",
            playing,
        )
        .await
        .unwrap();
    let cookie: u32 = answer.body().deserialize().unwrap();
    told(&mut stage, awake(true, false)).await;
    // Nobody else can take that back.
    let place = "/org/freedesktop/ScreenSaver";
    music
        .call_method(screen_saver, place, screen_saver, "UnInhibit", &(cookie,))
        .await
        .unwrap();
    let place = "/org/freedesktop/PowerManagement/Inhibit";
    let inhibit = Some("org.freedesktop.PowerManagement.Inhibit");
    music
        .call_method(
            power,
            place,
            inhibit,
            "Inhibit",
            &("Browser", "Playing music"),
        )
        .await
        .unwrap();
    told(&mut stage, awake(true, true)).await;

    session.replace(b.to_str().unwrap()).await.unwrap();
    assert_eq!(told(&mut stage, awake(true, true)).await.build, "b");
    video
        .call_method(
            screen_saver,
            "/ScreenSaver",
            screen_saver,
            "UnInhibit",
            &(cookie,),
        )
        .await
        .unwrap();
    told(&mut stage, awake(false, true)).await;
    // It crashes, and says nothing.
    drop(music);
    told(&mut stage, awake(false, false)).await;

    stage.block("shutdown:handle-power-key").await;
    stage.block("shutdown:sleep").await;
    told(&mut stage, awake(false, true)).await;
    stage.block("").await;
    told(&mut stage, awake(false, false)).await;
}

#[tokio::test]
async fn nobody_there_puts_the_computer_to_sleep_and_a_refusal_bothers_nobody() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    let refuses = (
        "sleep".to_owned(),
        "Backup".to_owned(),
        "It isn't done".to_owned(),
        "block".to_owned(),
        1000,
        1,
    );
    *stage.world.inhibitors.lock().unwrap() = vec![refuses];
    stage.say(&compositor, json!({"type": "sleep"}));
    let session = stage.session().await;
    // A question that is asked later is answered later.
    assert!(session.leave("sleep").await.is_err());
    stage.world.inhibitors.lock().unwrap().clear();
    stage.say(&compositor, json!({"type": "sleep"}));
    stage.wait("logind", "suspend").await;
    assert!(session.locked().await.unwrap());
    let notified = |h: &Heard| h.who == "notifications";
    assert!(!stage.has_heard(notified));
}

/// PipeWire in the session of the stage, with a loudspeaker. Says how many bytes each sound has and how loud it is. Whoever plays
/// the one for leaving never hears that it is over.
async fn loudspeaker(stage: &Stage) -> tokio::sync::mpsc::UnboundedReceiver<(usize, u32)> {
    use pulseaudio::protocol::{self as pulse, Command};
    use std::io::Cursor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    std::fs::create_dir_all(stage.path("run/pulse")).unwrap();
    let listener = tokio::net::UnixListener::bind(stage.path("run/pulse/native")).unwrap();
    let (tell, heard) = tokio::sync::mpsc::unbounded_channel();
    let leaves = bytes_of(stage, "leave");
    let talk = async move |mut client: tokio::net::UnixStream| {
        let version = pulse::MAX_VERSION;
        let (mut bytes, mut volume) = (0, 0);
        let mut head = [0; pulse::DESCRIPTOR_SIZE];
        while client.read_exact(&mut head).await.is_ok() {
            let about = pulse::read_descriptor(&mut Cursor::new(&head)).unwrap();
            let mut message = head.to_vec();
            message.resize(head.len() + about.length as usize, 0);
            client.read_exact(&mut message[head.len()..]).await.unwrap();
            if about.channel != u32::MAX {
                bytes += about.length as usize;
                continue;
            }
            let read = pulse::read_command_message(&mut Cursor::new(&message), version);
            let (tag, command) = read.unwrap();
            let mut reply = Vec::new();
            let into = &mut reply;
            match command {
                Command::Auth(_) => {
                    let auth = pulse::AuthReply {
                        version,
                        use_memfd: false,
                        use_shm: false,
                    };
                    pulse::write_reply_message(into, tag, &auth, version).unwrap();
                }
                Command::SetClientName(_) => {
                    let name = pulse::SetClientNameReply { client_id: 7 };
                    pulse::write_reply_message(into, tag, &name, version).unwrap();
                }
                Command::GetServerInfo => {
                    let server = pulse::ServerInfo {
                        default_sink_name: Some(c"built-in".into()),
                        ..Default::default()
                    };
                    pulse::write_reply_message(into, tag, &server, version).unwrap();
                }
                Command::GetSinkInfoList => {
                    let mut sink = pulse::SinkInfo::new_dummy(1);
                    sink.name = c"built-in".into();
                    sink.cvolume = pulse::ChannelVolume::norm(2);
                    pulse::write_reply_message(into, tag, &vec![sink], version).unwrap();
                }
                Command::GetSourceInfoList => {
                    let none: Vec<pulse::SourceInfo> = Vec::new();
                    pulse::write_reply_message(into, tag, &none, version).unwrap();
                }
                Command::CreatePlaybackStream(params) => {
                    // To the one that everything goes to.
                    assert!(params.sink_name.is_none() && !params.flags.no_move);
                    volume = params.cvolume.unwrap().channels()[0].as_u32();
                    let stream = pulse::CreatePlaybackStreamReply {
                        channel: 3,
                        sample_spec: params.sample_spec,
                        channel_map: params.channel_map,
                        ..Default::default()
                    };
                    pulse::write_reply_message(into, tag, &stream, version).unwrap();
                }
                Command::DrainPlaybackStream(_) => {
                    tell.send((bytes, volume)).unwrap();
                    if bytes != leaves {
                        pulse::write_ack_message(into, tag).unwrap();
                    }
                }
                _ => pulse::write_ack_message(into, tag).unwrap(),
            }
            client.write_all(&reply).await.unwrap();
        }
    };
    tokio::spawn(async move {
        loop {
            let (client, _) = listener.accept().await.unwrap();
            let talk = talk.clone();
            tokio::spawn(async move { talk(client).await });
        }
    });
    heard
}

/// Each sound of Doma has another length, so this tells them apart.
fn bytes_of(stage: &Stage, event: &str) -> usize {
    let file = stage.path(&format!("store/a/share/doma/sounds/{event}.wav"));
    std::fs::metadata(file).unwrap().len() as usize - 44
}

#[tokio::test]
async fn what_happens_is_heard_and_nothing_waits_for_a_sound_without_an_end() {
    let mut stage = Stage::new().await;
    for build in ["a", "b"] {
        let build = stage.build(build, LATE);
        doma_tunes::write(&build.join("share/doma/sounds")).unwrap();
    }
    stage.setup(json!({"sounds": {"volume": 50, "warning": "none", "from-tomorrow": "doma"}}));
    let mut heard = loudspeaker(&stage).await;
    stage.sign_in("a").await;
    let half = 0x8000;
    let mut next = async || {
        let next = tokio::time::timeout(Duration::from_secs(20), heard.recv());
        next.await.expect("no sound").unwrap()
    };
    assert_eq!(next().await, (bytes_of(&stage, "start"), half));

    // Another desktop is no other sign-in.
    let build = stage.path("store/b");
    let session = stage.session().await;
    session.replace(build.to_str().unwrap()).await.unwrap();

    let session = stage.session().await;
    session.sound("warning").await.unwrap();
    // It matters more than what is still to be heard, and the same twice is once.
    session.sound("wrong").await.unwrap();
    session.sound("wrong").await.unwrap();
    assert_eq!(next().await, (bytes_of(&stage, "wrong"), half));
    let unknown = session.sound("applause").await.unwrap_err().to_string();
    assert!(unknown.contains("no sound for"), "{unknown}");
    // The button Play
    session.hear("trash", "none").await.unwrap();
    session.hear("trash", "assets/gone.wav").await.unwrap();
    assert_eq!(next().await, (bytes_of(&stage, "trash"), half));

    session.leave("sign-out").await.unwrap();
    assert_eq!(next().await, (bytes_of(&stage, "leave"), half));
    assert!(stage.ended().await);
}

/// PipeWire in the session of the stage, with one app that plays until `quiet` is told.
async fn play(stage: &Stage) -> tokio::sync::oneshot::Sender<()> {
    use pulseaudio::protocol::{self as pulse, Command};
    use std::io::Cursor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    std::fs::create_dir_all(stage.path("run/pulse")).unwrap();
    let listener = tokio::net::UnixListener::bind(stage.path("run/pulse/native")).unwrap();
    let (quiet, mut told) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let version = pulse::MAX_VERSION;
        let mut plays = true;
        loop {
            let (mut client, _) = listener.accept().await.unwrap();
            loop {
                let mut head = [0; pulse::DESCRIPTOR_SIZE];
                let mut reply = Vec::new();
                tokio::select! {
                    read = client.read_exact(&mut head) => if read.is_err() { break },
                    _ = &mut told, if plays => {
                        plays = false;
                        let event = pulse::SubscriptionEvent {
                            event_facility: pulse::SubscriptionEventFacility::SinkInput,
                            event_type: pulse::SubscriptionEventType::Removed,
                            index: Some(1),
                        };
                        let event = Command::SubscribeEvent(event);
                        pulse::write_command_message(&mut reply, u32::MAX, &event, version).unwrap();
                        client.write_all(&reply).await.unwrap();
                        continue;
                    }
                }
                let length = pulse::read_descriptor(&mut Cursor::new(&head));
                let mut message = head.to_vec();
                message.resize(head.len() + length.unwrap().length as usize, 0);
                client.read_exact(&mut message[head.len()..]).await.unwrap();
                let read = pulse::read_command_message(&mut Cursor::new(&message), version);
                let (tag, command) = read.unwrap();
                let into = &mut reply;
                match command {
                    Command::Auth(_) => {
                        let auth = pulse::AuthReply {
                            version,
                            use_memfd: false,
                            use_shm: false,
                        };
                        pulse::write_reply_message(into, tag, &auth, version).unwrap();
                    }
                    Command::SetClientName(_) => {
                        let name = pulse::SetClientNameReply { client_id: 7 };
                        pulse::write_reply_message(into, tag, &name, version).unwrap();
                    }
                    Command::GetSinkInputInfoList => {
                        let song = pulse::SinkInputInfo {
                            name: c"Song".into(),
                            cvolume: pulse::ChannelVolume::norm(2),
                            ..Default::default()
                        };
                        let list = Vec::from_iter(plays.then_some(song));
                        pulse::write_reply_message(into, tag, &list, version).unwrap();
                    }
                    _ => pulse::write_ack_message(into, tag).unwrap(),
                }
                client.write_all(&reply).await.unwrap();
            }
        }
    });
    quiet
}

#[tokio::test]
async fn music_keeps_the_computer_from_sleeping_until_it_ends() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({}));
    let quiet = play(&stage).await;
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    told(&mut stage, awake(false, false)).await;
    stage.say(&compositor, json!({"type": "sleep"}));
    told(&mut stage, awake(false, true)).await;
    quiet.send(()).unwrap();
    told(&mut stage, awake(false, false)).await;
    let suspends = |h: &Heard| h.what == "suspend";
    assert!(!stage.has_heard(suspends), "the minutes count again first");
    // The compositor has counted them, and nothing plays any more.
    stage.say(&compositor, json!({"type": "sleep"}));
    stage.wait("logind", "suspend").await;
}

#[tokio::test]
async fn the_time_zone_follows_the_profile_and_not_the_copy_in_the_system() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    // No computer that runs this is there.
    let setup = |zone: &str| json!({"system": {"time-zone": zone, "automatic-time": true}});
    let copy = setup("Antarctica/Troll").to_string();
    std::fs::write(stage.path("system/doma/setup.json"), copy).unwrap();
    // The same time twice is always night. The compositor hears of it once the profile has been read.
    let night = json!({"on": true, "warmth": 2700, "from": "20:00", "to": "20:00"});
    stage.setup(json!({"night-light": night}));
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    stage.wait("compositor", "night-light").await;

    let mut changed = setup("Antarctica/Vostok");
    changed["night-light"] = night;
    stage.setup(changed);
    stage.order(&service, json!({"changed": ["system.time-zone"]}));
    let asked = stage.wait("timedated", "time-zone").await;
    assert_eq!(asked.data, "Antarctica/Vostok");
}

/// For a profile with a mistake in it, the profile service has the copy of the running system, too.
#[tokio::test]
async fn the_time_zone_stays_while_the_profile_has_a_mistake() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let night = json!({"on": true, "warmth": 2700, "from": "20:00", "to": "20:00"});
    let setup = |zone: &str| json!({"system": {"time-zone": zone}, "night-light": night});
    stage.setup(setup("Antarctica/Troll"));
    std::fs::write(stage.path("broken"), "").unwrap();
    stage.sign_in("a").await;
    let service = stage.started("profile-service").await;
    stage.wait("compositor", "night-light").await;

    // Somebody has repaired it.
    stage.setup(setup("Antarctica/Vostok"));
    std::fs::remove_file(stage.path("broken")).unwrap();
    stage.order(&service, json!({"changed": ["profile"]}));
    let asked = stage.wait("timedated", "time-zone").await;
    assert_eq!(asked.data, "Antarctica/Vostok");
}

// ---- Around it ----

#[tokio::test]
async fn at_rest_it_never_wakes_up() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    stage.setup(json!({"shortcut": [{"keys": "Super+B", "open": "explorer"}]}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    stage.wait("systemd", "start").await;
    stage
        .find("the shortcuts", |h| {
            h.what == "set-shortcuts" && h.data["line"]["list"][0]["id"] == "Super+B"
        })
        .await;
    let pid = stage.pid();
    let wakes = || {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let line = status
            .lines()
            .find(|line| line.starts_with("voluntary_ctxt_switches"))
            .unwrap();
        line.split_whitespace()
            .last()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    // Nothing is waited for here. Time has to pass to see whether something happens in it. The first of these windows may
    // still catch the end of the start.
    let mut last = wakes();
    let mut quiet = 0;
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = wakes();
        quiet = if now == last { quiet + 1 } else { 0 };
        last = now;
        if quiet == 3 {
            return;
        }
    }
    panic!("it woke up again and again\n{}", stage.log());
}

#[tokio::test]
async fn there_is_only_one_session() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    stage.started("taskbar").await;
    let (content, text) = stage.run("a", &[]).await;
    assert!(
        !content && text.contains("Another Doma session is running"),
        "{text}"
    );
    // It has done no harm.
    assert_eq!(stage.app().await.talk().await, "a/compositor");
    assert_eq!(stage.parts().await["taskbar"].state, "running");
}

#[tokio::test]
async fn the_greeter_ends_its_session() {
    let mut stage = Stage::new().await;
    stage.build("a", PARTS);
    let store = stage.path("store");
    let store = store.to_str().unwrap();
    stage.start("a", &["--greeter", "--store", store]).await;
    let compositor = stage.started("compositor").await;
    assert!(compositor.has("--greeter") && !compositor.has("--wayland-fd"));
    let greeter = stage.started("greeter").await;
    let shell = stage.path("run/doma/wayland-shell");
    assert_eq!(greeter.env("WAYLAND_DISPLAY"), shell.to_string_lossy());
    assert!(!stage.path("run/wayland-doma-0").exists());
    let build = stage.build("b", PARTS);
    let session = stage.session().await;
    let e = session.replace(build.to_str().unwrap()).await.unwrap_err();
    assert!(e.to_string().contains("next sign-in"), "{e}");
    stage.order(&greeter, json!({"exit": 0}));
    assert!(stage.ended().await);
    assert!(stage.has_heard(|h| h.who == "compositor" && h.what == "asked to stop"));
    assert!(!stage.has_heard(|h| h.who == "taskbar" || h.who == "profile-service"));
}

#[tokio::test]
async fn in_a_window_it_leaves_the_desktop_around_it_alone() {
    let mut stage = Stage::new().await;
    stage.build("a", &["profile-service", "compositor=no-x11", "taskbar"]);
    stage.setup(json!({}));
    let mut command = stage.command_in_a_window("a");
    stage.manager = Some(command.spawn().unwrap());
    let compositor = stage.started("compositor").await;
    assert_eq!(compositor.env("WAYLAND_DISPLAY"), "outer-0");
    let taskbar = stage.started("taskbar").await;
    // There are no older apps in here, and they mustn't end up in the desktop outside.
    assert_eq!(taskbar.env("DISPLAY"), "");
    let session = stage.session().await;
    for how in ["shut-down", "restart", "sleep"] {
        let e = session.leave(how).await.unwrap_err().to_string();
        assert!(e.contains("doesn't have the computer to itself"), "{e}");
    }
    // The compositor's window is closed.
    stage.say(&compositor, json!({"type": "leave", "how": "sign-out"}));
    assert!(stage.ended().await);
    assert!(!stage.has_heard(|h| h.who == "logind" || h.who == "systemd"));
}

#[tokio::test]
async fn a_virtual_screen_has_everything_of_its_own() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    stage.setup(json!({"system": {"time-zone": "Antarctica/Vostok"}}));
    let screen = stage.path("a screen");
    let mut command = stage.command_in_a_window("a");
    command
        .args(["--virtual", screen.to_str().unwrap()])
        .args(["--display", "1440x900", "--", "--renderer", "pixman"])
        .env("SSH_AUTH_SOCK", "/the/owners/keys")
        .env("DOMA_PROFILE", "/the/owners/profile")
        .env("DOMA_SEED", "7");
    stage.manager = Some(command.spawn().unwrap());
    let compositor = stage.started("compositor").await;
    let arguments = compositor.data["args"].as_array().unwrap();
    assert_eq!(
        arguments[..4],
        ["--display", "1440x900", "--renderer", "pixman"]
    );
    assert!(compositor.has("headless") && compositor.has("--screen-fd"));
    let taskbar = stage.started("taskbar").await;
    for part in [&compositor, &taskbar] {
        for name in ["SSH_AUTH_SOCK", "DOMA_PROFILE", "XDG_SESSION_ID"] {
            assert_eq!(part.env(name), "", "{name}");
        }
        assert_eq!(part.env("HOME"), screen.join("home").to_string_lossy());
        assert_eq!(part.env("DOMA_SCREEN"), "a screen");
        assert_eq!(part.env("DOMA_SEED"), "7");
        // The apps of the profile come before those of the system, and their programs after all others.
        let apps = screen.join("apps");
        assert_eq!(part.env("DOMA_APPS"), apps.to_string_lossy());
        assert_eq!(
            part.env("DOMA_STORE"),
            screen.join("store").to_string_lossy()
        );
        let list = |name: &str| std::env::split_paths(&part.env(name)).collect::<Vec<_>>();
        let first = [apps.join("profile/share"), screen.join("system/sw/share")];
        assert_eq!(list("XDG_DATA_DIRS")[..2], first);
        // Apps from Flathub and from files are found by everybody, too.
        let doma = screen.join("home/.local/share/doma");
        let last = [doma.join("downloads"), doma.join("flathub")];
        assert!(list("XDG_DATA_DIRS").ends_with(&last));
        assert_eq!(list("PATH").last(), Some(&apps.join("profile/bin")));
        let bus = part.env("DBUS_SESSION_BUS_ADDRESS");
        assert!(bus.contains("a%20screen/bus.sock"), "{bus}");
        assert_eq!(bus, part.env("DBUS_SYSTEM_BUS_ADDRESS"));
    }
    assert_eq!(compositor.env("WAYLAND_DISPLAY"), "");
    assert!(screen.join("run/doma/screen.sock").exists());

    let bus = zbus::connection::Builder::address(taskbar.env("DBUS_SESSION_BUS_ADDRESS"))
        .build()
        .await
        .unwrap();
    let session = doma_bus::SessionProxy::new(&bus).await.unwrap();
    assert!(session.parts().await.unwrap().contains("taskbar"));

    // All of that stays when another session manager takes over.
    let b = stage.build("b", EARLY);
    session.replace(b.to_str().unwrap()).await.unwrap();
    assert_eq!(stage.manager_from(), "b", "{}", stage.log());
    let next = stage.started("compositor").await;
    assert_eq!(next.data["args"].as_array().unwrap()[..4], arguments[..4]);
    assert_eq!(next.data["env"], compositor.data["env"]);
    let outside = zbus::fdo::DBusProxy::new(&stage.bus).await.unwrap();
    let taken = outside.name_has_owner("os.doma.Session".try_into().unwrap());
    assert!(!taken.await.unwrap());
    session.leave("sign-out").await.unwrap();
    assert!(stage.ended().await);
    let around = ["logind", "systemd", "timedated"];
    assert!(!stage.has_heard(|h| around.contains(&h.who.as_str())));
}

#[tokio::test]
async fn whoever_starts_a_virtual_screen_can_bring_its_sockets() {
    use std::os::fd::AsRawFd;
    let mut stage = Stage::new().await;
    stage.build("a", &["compositor"]);
    let sockets = ["screen", "owner"]
        .map(|name| std::os::unix::net::UnixListener::bind(stage.path(name)).unwrap());
    let numbers = sockets.each_ref().map(|s| s.as_raw_fd().to_string());
    let inherited = |yes: bool| {
        let flags = if yes {
            rustix::io::FdFlags::empty()
        } else {
            rustix::io::FdFlags::CLOEXEC
        };
        for socket in &sockets {
            rustix::io::fcntl_setfd(socket, flags).unwrap();
        }
    };
    let screen = stage.path("screen-1");
    let mut command = stage.command_in_a_window("a");
    command.args(["--virtual", screen.to_str().unwrap()]).args([
        "--screen-fd",
        &numbers[0],
        "--screen-owner-fd",
        &numbers[1],
    ]);
    inherited(true);
    let child = command.spawn();
    inherited(false);
    stage.manager = Some(child.unwrap());

    // Also the second compositor gets them.
    for _ in 0..2 {
        let compositor = stage.started("compositor").await;
        assert_eq!(compositor.option("--screen-fd"), Some(&*numbers[0]));
        assert_eq!(compositor.option("--screen-owner-fd"), Some(&*numbers[1]));
        let open = compositor.data["fds"].as_array().unwrap();
        for number in &numbers {
            assert!(open.contains(&json!(number.parse::<i64>().unwrap())));
        }
        stage.order(&compositor, json!({"crash": true}));
    }
    assert!(!screen.join("run/doma/screen.sock").exists());
}

#[tokio::test]
async fn missing_surroundings_are_explained() {
    let stage = Stage::new().await;
    stage.build("a", &["compositor"]);
    stage.build("empty", &[]);
    for (build, arguments, says) in [
        ("empty", &[][..], "doma-compositor is missing"),
        ("none", &[], "There is no Doma build at"),
        (
            "a",
            &["--ready-fd", "99"],
            "--ready-fd 99 isn't an open descriptor",
        ),
        ("a", &["--virtual", "/proc/nothing"], "can't be created"),
        (
            "a",
            &["--virtual", "/x", "--ready-fd", "9", "--screen-fd", "9"],
            "a number of its own",
        ),
    ] {
        let (content, text) = stage.run(build, arguments).await;
        assert!(!content && text.contains(says), "{text}");
    }
}

/// An app that plays something.
struct Player {
    name: &'static str,
    playing: bool,
    told: tokio::sync::mpsc::UnboundedSender<(&'static str, &'static str)>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play_pause(&mut self) {
        self.playing = !self.playing;
        self.told.send((self.name, "play or pause")).unwrap();
    }

    fn next(&self) {
        self.told.send((self.name, "next")).unwrap();
    }

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        if self.playing { "Playing" } else { "Paused" }
    }
}

#[tokio::test]
async fn the_key_for_play_is_for_whatever_plays() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    let (told, mut hears) = tokio::sync::mpsc::unbounded_channel();
    let mut players = Vec::new();
    let address = format!("unix:path={}", stage.path("bus").display());
    for (name, playing) in [("browser", false), ("music", true)] {
        let player = Player {
            name,
            playing,
            told: told.clone(),
        };
        let bus = zbus::connection::Builder::address(address.as_str())
            .name(format!("org.mpris.MediaPlayer2.{name}"))
            .serve_at("/org/mpris/MediaPlayer2", player);
        players.push(bus.build().await.unwrap());
    }
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    let mut press = async |keys: &str| {
        stage.say(&compositor, json!({"type": "shortcut", "id": keys}));
        let heard = tokio::time::timeout(std::time::Duration::from_secs(20), hears.recv());
        heard.await.expect("no player heard the key").unwrap()
    };
    assert_eq!(press("XF86AudioPlay").await, ("music", "play or pause"));
    // Both are silent now, and it goes on where it stopped.
    assert_eq!(press("XF86AudioPlay").await, ("music", "play or pause"));
    assert_eq!(press("XF86AudioNext").await, ("music", "next"));
    // Without it, the other one is left.
    players.pop().unwrap().close().await.unwrap();
    assert_eq!(press("XF86AudioPlay").await, ("browser", "play or pause"));
}

#[tokio::test]
async fn mice_and_touchpads_follow_the_profile_and_the_key_of_the_touchpad_writes_it() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let setup = |on: bool| {
        json!({"mouse": {"left-handed": true, "speed": -3, "something-new": 7},
               "touchpad": {"on": on, "right-button": "somewhere-new", "tap": false}})
    };
    stage.setup(setup(true));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    let service = stage.started("profile-service").await;
    // It hears about the key.
    stage.named("os.doma.App.taskbar").await;
    // What only a newer version knows doesn't matter, and what is missing is as in a new profile.
    let sent = stage.wait("compositor", "set-pointing").await.data["line"].clone();
    let says = |key: &str| sent[key].clone();
    assert_eq!(says("left-handed"), true);
    assert_eq!(
        (says("mouse-speed"), says("double-click")),
        (json!(-3), json!(400))
    );
    assert_eq!(
        (says("tap"), says("two-finger-press")),
        (json!(false), json!(false))
    );
    assert_eq!(
        (says("touchpad"), says("trackpoint")),
        (json!(true), json!(true))
    );

    // The key is quick, and the profile hears of it afterwards. Only this computer has that touchpad.
    stage.say(
        &compositor,
        json!({"type": "shortcut", "id": "XF86TouchpadToggle"}),
    );
    stage.wait("compositor", "touchpad").await;
    stage.say(&compositor, json!({"type": "touchpad", "on": false}));
    let shown = stage.wait("taskbar", "action").await;
    assert_eq!(shown.data["name"], "touchpad-off");
    let wrote = stage.wait("profile-service", "apply").await;
    assert_eq!(
        wrote.data["changes"],
        json!([{"do": "set", "key": "touchpad.on", "value": false, "computers": {"only": ["thinkpad"]}}])
    );

    // Then the switch in the window turns it on again.
    stage.setup(setup(true));
    stage.order(&service, json!({"changed": ["touchpad.on"]}));
    let sent = stage.wait("compositor", "set-pointing").await;
    assert_eq!(sent.data["line"]["touchpad"], true);
}

#[tokio::test]
async fn apps_hear_how_large_the_pointer_is() {
    let mut stage = Stage::new().await;
    stage.build("a", LATE);
    let setup = |size: &str| json!({"mouse": {"pointer-size": size}});
    stage.setup(setup("normal"));
    stage.sign_in("a").await;
    stage.started("compositor").await;
    let service = stage.started("profile-service").await;
    let first = stage.wait("systemd", "environment").await.data.to_string();
    assert!(!first.contains("XCURSOR_SIZE"), "{first}");
    let sent = stage.wait("compositor", "set-pointing").await;
    assert_eq!(sent.data["line"]["pointer-size"], 24);

    stage.setup(setup("very-large"));
    stage.order(&service, json!({"changed": ["mouse.pointer-size"]}));
    let sent = stage.wait("compositor", "set-pointing").await;
    assert_eq!(sent.data["line"]["pointer-size"], 72);
    loop {
        let heard = stage.wait("systemd", "environment").await.data.to_string();
        if heard.contains("XCURSOR_SIZE=72") {
            break;
        }
    }
}

/// With the proxy, ordinary Doma apps get an absolute path to the app socket. The portal
/// client uses that path as given. Both the capture and the selection layers need the shell.
#[tokio::test]
async fn shift_print_starts_snipping_on_the_shell_socket() {
    let mut stage = Stage::new().await;
    stage.build("a", &[PARTS, &["snipping"]].concat());
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    stage.started("taskbar").await;
    stage.say(
        &compositor,
        json!({"type": "shortcut", "id": "Shift+Print"}),
    );
    let tool = stage.started("snipping").await;
    assert_eq!(tool.data["args"], json!(["doma:snipping/area"]));
    assert_eq!(
        tool.env("WAYLAND_DISPLAY"),
        stage.path("run/doma/wayland-shell").to_string_lossy()
    );
    stage
        .session()
        .await
        .open("settings", &[], "")
        .await
        .unwrap();
    let settings = stage.started("settings").await;
    assert_eq!(
        settings.env("WAYLAND_DISPLAY"),
        stage.path("run/doma/wayland-direct").to_string_lossy()
    );
}

/// In place of `doma-question`. It says what it was asked through one pipe, and waits at another one for what it answers.
fn question(stage: &Stage) {
    for pipe in ["asked", "answer"] {
        let made = std::process::Command::new("mkfifo")
            .arg(stage.path(pipe))
            .status();
        assert!(made.unwrap().success());
    }
    let root = stage.root.display();
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = opens ] || exit 2\n: > {root}/window\nread -r question\n\
         echo \"$question\" > {root}/asked\nread -r answer < {root}/answer\necho \"$answer\"\n"
    );
    let program = stage.path("store/a/bin/doma-question");
    std::fs::write(&program, script).unwrap();
    let may_run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&program, may_run).unwrap();
}

/// What the next window asks.
async fn asked(stage: &Stage) -> serde_json::Value {
    let pipe = stage.path("asked");
    let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(pipe).unwrap());
    let text = tokio::time::timeout(Duration::from_secs(20), read).await;
    let text = text.unwrap_or_else(|_| panic!("nobody was asked\n{}", stage.log()));
    serde_json::from_str(&text.unwrap()).unwrap()
}

/// Waits until a file says this.
async fn says(stage: &Stage, file: &str, what: &str) {
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
    let (file, what) = (stage.path(file), what.to_owned());
    let wait = tokio::task::spawn_blocking(move || {
        let folder = file.parent().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        let changes = inotify::init(CreateFlags::CLOEXEC).unwrap();
        inotify::add_watch(&changes, folder, WatchFlags::MOVED_TO).unwrap();
        let mut buffer = [std::mem::MaybeUninit::uninit(); 1024];
        let mut news = inotify::Reader::new(&changes, &mut buffer);
        while !std::fs::read_to_string(&file).is_ok_and(|text| text.contains(&what)) {
            assert!(!news.next().unwrap().events().contains(ReadFlags::IGNORED));
        }
    });
    let done = tokio::time::timeout(Duration::from_secs(20), wait).await;
    done.unwrap_or_else(|_| panic!("the file never said it\n{}", stage.log()))
        .unwrap();
}

#[tokio::test]
async fn an_app_asks_before_it_takes_over_what_another_one_opens() {
    let mut stage = Stage::new().await;
    stage.build("a", EARLY);
    question(&stage);
    let folder = stage.path("share/applications");
    std::fs::create_dir_all(&folder).unwrap();
    let app = |name: &str, kinds: &str| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\nMimeType={kinds}\n"
        );
        std::fs::write(folder.join(format!("{name}.desktop")), text).unwrap();
    };
    let web = "x-scheme-handler/https";
    app("Firefox", web);
    stage.setup(json!({}));
    stage.sign_in("a").await;
    let compositor = stage.started("compositor").await;
    let list = "home/.config/doma-mimeapps.list";
    says(&stage, list, &format!("\n{web}=Firefox.desktop\n")).await;

    // Somebody installs it, and keeps Firefox.
    app("ChatGPT", web);
    let question = json!({"app": "ChatGPT", "icon": "", "more": 0,
                          "kinds": [{"kind": "Web addresses", "now": "Firefox"}]});
    assert_eq!(asked(&stage).await, question);
    std::fs::write(stage.path("answer"), "{\"answer\":\"keep\"}\n").unwrap();
    says(&stage, "home/.local/state/doma/openers.json", "ChatGPT").await;

    // Then it sets itself, and this time it may.
    let theirs = format!("[Default Applications]\n{web}=ChatGPT.desktop\n");
    std::fs::write(stage.path("home/.config/mimeapps.list"), &theirs).unwrap();
    assert_eq!(asked(&stage).await, question);
    let text = std::fs::read_to_string(stage.path(list)).unwrap();
    assert!(
        text.contains(&format!("\n{web}=Firefox.desktop\n")),
        "{text}"
    );
    assert!(!stage.has_heard(|h| h.what == "apply"));
    let yes = "{\"answer\":\"use\",\"kinds\":[0],\"quiet\":false}\n";
    std::fs::write(stage.path("answer"), yes).unwrap();
    let wrote = stage.wait("profile-service", "apply").await;
    assert_eq!(
        wrote.data["changes"],
        json!([{"do": "set", "key": format!("open-with.{web}"), "value": "ChatGPT", "computers": "all"}])
    );
    says(&stage, list, &format!("\n{web}=ChatGPT.desktop")).await;
    let kept = std::fs::read_to_string(stage.path("home/.config/mimeapps.list")).unwrap();
    assert_eq!(kept, theirs, "it belongs to others");

    // Nobody can answer behind the lock screen. Until then, the new link opens nothing.
    let session = stage.session().await;
    session.lock().await.unwrap();
    stage.started("lock").await;
    std::fs::remove_file(stage.path("window")).unwrap();
    app("Claude", "x-scheme-handler/claude");
    says(&stage, list, "\nx-scheme-handler/claude=Claude.desktop\n").await;
    let text = std::fs::read_to_string(stage.path(list)).unwrap();
    assert!(
        text.contains("\n[Removed Associations]\nx-scheme-handler/claude="),
        "{text}"
    );
    assert!(!stage.path("window").exists());
    stage.say(&compositor, json!({"type": "lock", "state": "open"}));
    let asked = asked(&stage).await;
    assert_eq!(
        asked["kinds"],
        json!([{"kind": "Addresses with claude:", "now": null}])
    );
    // The session ends with its window.
    stage.session().await.leave("sign-out").await.unwrap();
    assert!(stage.ended().await);
}
