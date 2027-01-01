//! Tray icons of third-party apps, on a bus of their own, with apps that behave as real ones do: some are late, some don't
//! answer, some crash with their menu open.

mod common;

use common::{Bus, soon};
use doma_taskbar::installed::Places;
use doma_taskbar::model::ItemUse;
use doma_taskbar::model::tray::{Item, ItemStatus, Picture};
use doma_taskbar::sni::{self, Request};
use doma_taskbar::tray_icons;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc, oneshot};
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Structure, Variant};

const ITEM_PATH: &str = "/StatusNotifierItem";

/// The taskbar's side.
struct Tray {
    items: mpsc::UnboundedReceiver<Vec<Item>>,
    requests: mpsc::UnboundedSender<Request>,
    task: tokio::task::JoinHandle<zbus::Result<()>>,
}

impl Tray {
    async fn start(bus: &Bus, before: Vec<String>) -> Tray {
        let (tell, items) = mpsc::unbounded_channel();
        let (requests, asked) = mpsc::unbounded_channel();
        let connection = bus.connect().await;
        let places = Arc::new(Places::default());
        let task = tokio::spawn(sni::run(connection, places, before, asked, move |items| {
            let _ = tell.send(items);
        }));
        Tray {
            items,
            requests,
            task,
        }
    }

    /// Waits until the icons are like this.
    #[track_caller]
    fn until(&mut self, like: impl Fn(&[Item]) -> bool) -> impl Future<Output = Vec<Item>> {
        soon(async move {
            loop {
                let items = self.items.recv().await.expect("the tray has ended");
                if like(&items) {
                    return items;
                }
            }
        })
    }

    async fn ask(&self, key: &str, what: ItemUse) -> Result<(), String> {
        let (answer, result) = oneshot::channel();
        let request = Request {
            key: key.into(),
            what,
            answer,
        };
        self.requests.send(request).ok().unwrap();
        soon(result).await.unwrap()
    }
}

/// What an app was asked to do.
type Calls = Arc<Mutex<Vec<String>>>;

struct App {
    title: Arc<Mutex<String>>,
    calls: Calls,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl App {
    #[zbus(property)]
    fn id(&self) -> String {
        "Example App".into()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        self.title.lock().unwrap().clone()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "NeedsAttention".into()
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        "no-such-icon".into()
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        vec![(1, 1, vec![255, 1, 2, 3])]
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        "/Menu".to_owned().try_into().unwrap()
    }
    fn activate(&self, x: i32, y: i32) {
        self.calls.lock().unwrap().push(format!("activate {x} {y}"));
    }
    #[zbus(signal)]
    async fn new_title(emitter: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Menu {
    opened: bool,
    calls: Calls,
}

type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, _parent: i32, _depth: i32, _names: Vec<String>) -> (u32, Layout) {
        let line = |id: i32, label: &str| {
            let about: HashMap<&str, Variant<'_>> =
                HashMap::from([("label", Variant::from(label))]);
            let children: Vec<Variant<'_>> = Vec::new();
            Variant::new(Structure::from((id, about, children)))
                .try_into()
                .unwrap()
        };
        let mut lines = vec![line(1, "_Quit")];
        if self.opened {
            lines.push(line(2, "Fresh"));
        }
        (1, (0, HashMap::new(), lines))
    }
    fn about_to_show(&mut self, _id: i32) -> bool {
        self.opened = true;
        true
    }
    fn event(&self, id: i32, what: String, _data: OwnedVariant, _time: u32) {
        self.calls.lock().unwrap().push(format!("{what} {id}"));
    }
}

struct Running {
    connection: Connection,
    title: Arc<Mutex<String>>,
    calls: Calls,
}

impl Running {
    async fn start(bus: &Bus) -> Running {
        let connection = bus.connect().await;
        let title = Arc::new(Mutex::new("Example".to_owned()));
        let calls = Calls::default();
        let app = App {
            title: title.clone(),
            calls: calls.clone(),
        };
        let menu = Menu {
            opened: false,
            calls: calls.clone(),
        };
        let objects = connection.object_server();
        objects.at(ITEM_PATH, app).await.unwrap();
        objects.at("/Menu", menu).await.unwrap();
        Running {
            connection,
            title,
            calls,
        }
    }

    fn key(&self) -> String {
        format!("{}{ITEM_PATH}", self.connection.unique_name().unwrap())
    }
}

async fn register(connection: &Connection, service: &str) {
    connection
        .call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            &service,
        )
        .await
        .unwrap();
}

