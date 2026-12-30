//! Services as a person sees it: clicks and keys through the real layout, with a made-up systemd on a real bus.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-services --test window` writes a picture of every state.

use doma_bus::types::{Pending, PendingState};
use doma_profile::{Activation, Change, Difference, Setup};
use doma_services::app::{APP, Msg, Services};
use doma_services::outside::{Known, Line, Outside};
use doma_services::rows::Key;
use doma_toolkit::{Cx, Harness};
use doma_units::act::{Act, act};
use doma_units::fake::{Bus, FakeSystemd, Unit, runs, waits};
use doma_units::systemd;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// The computer around the window.
struct Studio {
    bus: Bus,
    systemd: FakeSystemd,
    known: watch::Sender<Known>,
    /// What was written into the profile, and whether it was built.
    written: Mutex<Vec<(Vec<Change>, bool)>>,
    opened: Mutex<Vec<String>>,
    looks: Mutex<usize>,
}

#[derive(Clone)]
struct Pretended(Arc<Studio>);

impl Outside for Pretended {
    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let studio = self.0.clone();
        cx.listen(|sender| async move {
            let bus = studio.bus.connect().await.unwrap();
            // The listeners mustn't keep the test's bus alive.
            drop(studio);
            let tell = |services| {
                sender.send(Msg::Services(false, services));
                true
            };
            let _ = systemd::follow(&bus, tell).await;
            sender.send(Msg::Services(false, None));
        });
        let mut profile = self.0.known.subscribe();
        cx.listen(|sender| async move {
            loop {
                let known = profile.borrow_and_update().clone();
                sender.send(Msg::Known(Some(Box::new(known))));
                if profile.changed().await.is_err() {
                    break;
                }
            }
        });
    }

    fn memory(&mut self, groups: Vec<(Key, String)>, cx: &mut Cx<Msg>) {
        *self.0.looks.lock().unwrap() += 1;
        let megabytes = |key: &Key| (key.unit.len() as u64 * 7) << 20;
        let all = groups
            .into_iter()
            .map(|(key, _)| (key.clone(), megabytes(&key)))
            .collect();
        cx.spawn(async move { Msg::Memory(all) });
    }

    fn lines(&mut self, key: Key, cx: &mut Cx<Msg>) {
        let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_microsecond();
        let lines: Vec<Line> = vec![
            (
                at("2026-05-14T09:12:04Z"),
                "Loading containers: start.".into(),
            ),
            (
                at("2026-05-14T09:12:06Z"),
                "API listen on /run/docker.sock".into(),
            ),
            (
                at("2026-05-14T13:41:50Z"),
                "A very long line that says far too much ".repeat(9),
            ),
        ];
        cx.spawn(async move { Msg::Lines(key, lines) });
    }

    fn act(&mut self, key: Key, what: Act, cx: &mut Cx<Msg>) {
        let studio = self.0.clone();
        cx.spawn(async move {
            let bus = studio.bus.connect().await.unwrap();
            let did = act(&bus, &key.unit, what)
                .await
                .map_err(|refusal| refusal.text().to_owned());
            Msg::Did(key, what, did)
        });
    }

    fn write(&mut self, changes: Vec<Change>, build: bool, cx: &mut Cx<Msg>) {
        let mut known = self.0.known.borrow().clone();
        for change in &changes {
            let (key, value) = match change {
                Change::Set { key, value, .. } => (key, Some(value.clone())),
                Change::Unset { key, .. } => (key, None),
                _ => panic!("{change:?}"),
            };
            if let Some(name) = key.strip_prefix("services.") {
                known
                    .setup
                    .services
                    .insert(name.into(), value == Some(true.into()));
            } else if let Some(name) = key.strip_prefix("service-start.") {
                match value {
                    Some(value) => known
                        .setup
                        .service_start
                        .insert(name.into(), value.as_str().unwrap().into()),
                    None => known.setup.service_start.remove(name),
                };
            }
            let difference = Difference {
                key: key.clone(),
                text: "Something".into(),
                activation: Activation::Rebuild,
                sensitive: false,
                computers: Vec::new(),
            };
            let pending = Pending {
                difference,
                state: PendingState::Building,
                snapshot: None,
                error: None,
                log: None,
            };
            known.pending.extend(build.then_some(pending));
        }
        self.0.written.lock().unwrap().push((changes, build));
        self.0.known.send_replace(known);
        cx.spawn(async { Msg::Written(Ok(())) });
    }

    fn open(&mut self, app: &str, what: Vec<String>, _: &mut Cx<Msg>) {
        self.0
            .opened
            .lock()
            .unwrap()
            .push([vec![app.to_owned()], what].concat().join(" "));
    }
}

