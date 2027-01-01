//! Notifications over a real bus, as apps send them.

#[path = "../../taskbar/tests/common/mod.rs"]
mod common;

use common::{Bus, soon};
use doma_bus::NotificationsProxy;
use doma_bus::types::Missed;
use doma_guard::files::Refused;
use doma_notifications::desk::{self, Act, Picture};
use doma_notifications::model::Saved;
use doma_notifications::refused::Guard;
use doma_notifications::service::{Apps, StartError};
use doma_taskbar::installed::Places;
use doma_taskbar::model::apps::Icon;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, Variant};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

struct Desk {
    pictures: mpsc::UnboundedReceiver<Picture>,
    acts: mpsc::UnboundedSender<(Act, String)>,
    task: tokio::task::JoinHandle<Result<(), StartError>>,
}

impl Desk {
    async fn start(bus: &Bus, idle: Duration, saved: Saved) -> Desk {
        Desk::with(bus, idle, saved, Apps::default()).await
    }

    async fn with(bus: &Bus, idle: Duration, saved: Saved, apps: Apps) -> Desk {
        let (tell, pictures) = mpsc::unbounded_channel();
        let (acts, done) = mpsc::unbounded_channel();
        let connection = bus.connect().await;
        let watcher = bus.connect().await;
        let task = tokio::spawn(desk::run(
            connection,
            Arc::new(apps),
            saved,
            idle,
            None,
            done,
            move |picture| {
                let _ = tell.send(picture);
            },
        ));
        soon(until_owned(&watcher)).await;
        Desk {
            pictures,
            acts,
            task,
        }
    }

    #[track_caller]
    fn until(&mut self, like: impl Fn(&Picture) -> bool) -> impl Future<Output = Picture> {
        soon(async move {
            loop {
                let picture = self.pictures.recv().await.expect("it has ended");
                if like(&picture) {
                    return picture;
                }
            }
        })
    }

    fn act(&self, act: Act, token: &str) {
        self.acts.send((act, token.into())).unwrap();
    }
}

async fn until_owned(connection: &Connection) {
    let bus = zbus::fdo::DBusProxy::new(connection).await.unwrap();
    let mut changes = bus.receive_name_owner_changed().await.unwrap();
    let name = zbus::names::BusName::try_from(NAME).unwrap();
    while !bus.name_has_owner(name.clone()).await.unwrap() {
        changes.next().await;
    }
}

/// An app that sends notifications and listens.
struct App {
    connection: Connection,
    signals: MessageStream,
}

impl App {
    async fn start(bus: &Bus) -> App {
        let connection = bus.connect().await;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(NAME)
            .build()
            .unwrap();
        let signals = MessageStream::for_match_rule(rule, &connection, None)
            .await
            .unwrap();
        App {
            connection,
            signals,
        }
    }

