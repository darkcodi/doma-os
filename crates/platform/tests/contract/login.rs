use crate::bus::Bus;
use crate::mock::{Call, Mock, values};
use crate::{PATIENCE, contract, until, when};
use doma_platform::Error;
use doma_platform::login::{Before, Event, FakeLogin, Leave, Login, LoginState, Logind};
use std::any::Any;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use zbus::OwnedObjectPath;

/// Everything around the adapter that a test can change.
#[async_trait::async_trait]
trait World: Sync {
    fn login(&self) -> &dyn Login;
    async fn close_lid(&self, closed: bool);
    /// Something happens that Doma didn't ask for.
    async fn event(&self, event: Event);
    fn in_the_way(&self, who_and_why: Option<(&str, &str)>);
    fn cannot_sleep(&self);
    /// What the computer has done.
    fn left(&self) -> Option<Leave>;
    async fn wake(&self);
    fn deny(&self);
    fn never(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    follows_the_lid,
    says_that_the_screen_is_locked_and_that_nobody_is_here,
    passes_on_what_others_want,
    waits_with_sleep_until_nobody_holds_it_back,
    restarts_and_shuts_down,
    says_who_is_in_the_way,
    says_when_a_computer_cannot_sleep,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    gives_up_on_an_answer_that_never_comes,
    survives_the_end_of_the_service,
);

async fn follows_the_lid(world: &dyn World) {
    let mut state = world.login().state();
    let now = state.borrow().clone();
    let open = LoginState {
        available: true,
        active: true,
        ..LoginState::default()
    };
    assert_eq!(now, open);
    world.close_lid(true).await;
    until(&mut state, |s| s.lid_closed).await;
    world.close_lid(false).await;
    assert_eq!(until(&mut state, |s| !s.lid_closed).await, open);
}

async fn says_that_the_screen_is_locked_and_that_nobody_is_here(world: &dyn World) {
    let state = world.login().state();
    world.login().set_locked(true).await.unwrap();
    assert!(state.borrow().locked && !state.borrow().idle);
    world.login().set_idle(true).await.unwrap();
    assert!(state.borrow().locked && state.borrow().idle);
    world.login().set_locked(false).await.unwrap();
    world.login().set_idle(false).await.unwrap();
    assert!(!state.borrow().locked && !state.borrow().idle);
}

async fn passes_on_what_others_want(world: &dyn World) {
    let mut events = world.login().events();
    // Two listeners don't take anything away from each other.
    let mut others = world.login().events();
    let all = [
        Event::Lock,
        Event::Unlock,
        Event::SleepComing,
        Event::Woke,
        Event::ShuttingDown,
    ];
    for event in all {
        world.event(event).await;
    }
    for event in all {
        assert_eq!(events.next().await, Some(event));
        assert_eq!(others.next().await, Some(event));
    }
}

async fn waits_with_sleep_until_nobody_holds_it_back(world: &dyn World) {
    let mut events = world.login().events();
    let first = world
        .login()
        .hold(Before::Sleep, "The screen isn't locked yet")
        .await
        .unwrap();
    let second = world.login().hold(Before::Sleep, "Saving").await.unwrap();
    // This one is about something else.
    let _other = world
        .login()
        .hold(Before::ShutDown, "Saving")
        .await
        .unwrap();
    world.login().leave(Leave::Sleep, false).await.unwrap();
    assert_eq!(events.next().await, Some(Event::SleepComing));
    drop(first);
    // Everything that could happen has happened after this.
    world.login().set_locked(true).await.unwrap();
    assert_eq!(world.left(), None);
    drop(second);
    when(|| world.left() == Some(Leave::Sleep)).await;
    world.wake().await;
    assert_eq!(events.next().await, Some(Event::Woke));
}

async fn restarts_and_shuts_down(world: &dyn World) {
    let mut events = world.login().events();
    for leave in [Leave::Restart, Leave::ShutDown] {
        world.login().leave(leave, false).await.unwrap();
        assert_eq!(events.next().await, Some(Event::ShuttingDown));
        when(|| world.left() == Some(leave)).await;
    }
}

async fn says_who_is_in_the_way(world: &dyn World) {
    world.in_the_way(Some(("Updates", "A new version is being written.")));
    let busy = Err(Error::Busy(
        "Updates asks to wait: A new version is being written.".into(),
    ));
    assert_eq!(world.login().may(Leave::Restart).await, busy);
    assert_eq!(world.login().leave(Leave::Restart, false).await, busy);
    assert_eq!(world.left(), None);
    // The owner has the last word.
    world.login().leave(Leave::Restart, true).await.unwrap();
    when(|| world.left() == Some(Leave::Restart)).await;
    world.in_the_way(None);
    assert_eq!(world.login().may(Leave::Restart).await, Ok(()));
}

async fn says_when_a_computer_cannot_sleep(world: &dyn World) {
    assert_eq!(world.login().may(Leave::Sleep).await, Ok(()));
    world.cannot_sleep();
    let answer = Err(Error::Refused("This computer can't sleep.".into()));
    assert_eq!(world.login().may(Leave::Sleep).await, answer);
    assert_eq!(world.login().leave(Leave::Sleep, false).await, answer);
    assert_eq!(world.login().may(Leave::ShutDown).await, Ok(()));
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    world.deny();
    let answer = world.login().set_locked(true).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert!(!world.login().state().borrow().locked);
    world.deny();
    let answer = world.login().hold(Before::Sleep, "Locking").await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let mut state = world.login().state();
    let gate = world.hold();
    let locked = world.login().set_locked(true);
    tokio::pin!(locked);
    let others = async {
        world.close_lid(true).await;
        until(&mut state, |s| s.lid_closed).await;
        world.login().set_idle(true).await.unwrap();
    };
    tokio::select! {
        biased;
        answer = &mut locked => panic!("it didn't wait: {answer:?}"),
        () = others => {}
    }
    assert!(!state.borrow().locked);
    drop(gate);
    locked.await.unwrap();
    assert!(state.borrow().locked);
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.login().set_idle(true).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let login = world.login();
    let mut state = login.state();
    world.stop().await;
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, LoginState::default());
    for answer in [
        login.may(Leave::Sleep).await,
        login.leave(Leave::Sleep, true).await,
        login.set_locked(true).await,
        login.set_idle(true).await,
        login.hold(Before::Sleep, "Locking").await.map(drop),
    ] {
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    }
    world.start().await;
    until(&mut state, |s| s.available && s.active).await;
    login.set_locked(true).await.unwrap();
}