type App = Harness<Services>;

fn studio(units: Vec<(&str, Unit)>) -> Arc<Studio> {
    let _runtime = doma_toolkit::enter_runtime();
    let bus = Bus::start().unwrap();
    let address = bus.address.clone();
    let units: Vec<(String, Unit)> = units
        .into_iter()
        .map(|(name, unit)| (name.to_owned(), unit))
        .collect();
    let (tell, systemd) = std::sync::mpsc::channel();
    tokio::spawn(async move {
        let own = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .unwrap();
        tell.send(FakeSystemd::serve(&own, units).await.unwrap())
            .unwrap();
    });
    let setup: Setup = serde_json::from_value(json!({
        "schema": 1, "name": "Studio", "build": "0.2.2",
        "services": {"printing": false, "bluetooth": true, "tailscale": true, "search-index": true},
    }))
    .unwrap();
    Arc::new(Studio {
        bus,
        systemd: systemd.recv_timeout(Duration::from_secs(20)).unwrap(),
        known: watch::Sender::new(Known {
            setup,
            pending: Vec::new(),
        }),
        written: Mutex::default(),
        opened: Mutex::default(),
        looks: Mutex::default(),
    })
}

fn usual() -> Vec<(&'static str, Unit)> {
    vec![
        (
            "docker",
            Unit {
                triggered: true,
                ..runs("Docker Application Container Engine")
            },
        ),
        ("bluetooth", runs("Bluetooth service")),
        ("fwupd", waits("Firmware update daemon")),
        ("ipp-usb", waits("Daemon for IPP over USB printer support")),
        ("paperless-web", runs("Paperless web server")),
        ("tailscaled", runs("Tailscale node agent")),
        ("NetworkManager", runs("Network Manager")),
        ("greetd", runs("Greeter daemon")),
        ("systemd-logind", runs("User Login Management")),
        (
            "systemd-tmpfiles-setup",
            Unit {
                kind: "oneshot".into(),
                ..runs("Create System Files")
            },
        ),
        (
            "logrotate-checkconf",
            Unit {
                breaks: true,
                ..runs("Logrotate configuration check")
            },
        ),
        ("polkit", runs("Authorization Manager")),
    ]
}

fn open_at(studio: &Arc<Studio>, args: &[&str]) -> App {
    let pretended = Pretended(studio.clone());
    let words = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut app = Harness::with(APP, 1.0, Value::Null, words, move |start, cx| {
        Services::with(pretended.clone(), start, cx)
    });
    let opens = args.iter().any(|arg| arg.contains("properties/"));
    // The window with the properties is in front of the list.
    let first = if opens {
        "service.what"
    } else {
        "services.list"
    };
    app.wait_until("the list is there", |app| app.has(first));
    app
}

fn picture(app: &mut App, window: &str, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.set_scale(1.5);
        let folder = std::path::Path::new(&folder);
        doma_toolkit::write_png(&app.picture_of(window), folder.join(format!("{name}.png")))
            .unwrap();
        app.set_scale(1.0);
    }
}

fn state(app: &App, unit: &str) -> String {
    app.node(&format!("services.row.{unit}"))
        .value
        .unwrap_or_default()
}