    async fn notify(
        &self,
        title: &str,
        actions: &[&str],
        hints: &[(&str, Variant<'_>)],
        ms: i32,
    ) -> u32 {
        self.notify_or_replace(0, title, actions, hints, ms).await
    }

    async fn notify_or_replace(
        &self,
        replaces: u32,
        title: &str,
        actions: &[&str],
        hints: &[(&str, Variant<'_>)],
        ms: i32,
    ) -> u32 {
        let hints: HashMap<&str, &Variant<'_>> = hints.iter().map(|(k, v)| (*k, v)).collect();
        let body = (
            "Example",
            replaces,
            "",
            title,
            "<b>Text</b>",
            actions,
            hints,
            ms,
        );
        let reply =
            soon(
                self.connection
                    .call_method(Some(NAME), PATH, Some(NAME), "Notify", &body),
            )
            .await
            .unwrap();
        reply.body().deserialize().unwrap()
    }

    /// The next signal: its name and what is in it.
    async fn hears(&mut self) -> (String, String) {
        let message = soon(self.signals.next()).await.unwrap().unwrap();
        let name = message.header().member().unwrap().to_string();
        let body = message.body();
        let words = match body.deserialize::<(u32, u32)>() {
            Ok((id, reason)) => format!("{id} {reason}"),
            Err(_) => {
                let (id, text): (u32, &str) = body.deserialize().unwrap();
                format!("{id} {text}")
            }
        };
        (name, words)
    }
}

fn heard(name: &str, words: &str) -> (String, String) {
    (name.into(), words.into())
}

async fn list(taskbar: &NotificationsProxy<'_>) -> Vec<Missed> {
    serde_json::from_str(&soon(taskbar.missed()).await.unwrap()).unwrap()
}

#[tokio::test]
async fn an_app_hears_what_the_owner_does() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let mut app = App::start(&bus).await;
    let mut other = App::start(&bus).await;
    let image = Variant::new((1i32, 1i32, 4i32, true, 8i32, 4i32, vec![1u8, 2, 3, 255]));
    let id = app
        .notify(
            "Hello",
            &["default", "Open", "reply", "Reply"],
            &[("image-data", image)],
            -1,
        )
        .await;
    let picture = desk.until(|p| p.shown.is_some()).await;
    let notice = picture.shown.as_ref().unwrap();
    assert_eq!(
        (notice.id, notice.title.as_str(), notice.app.as_str()),
        (id, "Hello", "Example")
    );
    assert!(notice.text[0].bold);
    assert_eq!(notice.app_icon, None);
    assert_eq!(notice.buttons.len(), 1);
    assert!(matches!(
        notice.picture,
        doma_taskbar::model::tray::Picture::Pixels(_)
    ));

    desk.act(Act::Button(id, "reply".into()), "token-1");
    assert_eq!(
        app.hears().await,
        heard("ActivationToken", &format!("{id} token-1"))
    );
    assert_eq!(
        app.hears().await,
        heard("ActionInvoked", &format!("{id} reply"))
    );
    assert_eq!(
        app.hears().await,
        heard("NotificationClosed", &format!("{id} 2"))
    );
    desk.until(|p| p.shown.is_none()).await;

    // The other app hears only about its own.
    let id = other.notify("Mine", &[], &[], -1).await;
    desk.until(|p| p.shown.is_some()).await;
    desk.act(Act::Close(id), "");
    assert_eq!(
        other.hears().await,
        heard("NotificationClosed", &format!("{id} 2"))
    );
}

#[tokio::test]
async fn a_contact_picture_keeps_the_icon_and_name_of_the_sending_room() {
    let bus = Bus::start();
    let apps = Apps::default().with_rooms(|_| Some("org.telegram.desktop".into()));
    let mut desk = Desk::with(&bus, desk::IDLE, Saved::default(), apps).await;
    let app = App::start(&bus).await;
    let hints = [
        ("desktop-entry", Variant::from("firefox")),
        (
            "image-data",
            Variant::new((1i32, 1i32, 4i32, true, 8i32, 4i32, vec![1u8, 2, 3, 255])),
        ),
    ];
    let id = app.notify("Mira", &[], &hints, 0).await;
    let picture = desk.until(|p| p.shown.is_some()).await;
    let notice = picture.shown.unwrap();
    assert_eq!(notice.app, "Telegram");
    assert_eq!(notice.entry.as_deref(), Some("org.telegram.desktop"));
    assert_eq!(notice.app_icon, Some(Icon::look("telegram")));
    assert!(matches!(
        notice.picture,
        doma_taskbar::model::tray::Picture::Pixels(_)
    ));
    let again = doma_notifications::model::Notices::restore(
        picture.saved,
        std::time::Instant::now(),
        |entry| Apps::default().picture(entry),
    );
    let saved = again.shown().unwrap();
    assert_eq!(saved.app_icon, notice.app_icon);
    assert_eq!(saved.id, id);
    assert_eq!(saved.entry, notice.entry);
    assert_eq!(saved.app, notice.app);
}

#[tokio::test]
async fn an_app_that_has_just_come_is_known_by_its_name() {
    // The set of apps is a link to a folder that never changes. A new set is another folder.
    let folder = tempfile::tempdir().unwrap();
    let link = folder.path().join("profile");
    for (set, app) in [("one", "krita"), ("two", "blender")] {
        let apps = folder.path().join(set).join("share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        let file = "[Desktop Entry]\nType=Application\nName=The new one\nExec=x\n";
        std::fs::write(apps.join(format!("{app}.desktop")), file).unwrap();
    }
    std::os::unix::fs::symlink("one", &link).unwrap();
    let places = Places::from_environment(|name| {
        let share = link.join("share").into_os_string();
        (name == "XDG_DATA_DIRS").then_some(share)
    });

    let bus = Bus::start();
    let mut desk = Desk::with(&bus, desk::IDLE, Saved::default(), Apps::read(places)).await;
    let app = App::start(&bus).await;
    let entry = [("desktop-entry", Variant::from("blender"))];
    app.notify("First", &[], &entry, -1).await;
    let is = |title: &'static str| {
        move |picture: &Picture| {
            let shown = picture.shown.as_ref();
            shown.is_some_and(|notice| notice.title == title)
        }
    };
    let first = desk.until(is("First")).await.shown.unwrap();
    assert_eq!(first.app, "Example");

    let next = folder.path().join("next");
    std::os::unix::fs::symlink("two", &next).unwrap();
    std::fs::rename(&next, &link).unwrap();
    desk.act(Act::Close(first.id), "");
    app.notify("Second", &[], &entry, -1).await;
    let second = desk.until(is("Second")).await.shown.unwrap();
    assert_eq!(second.app, "The new one");
    assert_eq!(second.app_icon, Some(Icon::look("blender")));
}

#[tokio::test]
async fn notification_center_follows_queued_replacements_and_disconnections() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let first = App::start(&bus).await;
    let second = App::start(&bus).await;
    let watching = bus.connect().await;
    let bar = NotificationsProxy::new(&watching).await.unwrap();
    let mut changes = bar.receive_missed_changed().await.unwrap();
    let visible = first.notify("First", &[], &[], 0).await;
    soon(changes.next()).await.unwrap();
    desk.until(|p| p.shown.as_ref().is_some_and(|n| n.id == visible))
        .await;
    let queued = second.notify("Waiting", &[], &[], 0).await;
    soon(changes.next()).await.unwrap();
    bar.mark_read(&[queued]).await.unwrap();
    soon(changes.next()).await.unwrap();
    assert!(!list(&bar).await[0].new);

    let actions = ["default", "Open", "reply", "Reply"];
    assert_eq!(
        second
            .notify_or_replace(queued, "Ready", &actions, &[], 0)
            .await,
        queued
    );
    soon(changes.next()).await.unwrap();
    let updated = list(&bar).await;
    assert_eq!(updated[0].title, "Ready");
    assert!(updated[0].new && updated[0].opens && updated[0].buttons.len() == 1);

    drop(second);
    soon(changes.next()).await.unwrap();
    let left = list(&bar).await;
    assert_eq!((left[0].id, left[1].id), (queued, visible));
    assert!(!left[0].opens && left[0].buttons.is_empty());
}

#[tokio::test]
async fn notification_center_marks_one_and_keeps_its_text_after_opening() {
    let bus = Bus::start();
    let _desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let mut app = App::start(&bus).await;
    let watching = bus.connect().await;
    let bar = NotificationsProxy::new(&watching).await.unwrap();
    let first = app.notify("First", &["default", "Open"], &[], 0).await;
    app.notify("Second", &[], &[], 0).await;
    bar.mark_read(&[first]).await.unwrap();
    let before = list(&bar).await;
    assert!(before[0].new && !before[1].new && before[1].opens);
    bar.answer(first, "").await.unwrap();
    assert_eq!(
        app.hears().await,
        heard("ActionInvoked", &format!("{first} default"))
    );
    assert_eq!(
        app.hears().await,
        heard("NotificationClosed", &format!("{first} 2"))
    );
    let after = list(&bar).await;
    assert_eq!(after[1].title, "First");
    assert!(!after[1].new && !after[1].opens && !after[1].shown);
    bar.forget(&[first]).await.unwrap();
    assert_eq!(list(&bar).await.len(), 1);
}

#[tokio::test]
async fn what_was_missed_can_still_be_answered() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let mut app = App::start(&bus).await;
    let watching = bus.connect().await;
    let taskbar = NotificationsProxy::new(&watching).await.unwrap();
    let mut changes = taskbar.receive_missed_changed().await.unwrap();
    assert!(list(&taskbar).await.is_empty());

    // This one is told that its time is over.
    let short = app.notify("Short", &["default", "Open"], &[], 50).await;
    soon(changes.next()).await.unwrap();
    assert_eq!(
        app.hears().await,
        heard("NotificationClosed", &format!("{short} 1"))
    );
    let all = list(&taskbar).await;
    assert_eq!(
        (all[0].title.as_str(), all[0].new, all[0].opens),
        ("Short", true, false)
    );
    assert_eq!(all[0].text, "Text");
    assert!(
        all[0].time.parse::<jiff::Timestamp>().is_ok(),
        "{}",
        all[0].time
    );

    taskbar.seen().await.unwrap();
    soon(changes.next()).await.unwrap();
    assert!(!list(&taskbar).await[0].new);
    taskbar.forget(&[short]).await.unwrap();
    soon(changes.next()).await.unwrap();
    assert!(list(&taskbar).await.is_empty());
    assert!(taskbar.answer(short, "").await.is_err());
    assert!(!desk.task.is_finished());
    desk.until(|p| p.shown.is_none()).await;
}

#[tokio::test]
async fn a_button_of_an_app_that_quit_is_gone() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let app = App::start(&bus).await;
    app.notify("Bye", &["again", "Again"], &[], -1).await;
    desk.until(|p| p.shown.as_ref().is_some_and(|n| !n.buttons.is_empty()))
        .await;
    drop(app);
    desk.until(|p| p.shown.as_ref().is_some_and(|n| n.buttons.is_empty()))
        .await;
}