/// Waits until the tray is there, as apps do.
async fn wait_for_tray(connection: &Connection) {
    let bus = zbus::fdo::DBusProxy::new(connection).await.unwrap();
    let mut changes = bus.receive_name_owner_changed().await.unwrap();
    let name = zbus::names::BusName::try_from("org.kde.StatusNotifierWatcher").unwrap();
    while !bus.name_has_owner(name.clone()).await.unwrap() {
        futures_util::StreamExt::next(&mut changes).await;
    }
}

#[tokio::test]
async fn tray_icons_gets_independent_keys_without_bus_names_or_changing_titles() {
    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let panel = bus.connect().await;
    soon(wait_for_tray(&panel)).await;
    let one = Running::start(&bus).await;
    let two = Running::start(&bus).await;
    register(&one.connection, ITEM_PATH).await;
    tray.until(|items| items.len() == 1).await;
    register(&two.connection, ITEM_PATH).await;
    let items = tray.until(|items| items.len() == 2).await;
    let rows = soon(tray_icons::apps(&panel)).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "Example");
    assert_eq!(rows[1].name, "Example (2)");
    assert_eq!(rows[0].picture, items[0].picture);
    assert_eq!(rows[0].key, "app.Example App");
    assert_ne!(rows[0].key, rows[1].key);
    one.connection.close().await.unwrap();
    tray.until(|items| items.len() == 1).await;
    *two.title.lock().unwrap() = "153 new messages".into();
    let emitter = zbus::object_server::SignalEmitter::new(&two.connection, ITEM_PATH).unwrap();
    App::new_title(&emitter).await.unwrap();
    let items = tray
        .until(|items| items[0].name == "153 new messages")
        .await;
    assert_eq!(items[0].preference, rows[1].key);
    two.connection.close().await.unwrap();
    tray.until(|items| items.is_empty()).await;
    assert!(soon(tray_icons::apps(&panel)).await.unwrap().is_empty());
    let again = Running::start(&bus).await;
    register(&again.connection, ITEM_PATH).await;
    let items = tray.until(|items| items.len() == 1).await;
    assert_eq!(items[0].preference, rows[0].key);
}

#[tokio::test]
async fn an_app_without_an_id_keeps_its_choice_when_the_title_and_address_change() {
    struct Icon(String, String);

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Icon {
        #[zbus(property)]
        fn id(&self) -> &str {
            &self.0
        }
        #[zbus(property)]
        fn title(&self) -> &str {
            &self.1
        }
    }

    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let mut previous = None;
    for (id, title) in [
        ("", "Inbox (10)"),
        ("chrome_status_icon_2", "Inbox (153)"),
        (":1.4321/Item", "A document"),
    ] {
        let app = bus.connect().await;
        app.object_server()
            .at(ITEM_PATH, Icon(id.into(), title.into()))
            .await
            .unwrap();
        soon(wait_for_tray(&app)).await;
        register(&app, ITEM_PATH).await;
        let items = tray.until(|items| items.len() == 1).await;
        let key = &items[0].preference;
        assert!(key.starts_with("app.") && !key.contains(title) && !key.contains(':'));
        assert_eq!(previous.get_or_insert_with(|| key.clone()), key);
        app.close().await.unwrap();
        tray.until(|items| items.is_empty()).await;
    }
}

#[tokio::test]
async fn an_icon_comes_changes_does_its_work_and_goes() {
    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let app = Running::start(&bus).await;
    soon(wait_for_tray(&app.connection)).await;
    register(&app.connection, ITEM_PATH).await;

    let items = tray
        .until(|items| items.iter().any(|i| !i.menu.is_empty()))
        .await;
    let item = &items[0];
    assert_eq!(
        (item.key.as_str(), item.id.as_str()),
        (app.key().as_str(), "example-app")
    );
    assert_eq!(item.name, "Example");
    assert_eq!(item.status, ItemStatus::NeedsAttention);
    assert!(!item.only_menu);
    let Picture::Pixels(pixels) = &item.picture else {
        panic!("{:?}", item.picture);
    };
    assert_eq!(pixels.rgba, [1, 2, 3, 255]);
    assert_eq!(item.menu[0].text, "Quit");

    *app.title.lock().unwrap() = "3 new messages".into();
    let emitter = zbus::object_server::SignalEmitter::new(&app.connection, ITEM_PATH).unwrap();
    App::new_title(&emitter).await.unwrap();
    tray.until(|items| items[0].name == "3 new messages").await;

    // This app has no method for receiving a token.
    tray.ask(&app.key(), ItemUse::Activate("from-a-click".into()))
        .await
        .unwrap();
    tray.ask(&app.key(), ItemUse::Choose(1)).await.unwrap();
    assert_eq!(*app.calls.lock().unwrap(), ["activate 0 0", "clicked 1"]);
    tray.ask(&app.key(), ItemUse::MenuOpens).await.unwrap();
    tray.until(|items| items[0].menu.len() == 2).await;
    assert!(
        tray.ask(&app.key(), ItemUse::Scroll(1)).await.is_err(),
        "it has no such method"
    );

    let key = app.key();
    app.connection.close().await.unwrap();
    tray.until(|items| items.is_empty()).await;
    assert_eq!(
        tray.ask(&key, ItemUse::Activate(String::new())).await,
        Err("The app has quit.".into())
    );
}