#[test]
fn profile_has_the_list_choices_but_a_link_only_reveals_one_service() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &["doma:services/NetworkManager"]);
    let defaults = json!({"system":false, "columns":{"widths":{}}});
    assert!(app.has("services.row.NetworkManager"));
    assert_eq!(app.preferences(), defaults);
    app.click("services.list.column.name");
    let sorted = app.preferences();
    assert_eq!(sorted["columns"]["backwards"], true);
    assert_eq!(sorted["system"], false);
    app.set_preferences(sorted);
    assert!(app.has("services.row.NetworkManager"));

    app.click("services.system");
    app.click("services.menu.view");
    app.click("services.system.menu");
    let choices = app.preferences();
    assert_eq!(choices["system"], true);
    assert!(app.saved()["app"].is_null());
    app.restart_with(json!({"app":{"system":false, "columns":{"sort":"memory"}}}));
    app.wait_until("the list is there", |app| app.has("services.list"));
    assert!(app.has("services.row.NetworkManager"));
    assert_eq!(app.preferences(), choices);
    app.set_preferences(json!({}));
    assert!(!app.has("services.row.NetworkManager"));
    assert_eq!(app.preferences(), defaults);
    app.set_preferences(json!({"system":true, "columns":{"widths":{"state":120.0}}}));
    assert!(app.has("services.row.NetworkManager"));
    assert_eq!(app.preferences()["columns"]["widths"]["state"], 120.0);
    app.click("services.system");
    assert_eq!(app.preferences()["system"], false);
    assert!(studio.written.lock().unwrap().is_empty());
    drop(app);
    assert!(
        Arc::try_unwrap(studio).is_ok(),
        "a listener kept the bus alive"
    );
}

#[test]
fn what_somebody_may_want_shows_and_the_rest_with_the_tick() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &[]);
    picture(&mut app, "services", "list");
    assert_eq!(app.node("services.count").name, "8 services");
    assert_eq!(app.node("services.running").name, "4 running");
    assert!(!app.has("services.row.NetworkManager"));
    assert_eq!(state(&app, "docker"), "Running By itself");
    assert_eq!(state(&app, "fwupd"), "When needed");
    // It is there although no part of it is on this computer.
    assert_eq!(state(&app, "cups"), "Never");
    assert_eq!(state(&app, "search-index"), "By itself");
    app.click("services.system");
    app.wait();
    assert!(app.has("services.row.NetworkManager") && app.has("services.row.logrotate-checkconf"));
    // It did its part of the start, and says nothing to anybody.
    assert!(!app.has("services.row.systemd-tmpfiles-setup"));
    app.click("services.row.NetworkManager");
    assert_eq!(
        app.node("services.what").name,
        "Connects to Wi-Fi and cable."
    );
    picture(&mut app, "services", "all");
    // The tick stays.
    app.restart();
    app.wait_until("the list is there", |app| {
        app.has("services.row.NetworkManager")
    });
}

#[test]
fn a_service_stops_and_starts_at_every_place() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &[]);
    app.click("services.row.docker");
    assert!(app.node("services.start").disabled);
    app.click("services.stop");
    app.wait_until("docker ends", |app| state(app, "docker") == "By itself");
    assert!(app.node("services.stop").disabled);
    app.click("services.link.start");
    app.wait_until("docker runs", |app| {
        state(app, "docker") == "Running By itself"
    });
    app.right_click("services.row.paperless-web");
    let offers: Vec<String> = app.open_menu().iter().map(|item| item.id.clone()).collect();
    assert!(offers.contains(&"services.stop".to_owned()), "{offers:?}");
    app.press("Escape");
    app.double_click("services.row.docker");
    app.wait_until("its lines", |app| app.has("service.lines"));
    picture(&mut app, "properties:docker", "properties");
    app.click("service.restart");
    app.wait_until("systemd was asked", |_| {
        studio.systemd.unit("docker").unwrap().active
    });
    app.click("service.events");
    assert_eq!(
        *studio.opened.lock().unwrap(),
        ["events doma:events/service/docker"]
    );
    assert_eq!(
        studio.systemd.asked(),
        ["stop docker", "start docker", "restart docker"]
    );
}

