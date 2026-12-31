//! What logind says, and what the service makes of it. `services/keys/trial` has the real one.

mod common;
use common::*;
use doma_keys::{Event, State};
use doma_keys_service::lock::watch_logind;
use doma_keys_service::service::Typer;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::OwnedObjectPath;
use zbus::object_server::SignalEmitter;

/// A made-up logind: its sessions, by their numbers, with the user of each.
#[derive(Clone, Default)]
struct Logind(Arc<Mutex<BTreeMap<u32, u32>>>);

struct Session {
    state: String,
    locked: bool,
    idle: bool,
}

fn path(number: u32) -> OwnedObjectPath {
    let path = format!("/org/freedesktop/login1/session/_{number}");
    OwnedObjectPath::try_from(path).unwrap()
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
        let sessions = self.0.lock().unwrap();
        let line = |(number, user): (&u32, &u32)| {
            let seat = "seat0".to_owned();
            (
                number.to_string(),
                *user,
                "sam".to_owned(),
                seat,
                path(*number),
            )
        };
        sessions.iter().map(line).collect()
    }

    #[zbus(signal)]
    async fn session_new(
        emitter: &SignalEmitter<'_>,
        id: String,
        path: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn session_removed(
        emitter: &SignalEmitter<'_>,
        id: String,
        path: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn class(&self) -> &str {
        "user"
    }

    #[zbus(property)]
    fn state(&self) -> &str {
        &self.state
    }

    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.locked
    }

    #[zbus(property)]
    fn idle_hint(&self) -> bool {
        self.idle
    }
}

const MANAGER: &str = "/org/freedesktop/login1";

/// The computer with its logind.
struct World {
    computer: Pc,
    logind: Logind,
    bus: zbus::Connection,
}

impl World {
    fn new(times: impl FnOnce(&mut Pc)) -> World {
        let mut computer = Pc::new();
        times(&mut computer);
        let logind = Logind::default();
        let bus = computer.waits(async {
            let address = computer.address();
            let bus = zbus::connection::Builder::address(address.as_str());
            let bus = bus.serve_at(MANAGER, logind.clone());
            bus.name("org.freedesktop.login1").build().await.unwrap()
        });
        World {
            computer,
            logind,
            bus,
        }
    }

    fn begins(&self, number: u32, user: u32) {
        self.logind.0.lock().unwrap().insert(number, user);
        self.computer.waits(async {
            let session = Session {
                state: "active".into(),
                locked: false,
                idle: false,
            };
            let objects = self.bus.object_server();
            objects.at(path(number), session).await.unwrap();
            let manager = SignalEmitter::new(&self.bus, MANAGER).unwrap();
            let (id, path) = (number.to_string(), path(number));
            Logind::session_new(&manager, id, path).await.unwrap();
        });
    }

    fn ends(&self, number: u32) {
        self.logind.0.lock().unwrap().remove(&number);
        self.computer.waits(async {
            let objects = self.bus.object_server();
            objects.remove::<Session, _>(path(number)).await.unwrap();
            let manager = SignalEmitter::new(&self.bus, MANAGER).unwrap();
            let (id, path) = (number.to_string(), path(number));
            Logind::session_removed(&manager, id, path).await.unwrap();
        });
    }

    fn locks(&self, number: u32) {
        self.computer.waits(async {
            let objects = self.bus.object_server();
            let session = objects.interface::<_, Session>(path(number)).await.unwrap();
            session.get_mut().await.locked = true;
            let session_now = session.get().await;
            let changed = session_now.locked_hint_changed(session.signal_emitter());
            changed.await.unwrap();
        });
    }
}

impl World {
    /// Nobody touches the computer any more, or somebody does again. The session manager says so.
    fn is_idle(&self, number: u32, idle: bool) {
        self.computer.waits(async {
            let objects = self.bus.object_server();
            let session = objects.interface::<_, Session>(path(number)).await.unwrap();
            session.get_mut().await.idle = idle;
            let session_now = session.get().await;
            let changed = session_now.idle_hint_changed(session.signal_emitter());
            changed.await.unwrap();
        });
    }
}

fn owner() -> u32 {
    rustix::process::getuid().as_raw()
}