#[tokio::test]
async fn the_clicked_tray_icon_gets_the_token_before_activation() {
    struct Telegram(Calls);

    // As in Qt, the app handles the calls in the order in which they arrive.
    #[zbus::interface(name = "org.kde.StatusNotifierItem", spawn = false)]
    impl Telegram {
        #[zbus(property)]
        fn id(&self) -> &str {
            "TelegramDesktop"
        }
        fn provide_xdg_activation_token(&self, token: &str) {
            self.0.lock().unwrap().push(token.into());
        }
        fn activate(&self, _x: i32, _y: i32) {
            self.0.lock().unwrap().push("activate".into());
        }
    }

    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let app = bus.connect().await;
    let calls = Calls::default();
    app.object_server()
        .at(ITEM_PATH, Telegram(calls.clone()))
        .await
        .unwrap();
    soon(wait_for_tray(&app)).await;
    register(&app, ITEM_PATH).await;
    let shown = tray.until(|items| !items.is_empty()).await;
    for token in ["first", "", "second"] {
        tray.ask(&shown[0].key, ItemUse::Activate(token.into()))
            .await
            .unwrap();
    }
    assert_eq!(
        *calls.lock().unwrap(),
        ["first", "activate", "activate", "second", "activate"]
    );
}

#[tokio::test]
async fn telegram_gives_the_full_count_even_when_its_picture_stays_the_same() {
    struct Telegram(Arc<Mutex<String>>);
    type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Telegram {
        #[zbus(property)]
        fn id(&self) -> &str {
            "TelegramDesktop"
        }
        #[zbus(property)]
        fn title(&self) -> &str {
            self.id()
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Pixmaps {
            vec![(1, 1, vec![255, 1, 2, 3])]
        }
        #[zbus(property)]
        fn tool_tip(&self) -> (String, Pixmaps, String, String) {
            (
                String::new(),
                vec![],
                self.0.lock().unwrap().clone(),
                String::new(),
            )
        }
        #[zbus(signal)]
        async fn new_tool_tip(emitter: &zbus::object_server::SignalEmitter<'_>)
        -> zbus::Result<()>;
    }

    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let app = bus.connect().await;
    let hint = Arc::new(Mutex::new("Telegram Desktop (103)".into()));
    app.object_server()
        .at(ITEM_PATH, Telegram(hint.clone()))
        .await
        .unwrap();
    soon(wait_for_tray(&app)).await;
    register(&app, ITEM_PATH).await;
    let first = tray.until(|items| !items.is_empty()).await;
    assert_eq!(first[0].telegram_unread(), Some(103));

    let emitter = zbus::object_server::SignalEmitter::new(&app, ITEM_PATH).unwrap();
    for (text, count) in [("Telegram Desktop (213)", 213), ("Telegram Desktop", 0)] {
        *hint.lock().unwrap() = text.into();
        Telegram::new_tool_tip(&emitter).await.unwrap();
        let items = tray.until(|items| items[0].hint == text).await;
        assert_eq!(items[0].picture, first[0].picture);
        assert_eq!(items[0].telegram_unread(), Some(count));
    }
}

#[tokio::test]
async fn telegram_can_mute_the_same_count_by_changing_only_its_icon() {
    type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
    struct Icon {
        name: &'static str,
        bg: [u8; 4],
    }
    struct Telegram(Arc<Mutex<Icon>>);
    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Telegram {
        #[zbus(property)]
        fn id(&self) -> &str {
            "TelegramDesktop"
        }
        #[zbus(property)]
        fn title(&self) -> &str {
            self.id()
        }
        #[zbus(property)]
        fn tool_tip(&self) -> (String, Pixmaps, String, String) {
            (
                String::new(),
                vec![],
                "Telegram Desktop (153)".into(),
                String::new(),
            )
        }
        #[zbus(property)]
        fn icon_name(&self) -> String {
            self.0.lock().unwrap().name.to_owned()
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Pixmaps {
            let bg = self.0.lock().unwrap().bg;
            let mut pixels = [255, 30, 145, 215].repeat(48 * 48);
            for row in pixels
                .as_chunks_mut::<4>()
                .0
                .as_chunks_mut::<48>()
                .0
                .iter_mut()
                .skip(24)
            {
                row[24..].fill(bg);
            }
            vec![(48, 48, pixels)]
        }
        #[zbus(signal)]
        async fn new_icon(emitter: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
    }

    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let app = bus.connect().await;
    let red = [255, 242, 60, 52];
    let grey = [255, 136, 136, 136];
    let icon = Arc::new(Mutex::new(Icon { name: "", bg: red }));
    app.object_server()
        .at(ITEM_PATH, Telegram(icon.clone()))
        .await
        .unwrap();
    soon(wait_for_tray(&app)).await;
    register(&app, ITEM_PATH).await;
    let first = tray.until(|items| !items.is_empty()).await;
    assert!(!first[0].telegram_muted);
    let emitter = zbus::object_server::SignalEmitter::new(&app, ITEM_PATH).unwrap();
    for (name, bg, muted) in [
        ("", grey, true),
        ("", red, false),
        ("org.telegram.desktop-mute-symbolic", red, true),
        ("org.telegram.desktop-attention-symbolic", red, false),
        ("", grey, true),
        ("custom-icon", grey, false),
        ("", grey, true),
        ("", [255, 100, 120, 140], false),
    ] {
        *icon.lock().unwrap() = Icon { name, bg };
        Telegram::new_icon(&emitter).await.unwrap();
        let items = tray.until(|items| items[0].telegram_muted == muted).await;
        assert_eq!(items[0].telegram_unread(), Some(153));
    }
}

#[tokio::test]
async fn an_app_that_does_not_answer_holds_up_nobody() {
    struct Silent(Arc<Notify>);
    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Silent {
        #[zbus(property)]
        async fn title(&self) -> String {
            self.0.notified().await;
            String::new()
        }
    }
    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let silent = bus.connect().await;
    let never = Arc::new(Notify::new());
    silent
        .object_server()
        .at(ITEM_PATH, Silent(never.clone()))
        .await
        .unwrap();
    soon(wait_for_tray(&silent)).await;
    register(&silent, ITEM_PATH).await;
    // This one announces itself before it has an icon.
    let late = Running::start(&bus).await;
    register(&late.connection, "/Later").await;
    let app = Running::start(&bus).await;
    register(&app.connection, ITEM_PATH).await;
    let items = tray.until(|items| !items.is_empty()).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, app.key());

    let calls = Calls::default();
    let title = Arc::new(Mutex::new("Late".to_owned()));
    late.connection
        .object_server()
        .at("/Later", App { title, calls })
        .await
        .unwrap();
    tray.until(|items| items.iter().any(|item| item.name == "Late"))
        .await;
    never.notify_waiters();
}

#[tokio::test]
async fn icons_are_there_again_after_the_taskbar_was_restarted() {
    let bus = Bus::start();
    let app = Running::start(&bus).await;
    // It doesn't announce itself a second time. The other one has quit meanwhile.
    let before = vec![
        ":1.9999/StatusNotifierItem".into(),
        "nonsense".into(),
        app.key(),
    ];
    let mut tray = Tray::start(&bus, before).await;
    let items = tray.until(|items| items.len() == 1).await;
    assert_eq!(items[0].name, "Example");

    let reply = app
        .connection
        .call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(
                "org.kde.StatusNotifierWatcher",
                "RegisteredStatusNotifierItems",
            ),
        )
        .await
        .unwrap();
    let listed: OwnedVariant = reply.body().deserialize().unwrap();
    assert!(format!("{listed:?}").contains(&app.key()));
    assert!(!tray.task.is_finished());
}

#[tokio::test]
async fn an_icon_that_never_rests_is_read_a_few_times_a_second() {
    let bus = Bus::start();
    let mut tray = Tray::start(&bus, vec![]).await;
    let app = Running::start(&bus).await;
    soon(wait_for_tray(&app.connection)).await;
    register(&app.connection, ITEM_PATH).await;
    tray.until(|items| !items.is_empty()).await;
    let emitter = zbus::object_server::SignalEmitter::new(&app.connection, ITEM_PATH).unwrap();
    let begin = std::time::Instant::now();
    let mut number = 0;
    while begin.elapsed() < Duration::from_secs(1) {
        number += 1;
        *app.title.lock().unwrap() = format!("Frame {number}");
        App::new_title(&emitter).await.unwrap();
        tokio::task::yield_now().await;
    }
    let last = format!("Frame {number}");
    let mut told = 0;
    soon(async {
        loop {
            told += 1;
            if tray.items.recv().await.unwrap()[0].name == last {
                break;
            }
        }
    })
    .await;
    assert!(number > 20, "only {number} changes");
    assert!(told <= 8, "{told} times for {number} changes");
}