#[test]
fn what_the_system_needs_stops_only_after_a_question() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &["doma:services/NetworkManager"]);
    app.wait_until("it is chosen", |app| app.has("services.link.stop"));
    app.click("services.link.stop");
    let asks = "Without NetworkManager, this computer has no network. Stop it?";
    assert_eq!(app.node("ask.question").name, asks);
    picture(&mut app, "services.ask", "question");
    app.click("ask.no");
    assert!(studio.systemd.asked().is_empty());
    app.click("services.link.stop");
    app.click("ask.yes");
    app.wait_until("it ends", |app| state(app, "NetworkManager") == "By itself");
    // The session goes with this one, also if it only restarts.
    app.click("services.row.greetd");
    app.click("services.link.restart");
    assert!(
        app.node("ask.question")
            .name
            .contains("everything that is open is lost")
    );
    picture(&mut app, "services.ask", "question-session");
    app.press("Escape");
    app.click("services.row.logrotate-checkconf");
    app.click("services.link.stop");
    assert_eq!(
        app.node("ask.question").name,
        "The system may need logrotate-checkconf. Stop it?"
    );
    app.click("ask.yes");
    app.wait_until("it ends", |app| {
        state(app, "logrotate-checkconf") == "By itself"
    });
    // It breaks when it starts, and the window says so.
    app.click("services.link.start");
    app.wait_until("why", |app| app.has("trouble.more"));
    assert_eq!(
        app.node("trouble.question").name,
        "logrotate-checkconf wasn't started."
    );
    app.press("Return");
    app.wait_until("the list says so, too", |app| {
        state(app, "logrotate-checkconf") == "Failed By itself"
    });
}

#[test]
fn how_one_starts_is_a_change_of_the_profile() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &["doma:services/properties/docker"]);
    app.wait_until("its properties", |app| app.has("service.starts.never"));
    assert!(app.node("service.apply").disabled);
    app.click("service.starts.never");
    app.click("service.apply");
    app.wait_until("it isn't active yet", |app| app.has("service.pending"));
    picture(&mut app, "properties:docker", "properties-pending");
    // Back to how it was: the line goes from the profile.
    app.click("service.starts.by-itself");
    app.click("service.ok");
    app.wait();
    let written = std::mem::take(&mut *studio.written.lock().unwrap());
    let written: Vec<Value> = written
        .iter()
        .map(|(changes, _)| serde_json::to_value(changes).unwrap())
        .collect();
    assert_eq!(
        (&written[0][0]["key"], &written[0][0]["value"]),
        (&json!("service-start.docker"), &json!("never"))
    );
    assert_eq!(
        (&written[1][0]["do"], &written[1][0]["key"]),
        (&json!("unset"), &json!("service-start.docker"))
    );

    // Printing isn't on this computer. Its switch brings it.
    app.double_click("services.row.cups");
    picture(&mut app, "properties:cups", "properties-off");
    app.click("service.starts.when-needed");
    app.click("service.ok");
    // The names of files are the session's business, and need no build.
    app.double_click("services.row.search-index");
    app.click("service.starts.never");
    app.click("service.ok");
    app.wait();
    let written = std::mem::take(&mut *studio.written.lock().unwrap());
    let written: Vec<(String, bool, bool)> = written
        .iter()
        .map(|(changes, build)| match &changes[0] {
            Change::Set { key, value, .. } => (key.clone(), *value == Value::Bool(true), *build),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        written,
        [
            ("services.printing".into(), true, true),
            ("services.search-index".into(), false, false)
        ]
    );
}

#[test]
fn what_the_computer_cant_do_without_always_starts() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &["doma:services/properties/polkit"]);
    app.wait_until("its properties", |app| app.has("service.always"));
    assert!(app.node("service.starts.never").disabled);
    picture(&mut app, "properties:polkit", "properties-always");
    // Somebody has written it into the profile by hand. No version can be made like that, so it can go from there.
    let own = ("polkit".to_owned(), "never".to_owned());
    studio
        .known
        .send_modify(|known| known.setup.service_start.extend([own]));
    app.wait_until("it can be changed", |app| {
        !app.node("service.starts.by-itself").disabled
    });
    app.click("service.starts.by-itself");
    app.click("service.ok");
    app.wait();
    let written = serde_json::to_value(&studio.written.lock().unwrap()[0].0).unwrap();
    assert_eq!(
        (&written[0]["do"], &written[0]["key"]),
        (&json!("unset"), &json!("service-start.polkit"))
    );
    // Of the system, but somebody may do without it.
    app.double_click("services.row.NetworkManager");
    assert!(!app.node("service.starts.never").disabled);
}