#[test]
fn it_locks_with_the_screen_of_its_owner_and_of_nobody_else() {
    let world = World::new(|_| {});
    let service = world.computer.service();
    let feed = core(&service).watch();
    world.begins(1, owner());
    world.begins(2, owner() + 1);
    sign_in(&service, "amber");
    let bus = world.computer.bus();
    let watched = service.clone();
    world.computer.spawn(async move {
        let _ = watch_logind(watched, bus).await;
    });
    // Another account of this computer. Its signal is before the other one, so it has been heard, too.
    world.locks(2);
    world.locks(1);
    waits_for(&feed, |event| *event == Event::Closing);
    waits_for(&feed, is_state(State::Locked));
    assert_eq!(service.unlock(Typer::Screen, b"amber"), State::Open);
}

#[test]
fn it_forgets_everything_after_the_last_session_and_not_after_the_one_before() {
    let ended = Duration::from_millis(1500);
    let world = World::new(|computer| computer.times.ended = ended);
    let service = world.computer.service();
    let bus = world.computer.bus();
    let watched = service.clone();
    world.computer.spawn(async move {
        let _ = watch_logind(watched, bus).await;
    });
    let feed = core(&service).watch();
    // PAM hands over the password, and only then logind hears of the session.
    sign_in(&service, "amber");
    world.begins(1, owner());
    // Somebody signs out and in again. The new session comes later than the end of the one before.
    world.ends(1);
    sign_in(&service, "amber");
    // That nothing happens is no event that anybody could wait for.
    std::thread::sleep(ended * 2);
    world.begins(2, owner());
    assert_eq!(service.status().state, State::Open);
    // One over SSH stays, and so does everything.
    world.begins(3, owner());
    world.ends(2);
    std::thread::sleep(ended * 2);
    assert_eq!(service.status().state, State::Open);
    world.ends(3);
    waits_for(
        &feed,
        |event| matches!(event, Event::Status(status) if !status.apps_open && !status.is_open()),
    );
    assert!(world.computer.names_held().is_empty());
}

/// Whoever looks at 1Password again and again stops while nobody is there.
#[test]
fn it_knows_whether_somebody_is_there() {
    let world = World::new(|_| {});
    let service = world.computer.service();
    world.begins(1, owner());
    world.begins(2, owner() + 1);
    sign_in(&service, "amber");
    let bus = world.computer.bus();
    let watched = service.clone();
    world.computer.spawn(async move {
        let _ = watch_logind(watched, bus).await;
    });
    let becomes = |yes: bool| {
        let begun = std::time::Instant::now();
        while service.one_password.has_somebody() != yes {
            assert!(begun.elapsed() < Duration::from_secs(20), "{yes}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    for yes in [false, true] {
        // The other account says nothing about this one.
        world.is_idle(2, yes);
        world.is_idle(1, !yes);
        becomes(yes);
    }
    world.computer.waits(async {
        let manager = SignalEmitter::new(&world.bus, MANAGER).unwrap();
        Logind::prepare_for_sleep(&manager, true).await.unwrap();
        Logind::prepare_for_sleep(&manager, false).await.unwrap();
    });
    world.locks(1);
    becomes(false);
}

#[test]
fn a_sign_in_without_a_session_doesnt_stay_open() {
    let world = World::new(|computer| computer.times.no_session = Duration::from_millis(500));
    let service = world.computer.service();
    let feed = core(&service).watch();
    sign_in(&service, "amber");
    let bus = world.computer.bus();
    let watched = service.clone();
    world.computer.spawn(async move {
        let _ = watch_logind(watched, bus).await;
    });
    waits_for(
        &feed,
        |event| matches!(event, Event::Status(status) if status.state == State::Locked && !status.apps_open),
    );
}

/// `doma keys unlock` over SSH, while the screen here is locked. It is open as long as that session is there.
#[test]
fn what_was_opened_over_ssh_isnt_open_behind_a_locked_screen_afterwards() {
    let world = World::new(|_| {});
    let service = world.computer.service();
    let bus = world.computer.bus();
    let feed = core(&service).watch();
    world.begins(1, owner());
    sign_in(&service, "amber");
    world.locks(1);
    let watched = service.clone();
    world.computer.spawn(async move {
        let _ = watch_logind(watched, bus).await;
    });
    waits_for(&feed, is_state(State::Locked));
    world.begins(2, owner());
    assert_eq!(service.unlock(Typer::Terminal, b"amber"), State::Open);
    // Another one of somebody else ends, and that is nobody's business.
    world.begins(3, owner() + 1);
    world.ends(3);
    assert_eq!(service.status().state, State::Open);
    world.ends(2);
    waits_for(&feed, is_state(State::Locked));
    assert!(service.status().apps_open, "somebody is still signed in");
}