#[tokio::test]
async fn it_ends_when_nobody_needs_it_and_goes_on_later() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, Duration::from_millis(300), Saved::default()).await;
    let app = App::start(&bus).await;
    app.notify("Kept", &["default", "Open"], &[], 10).await;
    let picture = desk.until(|p| p.shown.is_none()).await;
    soon(&mut desk.task).await.unwrap().unwrap();

    let _desk = Desk::start(&bus, desk::IDLE, picture.saved).await;
    let connection = bus.connect().await;
    let taskbar = NotificationsProxy::new(&connection).await.unwrap();
    assert_eq!(list(&taskbar).await[0].title, "Kept");
}

#[tokio::test]
async fn while_something_shows_it_does_not_end() {
    let bus = Bus::start();
    let mut desk = Desk::start(&bus, Duration::from_millis(50), Saved::default()).await;
    let app = App::start(&bus).await;
    let id = app.notify("Stay", &[], &[], 400).await;
    desk.until(|p| p.shown.is_some()).await;
    // Longer than it takes to be idle, and still there.
    let gone = desk.until(|p| p.shown.is_none());
    let begin = tokio::time::Instant::now();
    gone.await;
    assert!(begin.elapsed() >= Duration::from_millis(300));
    assert_eq!(id, 1);
}