// The fake

struct Fake(FakeLogin);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeLogin::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn login(&self) -> &dyn Login {
        &self.0
    }
    async fn close_lid(&self, closed: bool) {
        self.0.close_lid(closed);
    }
    async fn event(&self, event: Event) {
        self.0.event(event);
    }
    fn in_the_way(&self, who_and_why: Option<(&str, &str)>) {
        self.0.in_the_way(who_and_why);
    }
    fn cannot_sleep(&self) {
        self.0.cannot_sleep();
    }
    fn left(&self) -> Option<Leave> {
        self.0.left()
    }
    async fn wake(&self) {
        self.0.wake();
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.0.script().hold())
    }
    async fn stop(&self) {
        self.0.stop();
    }
    async fn start(&self) {
        self.0.start();
    }
}

// logind's stand-in. What it does follows the manual page org.freedesktop.login1.

const ROOT: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const HERE: &str = "/org/freedesktop/login1/session/_33";

#[derive(Clone)]
pub struct Seat {
    in_the_way: Arc<Mutex<Option<(String, String)>>>,
    cannot_sleep: Arc<Mutex<bool>>,
    left: Arc<Mutex<Option<Leave>>>,
    /// Counts the open descriptors.
    sleep: watch::Sender<()>,
    shutdown: watch::Sender<()>,
    /// Stands for `/sys/class/backlight`.
    pub backlights: Option<PathBuf>,
}