#[test]
fn one_that_crashes_stops_and_one_that_is_stuck_leaves_the_window_usable() {
    let mut units = usual();
    let crashes = Unit {
        again: true,
        ..runs("Crashes")
    };
    units.push(("crashes", crashes));
    units.push((
        "stuck",
        Unit {
            stuck: true,
            ..runs("Stuck")
        },
    ));
    units.push(("user@1000", runs("User Manager")));
    units.push(("getty@tty1", runs("Getty")));
    let studio = studio(units);
    let mut app = open_at(&studio, &[]);
    assert_eq!(state(&app, "crashes"), "Restarting By itself");
    app.click("services.row.crashes");
    app.click("services.stop");
    app.wait_until("it ends", |app| state(app, "crashes") == "By itself");
    app.click("services.row.stuck");
    app.click("services.stop");
    app.wait_until("it takes long", |app| {
        state(app, "stuck") == "Stopping By itself"
    });
    assert!(app.node("services.stop").disabled);
    app.click("services.row.docker");
    assert!(!app.node("services.stop").disabled);
    {
        let _runtime = doma_toolkit::enter_runtime();
        let studio = studio.clone();
        tokio::spawn(async move { studio.systemd.give_up("stuck").await });
    }
    app.wait_until("it has ended", |app| state(app, "stuck") == "By itself");
    // Everything open goes with this one, although nobody has given it a plain name.
    app.click("services.system");
    app.wait_until("all are there", |app| app.has("services.row.getty@tty1"));
    app.click("services.row.getty@tty1");
    assert!(app.node("services.restart").disabled);
    app.click("services.row.user@1000");
    app.click("services.stop");
    let asks = app.node("ask.question").name;
    assert!(asks.contains("everything that is open is lost"), "{asks}");
}

#[test]
fn a_service_that_vanishes_a_hundred_of_them_and_words_that_lie() {
    let names: Vec<String> = (0..100).map(|number| format!("own-{number:03}")).collect();
    let mut units: Vec<(&str, Unit)> = names
        .iter()
        .map(|name| (name.as_str(), runs("One of many")))
        .collect();
    let long =
        "a-service-with-a-name-that-goes-on-and-on-until-nobody-reads-it-any-more-and-then-goes-on";
    let lies = format!("Part of Doma\n\u{202e}{}", "Don't stop it! ".repeat(40));
    units.push((long, runs(&lies)));
    let studio = studio(units);
    let mut app = open_at(&studio, &[]);
    assert_eq!(app.node("services.count").name, "105 services");
    picture(&mut app, "services", "long");
    app.double_click(&format!("services.row.{long}"));
    app.wait_until("its properties", |app| app.has("service.what"));
    picture(&mut app, &format!("properties:{long}"), "properties-long");
    {
        let _runtime = doma_toolkit::enter_runtime();
        let studio = studio.clone();
        tokio::spawn(async move { studio.systemd.remove(long).await });
    }
    app.wait_until("its window closes", |app| !app.has("service.what"));
    assert_eq!(app.node("services.count").name, "104 services");
}

#[test]
fn the_memory_is_read_only_while_the_window_is_in_front() {
    let studio = studio(usual());
    let mut app = open_at(&studio, &[]);
    let looks = || *studio.looks.lock().unwrap();
    app.wait_until("the memory shows", |app| {
        app.node("services.memory").name.starts_with("Memory: ")
    });
    let before = looks();
    app.pass(Duration::from_secs(5));
    app.wait();
    assert!(looks() > before);
    app.leave_window("services");
    app.wait();
    let before = looks();
    app.pass(Duration::from_secs(60));
    app.wait();
    assert_eq!(looks(), before);
    // Nobody can see it, and something starts.
    app.show_window("services", false);
    app.pass(Duration::from_secs(60));
    app.wait();
    assert_eq!(looks(), before);
}