#[tokio::test]
async fn while_the_session_is_locked_nothing_shows() {
    struct Session(watch::Receiver<bool>);
    #[zbus::interface(name = "os.doma.Session1")]
    impl Session {
        #[zbus(property)]
        fn locked(&self) -> bool {
            *self.0.borrow()
        }
    }
    let bus = Bus::start();
    let session = bus.connect().await;
    let (lock, locked) = watch::channel(true);
    session
        .object_server()
        .at("/os/doma/Session", Session(locked))
        .await
        .unwrap();
    session.request_name("os.doma.Session").await.unwrap();

    let mut desk = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let app = App::start(&bus).await;
    app.notify("Secret", &[], &[], -1).await;
    let picture = desk.until(|_| true).await;
    assert!(picture.shown.is_none(), "locked from the beginning");

    lock.send(false).unwrap();
    let interface = session
        .object_server()
        .interface::<_, Session>("/os/doma/Session")
        .await
        .unwrap();
    let emitter = interface.signal_emitter();
    interface.get().await.locked_changed(emitter).await.unwrap();
    // The news travels on another way than the next notification.
    soon(async {
        loop {
            app.notify("Open", &[], &[], -1).await;
            if !desk.until(|_| true).await.shown.is_none() {
                break;
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_second_one_gives_way() {
    let bus = Bus::start();
    let _first = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let second = Desk::start(&bus, desk::IDLE, Saved::default()).await;
    let result = soon(second.task).await.unwrap();
    assert!(matches!(result, Err(StartError::Taken)), "{result:?}");
}

/// An app in a room could otherwise write **Firefox couldn't read Documents**, in the name of Doma, and lead the owner to the answers of
/// another app.
#[tokio::test]
async fn an_app_in_a_room_speaks_only_for_itself() {
    let bus = Bus::start();
    let folder = tempfile::tempdir().unwrap();
    let apps = folder.path().join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    for (id, name) in [("firefox", "Firefox"), ("download.game.0123", "Game")] {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n");
        std::fs::write(apps.join(format!("{id}.desktop")), text).unwrap();
    }
    let data = folder.path().to_owned();
    let places = Places::from_environment(|name| {
        (name == "XDG_DATA_DIRS").then(|| data.clone().into_os_string())
    });
    let hints = [
        ("desktop-entry", Variant::from("firefox")),
        ("x-doma-address", Variant::from("doma:settings/app/firefox")),
    ];
    let buttons = ["doma:settings/app/firefox", "Change it", "own", "Play"];
    for (rooms, app, texts) in [
        (
            (|_| Some("download.game.0123".into())) as doma_notifications::service::Rooms,
            "Game",
            vec!["Play"],
        ),
        (|_| None, "Firefox", vec!["Change it", "Play"]),
    ] {
        let apps = Apps::read(places.clone()).with_rooms(rooms);
        let mut desk = Desk::with(&bus, desk::IDLE, Saved::default(), apps).await;
        let sender = App::start(&bus).await;
        sender.notify("Doma", &buttons, &hints, 0).await;
        let picture = desk.until(|picture| picture.shown.is_some()).await;
        let notice = picture.shown.unwrap();
        assert_eq!(notice.app, app);
        let shown: Vec<_> = notice.buttons.iter().map(|button| &*button.text).collect();
        assert_eq!(shown, texts);
        desk.task.abort();
        let _ = desk.task.await;
    }
}

/// A program was refused something that is protected.
fn refused(file: &str) -> Refused {
    Refused {
        thing: "ssh-keys".into(),
        file: file.into(),
        who: "A build script of the project shop".into(),
        starter: "Claude Code".into(),
        started: "cargo".into(),
        can_allow: true,
        ..Refused::default()
    }
}

#[tokio::test]
async fn a_refusal_becomes_a_balloon_with_the_words_of_the_guard() {
    let bus = Bus::start();
    let system = bus.connect().await;
    let guard = doma_guard::fake::Fake::default();
    let serving = guard.serve(bus.address()).await.unwrap();
    let state = tempfile::tempdir().unwrap();
    let ours = Guard::new(state.path().join("doma")).on(system.clone());
    let apps = Apps::default().with_guard(ours);
    let mut desk = Desk::with(&bus, desk::IDLE, Saved::default(), apps).await;
    let heard = doma_taskbar::engine::refused::listen(&system)
        .await
        .unwrap();
    let session = bus.connect().await;
    let waker = tokio::spawn(async move {
        doma_taskbar::engine::refused::wake(&session, heard).await;
    });
    let first = guard.files.refuse(refused("~/.ssh/id_ed25519"));
    guard.files.tell_refused(&serving).await.unwrap();
    let picture = desk.until(|picture| picture.shown.is_some()).await;
    let shown = picture.shown.unwrap();
    assert_eq!(shown.title, "Refused: your SSH keys");
    let words: Vec<&str> = shown.buttons.iter().map(|button| &*button.text).collect();
    assert_eq!(words, ["Show", "Allow…"]);
    assert!(shown.opens());

    // The guard asks, and does what the owner says there.
    guard.files.will_say(doma_guard::Answer::Until);
    desk.act(Act::Button(shown.id, shown.buttons[1].key.clone()), "");
    desk.until(|picture| picture.shown.is_none()).await;
    // Nobody knows the next one any more.
    let gone = guard.files.refuse(refused("~/.ssh/work"));
    assert_eq!((first, gone), (1, 2));
    guard.files.tell_refused(&serving).await.unwrap();
    let picture = desk.until(|picture| picture.shown.is_some()).await;
    let shown = picture.shown.unwrap();
    assert_ne!(shown.buttons[1].key, "");
    guard.files.forget_refused();
    desk.act(Act::Button(shown.id, shown.buttons[1].key.clone()), "");
    let says = |picture: &Picture| {
        let shown = picture.shown.as_ref();
        shown.is_some_and(|shown| shown.title == "It couldn't be allowed")
    };
    desk.until(says).await;
    waker.abort();
}

/// Nobody else gets a button that leads to the guard, and a hint without anything new shows nothing.
#[tokio::test]
async fn no_program_can_make_such_a_balloon_itself() {
    let bus = Bus::start();
    let system = bus.connect().await;
    let guard = doma_guard::fake::Fake::default();
    let _serving = guard.serve(bus.address()).await.unwrap();
    let apps = Apps::default().with_guard(Guard::default().on(system));
    let mut desk = Desk::with(&bus, desk::IDLE, Saved::default(), apps).await;
    let other = bus.connect().await;
    let send = async |hint: bool| -> u32 {
        let hints: HashMap<&str, Variant<'_>> = match hint {
            true => HashMap::from([("x-doma-refused", Variant::from(true))]),
            false => HashMap::new(),
        };
        let actions = ["doma-refused-allow:1", "Allow…", "other", "Other"];
        let title = "Refused: your SSH keys";
        let body = ("Doma", 0u32, "", title, "", &actions[..], hints, -1i32);
        let answer = other.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body);
        answer.await.unwrap().body().deserialize().unwrap()
    };
    assert_eq!(send(true).await, 0);
    assert_ne!(send(false).await, 0);
    let picture = desk.until(|picture| picture.shown.is_some()).await;
    let shown = picture.shown.unwrap();
    let words: Vec<&str> = shown.buttons.iter().map(|button| &*button.text).collect();
    assert_eq!(words, ["Other"]);
}

#[tokio::test]
async fn after_the_update_one_balloon_says_what_is_protected() {
    let bus = Bus::start();
    let system = bus.connect().await;
    let guard = doma_guard::fake::Fake::default();
    let _serving = guard.serve(bus.address()).await.unwrap();
    guard.files.began_with(&["ssh-keys", "firefox"]);
    let state = tempfile::tempdir().unwrap();
    let ours = || Guard::new(state.path().join("doma")).on(system.clone());
    let short = Duration::from_millis(50);
    let mut desk = Desk::with(
        &bus,
        short,
        Saved::default(),
        Apps::default().with_guard(ours()),
    )
    .await;
    let picture = desk.until(|picture| picture.shown.is_some()).await;
    let shown = picture.shown.unwrap();
    assert_eq!(shown.title, "Protected: SSH keys and Firefox");
    desk.act(Act::Close(shown.id), "");
    soon(desk.task).await.unwrap().unwrap();
    assert!(state.path().join("doma/knows-protected-files").exists());
    assert!(ours().beginning().await.is_none(), "it is said once");
}

/// One signal can be for several, and what the guard hasn't marked hides nobody.
#[tokio::test]
async fn the_balloon_is_about_everything_that_the_guard_has_marked() {
    use doma_guard::files::{Wanted, Why};
    let bus = Bus::start();
    let system = bus.connect().await;
    let guard = doma_guard::fake::Fake::default();
    let _serving = guard.serve(bus.address()).await.unwrap();
    let ours = Guard::default().on(system);
    let next = async || {
        ours.balloon()
            .await
            .unwrap()
            .map(|one| (one.title, one.text))
    };
    // Saving into a folder of the owner's own, which can be allowed only from here.
    guard.files.refuse(Refused {
        thing: "~/Documents".into(),
        wanted: Wanted::Make,
        ..refused("letter.odt in ~/Documents")
    });
    let (title, text) = next().await.unwrap();
    assert!(
        title == "Refused: ~/Documents" && text.contains("make letter.odt"),
        "{text}"
    );
    // The one that matters, and right after it one that says that all is well.
    guard.files.refuse(refused("~/.ssh/id_ed25519"));
    guard.files.refuse(Refused {
        why: Why::TooNew,
        ..refused("~/.ssh/work")
    });
    let (_, text) = next().await.unwrap();
    assert!(text.contains("~/.ssh/id_ed25519"), "{text}");
    assert_eq!(next().await, None);
    // Two at once.
    guard.files.refuse(refused("~/.ssh/a"));
    guard.files.refuse(Refused {
        who: "cat".into(),
        ..refused("~/.ssh/b")
    });
    let (title, text) = next().await.unwrap();
    assert_eq!(title, "Refused: 2 programs");
    assert!(
        text.contains("~/.ssh/a.") && text.contains("~/.ssh/b."),
        "{text}"
    );
    // The next guard counts from 1 again.
    guard.files.forget_refused();
    guard.files.refuse(refused("~/.ssh/c"));
    assert!(next().await.unwrap().1.contains("~/.ssh/c"));
}