/// A logind that isn't started yet. It knows session 3.
pub async fn logind(backlights: Option<PathBuf>) -> (Mock, Seat) {
    let seat = Seat {
        in_the_way: Arc::default(),
        cannot_sleep: Arc::default(),
        left: Arc::default(),
        sleep: watch::Sender::new(()),
        shutdown: watch::Sender::new(()),
        backlights,
    };
    let mock = Mock::new("org.freedesktop.login1", None, {
        let seat = seat.clone();
        move |call| answer(seat.clone(), call)
    });
    mock.add(ROOT, [(MANAGER, values([("LidClosed", false.into())]))])
        .await;
    let session = values([
        ("Active", true.into()),
        ("LockedHint", false.into()),
        ("IdleHint", false.into()),
    ]);
    mock.add(HERE, [(SESSION, session)]).await;
    (mock, seat)
}

async fn answer(seat: Seat, call: Call) {
    let mock = call.mock.clone();
    let body = call.message.body();
    let what = call
        .what
        .strip_prefix("Manager.")
        .or(call.what.strip_prefix("Session."))
        .unwrap_or(&call.what)
        .to_owned();
    match what.as_str() {
        "GetSession" => match body.deserialize::<String>().unwrap().as_str() {
            "3" | "auto" => call.answer(&OwnedObjectPath::try_from(HERE).unwrap()).await,
            _ => {
                call.refuse("org.freedesktop.login1.NoSuchSession", "No such session")
                    .await
            }
        },
        "Inhibit" => {
            let (what, who, _why, mode): (String, String, String, String) =
                body.deserialize().unwrap();
            assert_eq!((who.as_str(), mode.as_str()), ("Doma", "delay"));
            let holds = match what.as_str() {
                "sleep" => seat.sleep.subscribe(),
                "shutdown" => seat.shutdown.subscribe(),
                other => panic!("{other}"),
            };
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            ours.set_nonblocking(true).unwrap();
            let mut ours = tokio::net::UnixStream::from_std(ours).unwrap();
            tokio::spawn(async move {
                // It ends when the last copy of the other side is closed.
                let _ = ours.read_u8().await;
                drop(holds);
            });
            call.answer(&zbus::Fd::from(OwnedFd::from(theirs))).await;
        }
        "ListInhibitors" => {
            let mut list = vec![
                (
                    "sleep".to_owned(),
                    "NetworkManager".to_owned(),
                    "It goes first".to_owned(),
                    "delay".to_owned(),
                    0u32,
                    1u32,
                ),
                (
                    "handle-lid-switch".to_owned(),
                    "Docking".to_owned(),
                    "A screen".to_owned(),
                    "block".to_owned(),
                    0,
                    1,
                ),
            ];
            if let Some((who, why)) = &*seat.in_the_way.lock().unwrap() {
                list.push((
                    "shutdown:sleep".into(),
                    who.clone(),
                    why.clone(),
                    "block".into(),
                    1000,
                    7,
                ));
            }
            call.answer(&list).await;
        }
        "CanSuspend" if *seat.cannot_sleep.lock().unwrap() => call.answer(&"na").await,
        "CanSuspend" | "CanReboot" | "CanPowerOff" => call.answer(&"yes").await,
        "SuspendWithFlags" | "RebootWithFlags" | "PowerOffWithFlags" => {
            let flags: u64 = body.deserialize().unwrap();
            let blocked = seat.in_the_way.lock().unwrap().is_some();
            assert_eq!(flags, if blocked { 1 << 4 } else { 0 });
            let (signal, held, leave) = match what.as_str() {
                "SuspendWithFlags" => ("PrepareForSleep", &seat.sleep, Leave::Sleep),
                "RebootWithFlags" => ("PrepareForShutdown", &seat.shutdown, Leave::Restart),
                _ => ("PrepareForShutdown", &seat.shutdown, Leave::ShutDown),
            };
            call.answer(&()).await;
            mock.signal(ROOT, MANAGER, signal, &true).await;
            held.closed().await;
            *seat.left.lock().unwrap() = Some(leave);
        }
        "SetLockedHint" | "SetIdleHint" => {
            let value: bool = body.deserialize().unwrap();
            let property = what.strip_prefix("Set").unwrap();
            mock.set(&call.path, SESSION, property, value.into()).await;
            call.answer(&()).await;
        }
        "SetBrightness" => {
            let (kind, name, brightness): (String, String, u32) = body.deserialize().unwrap();
            // The kernel names the lights of a keyboard so.
            let light = name.ends_with("kbd_backlight");
            assert_eq!(kind, if light { "leds" } else { "backlight" });
            let place = seat.backlights.unwrap().join(name).join("brightness");
            std::fs::write(place, format!("{brightness}\n")).unwrap();
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

struct Real {
    bus: Bus,
    mock: Mock,
    seat: Seat,
    login: Logind,
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let (mock, seat) = logind(None).await;
        mock.start(&bus).await;
        let login = Logind::with_patience(&bus.connect().await, Some("3"), PATIENCE).await;
        Real {
            bus,
            mock,
            seat,
            login,
        }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn login(&self) -> &dyn Login {
        &self.login
    }
    async fn close_lid(&self, closed: bool) {
        self.mock
            .set(ROOT, MANAGER, "LidClosed", closed.into())
            .await;
    }
    async fn event(&self, event: Event) {
        let mock = &self.mock;
        match event {
            Event::Lock => mock.signal(HERE, SESSION, "Lock", &()).await,
            Event::Unlock => mock.signal(HERE, SESSION, "Unlock", &()).await,
            Event::SleepComing => mock.signal(ROOT, MANAGER, "PrepareForSleep", &true).await,
            Event::Woke => mock.signal(ROOT, MANAGER, "PrepareForSleep", &false).await,
            Event::ShuttingDown => {
                mock.signal(ROOT, MANAGER, "PrepareForShutdown", &true)
                    .await
            }
        }
    }
    fn in_the_way(&self, who_and_why: Option<(&str, &str)>) {
        *self.seat.in_the_way.lock().unwrap() =
            who_and_why.map(|(who, why)| (who.into(), why.into()));
    }
    fn cannot_sleep(&self) {
        *self.seat.cannot_sleep.lock().unwrap() = true;
    }
    fn left(&self) -> Option<Leave> {
        *self.seat.left.lock().unwrap()
    }
    async fn wake(&self) {
        self.event(Event::Woke).await;
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
            "Interactive authentication required.",
        );
    }
    fn never(&self) {
        self.mock.never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.mock.hold())
    }
    async fn stop(&self) {
        self.mock.stop().await;
    }
    async fn start(&self) {
        self.mock.start(&self.bus).await;
    }
}

// What only the real adapter has to deal with

#[tokio::test]
async fn another_session_does_not_count() {
    crate::soon(async {
        let real = Real::new().await;
        let mut events = real.login.events();
        real.mock
            .signal("/org/freedesktop/login1/session/_34", SESSION, "Lock", &())
            .await;
        real.event(Event::Woke).await;
        assert_eq!(events.next().await, Some(Event::Woke));
    })
    .await;
}

#[tokio::test]
async fn a_program_outside_of_any_session_is_told_so() {
    crate::soon(async {
        let real = Real::new().await;
        let login = Logind::with_patience(&real.bus.connect().await, Some("99"), PATIENCE).await;
        assert!(!login.state().borrow().available);
        let answer = login.set_locked(true).await;
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
        let login = Logind::with_patience(&real.bus.connect().await, None, PATIENCE).await;
        assert!(login.state().borrow().available);
    })
    .await;
}
