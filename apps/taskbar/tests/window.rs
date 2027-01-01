//! The taskbar with its window, but without a compositor: real clicks and keys, and pictures. Everything outside is the test.

use doma_bus::types::{
    BatteryLevel, BatteryWarning, Job, JobState, Missed, Pending, PendingState, PowerNow, Reach,
    Status, StaysAwake, Uncommitted, Version,
};
use doma_desktop::{Screen, ToCompositor, ToProgram, WindowAction};
use doma_platform::power::Turn;
use doma_profile::{
    Activation, Change, Difference, Display, PowerAction, PowerMode, Projection, activation_of,
    app_title,
};
use doma_screens::protocol::{Node, Rect, Window};
use doma_taskbar::app::{APP, Bar, Msg};
use doma_taskbar::model::apps::{App as Installed, Catalog, Icon, Kind};
use doma_taskbar::model::tray::*;
use doma_taskbar::model::{How, ItemUse, News, Order, Recent, Refusal, Reply, Sent};
use doma_taskbar::view::SIGN;
use doma_toolkit::{Harness, Kind as Sort, Layer, Mods, MouseButton, Sender};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

struct Desk {
    app: Harness<Bar>,
    sent: Rc<RefCell<Vec<Sent>>>,
    outside: Rc<RefCell<Option<Sender<Msg>>>>,
    /// The tray icons that the app asked for when it began.
    before: Rc<RefCell<Vec<String>>>,
}

fn catalog() -> Catalog {
    let app = |id: &str, name: &str| Installed {
        id: id.into(),
        name: name.into(),
        icon: Icon::look(id),
        class: None,
        hidden: false,
        kind: None,
        group: None,
    };
    Catalog::new(vec![
        Installed {
            kind: Some(Kind::Browser),
            ..app("firefox", "Firefox")
        },
        app("blender", "Blender"),
        app("editor", "Text Editor"),
        Installed {
            hidden: true,
            ..app("viewer", "Viewer")
        },
    ])
}

fn window(id: u64, app: &str, title: &str, area: (f64, f64, f64, f64)) -> Window {
    Window {
        id,
        app: app.into(),
        title: title.into(),
        bounds: Rect {
            x: area.0,
            y: area.1,
            width: area.2,
            height: area.3,
        },
        shadow: None,
        title_bar: Rect::default(),
        active: false,
        visible: true,
        pid: None,
        has_tree: false,
        parent: None,
        minimized: false,
        maximized: false,
        attention: false,
        silent: false,
        icon: None,
        display: None,
    }
}

/// The windows in the scene `work` of the design.
fn windows() -> Vec<Window> {
    let place = (118.0, 30.0, 526.0, 340.0);
    vec![
        window(1, "firefox", "The Harbor Museum - Firefox", place),
        window(2, "terminal", "Terminal", place),
        window(3, "editor", "script.txt - Text Editor", place),
        Window {
            active: true,
            icon: Some("home".into()),
            ..window(4, "explorer", "Home", place)
        },
    ]
}

impl Desk {
    fn empty() -> Desk {
        let sent: Rc<RefCell<Vec<Sent>>> = Rc::default();
        let outside: Rc<RefCell<Option<Sender<Msg>>>> = Rc::default();
        let before: Rc<RefCell<Vec<String>>> = Rc::default();
        let app = {
            let (sent, outside, before) = (sent.clone(), outside.clone(), before.clone());
            Harness::new(APP, move |start, cx| {
                let (sent, outside, before) = (sent.clone(), outside.clone(), before.clone());
                Bar::new(&start, cx, move |items, cx| {
                    *before.borrow_mut() = items;
                    *outside.borrow_mut() = Some(cx.sender());
                    Box::new(move |order| sent.borrow_mut().push(order))
                })
            })
        };
        Desk {
            app,
            sent,
            outside,
            before,
        }
    }

    /// The scene `work` of the design.
    fn new() -> Desk {
        let mut desk = Desk::empty();
        desk.hear(News::Time(
            "2026-12-24T14:05:00+01:00[Europe/Berlin]".parse().unwrap(),
        ));
        desk.hear(News::Apps(catalog()));
        desk.hear(News::Status(Box::new(changes(2))));
        desk.hear(News::Night(Night::Warm));
        let network = |name: &str, used, ready| Wireless {
            id: name.into(),
            name: name.into(),
            used,
            ready,
            secured: name != "Harbor Cafe",
            gone: false,
            waves: 3,
        };
        desk.hear(News::Network(Some(Network {
            wired: false,
            internet: Internet::Yes,
            wifi: Some(Wifi {
                on: true,
                networks: vec![
                    network("Atelier", Use::Yes, true),
                    network("Atelier Guests", Use::No, false),
                    network("Harbor Cafe", Use::No, true),
                ],
            }),
        })));
        let device = |name: &str, used| Device {
            id: name.into(),
            name: name.into(),
            used,
            battery: None,
        };
        desk.hear(News::Bluetooth(Some(Bluetooth {
            on: true,
            devices: vec![
                device("Studio speaker", Use::Yes),
                device("Desk keyboard", Use::Yes),
                device("Gamepad", Use::No),
            ],
        })));
        let output = |name: &str, chosen| Output {
            id: name.into(),
            name: name.into(),
            chosen,
        };
        desk.hear(News::Sound(Some(Sound {
            volume: 62,
            muted: false,
            outputs: vec![
                output("Studio speaker", true),
                output("Built-in sound", false),
            ],
            inputs: vec![
                output("Built-in microphone", true),
                output("Headset", false),
            ],
        })));
        desk.says(ToProgram::Displays {
            list: vec![Display {
                main: false,
                name: "one".into(),
                on: true,
                x: 0,
                y: 0,
                width: 1440,
                height: 900,
                refresh: 60_000,
                scale: 1.0,
                rotation: 0,
            }],
            unconfirmed: false,
            seconds: None,
            screens: vec![],
            projection: None,
            copies: vec![],
            was: None,
        });
        desk.says(ToProgram::Windows { list: windows() });
        desk
    }

    fn hear(&mut self, news: News) {
        self.outside
            .borrow()
            .as_ref()
            .unwrap()
            .send(Msg::News(news));
        self.app.settle();
    }

    fn says(&mut self, line: ToProgram) {
        self.app.from_desktop(&line);
        self.app.settle();
    }

    /// The orders since the last time.
    fn orders(&mut self) -> Vec<Order> {
        self.sent
            .take()
            .into_iter()
            .map(|sent| sent.order)
            .collect()
    }

    fn answer(&mut self, result: Result<Reply, Refusal>) {
        let ticket = self.sent.borrow().last().expect("an order").ticket;
        self.sent.borrow_mut().clear();
        self.hear(News::Answer(ticket, result));
    }

    /// Finds controls in the bar again, and not in what is open below it.
    fn on_the_bar(&mut self) {
        self.app.activate_window("taskbar");
    }

    fn save(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("TASKBAR_PICTURES") {
            let folder = std::path::PathBuf::from(folder);
            std::fs::create_dir_all(&folder).unwrap();
            self.app
                .save_picture(folder.join(format!("{name}.png")))
                .unwrap();
        }
    }
}

#[test]
fn it_looks_like_the_design() {
    let mut desk = Desk::new();
    desk.save("work");
    let names: Vec<String> = (0..4)
        .map(|n| desk.app.node(&format!("taskbar.window.{n}")).name)
        .collect();
    assert_eq!(
        names,
        [
            "The Harbor Museum - Firefox",
            "Terminal",
            "script.txt - Text Editor",
            "Home",
        ]
    );
    assert_eq!(desk.app.size_of("taskbar"), (1440.0, 40.0));
    let place = |id: &str| {
        let bounds = desk.app.node(id).bounds;
        (bounds.x, bounds.y, bounds.width, bounds.height)
    };
    // As in the approved design.
    assert_eq!(place("taskbar.start"), (2.0, 4.0, 74.0, 34.0));
    assert_eq!(place("taskbar.window.0"), (231.0, 4.0, 180.0, 34.0));
    assert_eq!(place("taskbar.window.3"), (780.0, 4.0, 180.0, 34.0));
    // The signs are 24 apart, and the last one is beside the time.
    assert_eq!(place("tray.awake").0, place("taskbar.changes").0 + 24.0);
    assert_eq!(place("tray.wifi").0, place("tray.awake").0 + 24.0);
    assert_eq!(desk.app.node("taskbar.clock").name, "14:05");
    let node = desk.app.node("taskbar.changes");
    assert_eq!(
        (node.name.as_str(), node.value.as_deref()),
        ("2 changes", Some("2"))
    );
}

fn difference(key: &str, text: &str) -> Difference {
    Difference {
        key: key.into(),
        text: text.into(),
        activation: activation_of(key).unwrap_or(Activation::Rebuild),
        sensitive: false,
        computers: vec![],
    }
}

fn changes(count: usize) -> Status {
    Status {
        uncommitted: (0..count)
            .map(|n| Uncommitted {
                id: n.to_string(),
                difference: difference("x", "x"),
                files: vec![],
                when: None,
            })
            .collect(),
        ..Status::default()
    }
}

fn installed(app: &str, state: PendingState) -> Vec<Pending> {
    let text = format!("{} installed", app_title(app));
    vec![Pending {
        difference: difference(&format!("software.apps.{app}"), &text),
        state,
        snapshot: None,
        error: None,
        log: None,
    }]
}

fn job(percent: u8) -> Job {
    Job {
        id: "job-1".into(),
        kind: "apps".into(),
        about: Some("blender".into()),
        state: JobState::Running,
        text: "Downloading blender-5.1".into(),
        percent: Some(percent),
        error: None,
        code: None,
        result: None,
    }
}

#[test]
fn the_sign_for_changes_is_there_while_there_is_something_to_do() {
    let mut desk = Desk::empty();
    let there = |desk: &Desk| desk.app.has("taskbar.changes");
    desk.hear(News::Apps(catalog()));
    assert!(!there(&desk), "nothing is known yet");
    desk.hear(News::Status(Box::default()));
    assert!(!there(&desk), "nothing to commit");
    desk.hear(News::ProfileGone);
    desk.save("changes-unavailable");
    assert!(there(&desk));

    let mut status = changes(1);
    status.pending = installed("blender", PendingState::Building);
    desk.hear(News::Status(Box::new(status.clone())));
    desk.hear(News::Job(Box::new(job(40))));
    desk.save("changes-on-their-way");
    assert_eq!(desk.app.node("taskbar.changes").name, "1 change");

    status = Status {
        visiting: Some(Version {
            id: "a".into(),
            message: "Firefox and printing".into(),
            computer: "desktop".into(),
            time: String::new(),
            current: true,
            reach: Reach::RightAway,
            local: false,
        }),
        ..Status::default()
    };
    desk.hear(News::Status(Box::new(status)));
    desk.save("changes-visiting");
    let node = desk.app.node("taskbar.changes");
    assert_eq!(node.value.as_deref(), Some("visiting"));

    desk.app.click("taskbar.changes");
    assert_eq!(desk.orders(), [opens("changes")]);
}

fn opens(app: &str) -> Order {
    Order::Open {
        app: app.into(),
        files: vec![],
    }
}

const BALLOON: &str = "taskbar.balloon";

#[test]
fn a_balloon_says_once_that_changes_are_not_committed() {
    let mut desk = Desk::new();
    assert!(!desk.app.has(BALLOON), "more may follow");
    desk.app.pass(Duration::from_secs(3));
    desk.save("balloon");
    assert_eq!(desk.app.node(BALLOON).name, "2 changes are not committed");
    desk.hear(News::Status(Box::new(changes(3))));
    assert_eq!(desk.app.node(BALLOON).name, "3 changes are not committed");
    desk.app.pass(Duration::from_secs(20));
    assert!(!desk.app.has(BALLOON), "it goes by itself");
    desk.hear(News::Status(Box::new(changes(4))));
    desk.app.pass(Duration::from_secs(5));
    assert!(!desk.app.has(BALLOON), "once is enough");
    desk.app.restart();
    desk.hear(News::Status(Box::new(changes(4))));
    desk.app.pass(Duration::from_secs(5));
    assert!(!desk.app.has(BALLOON), "also after a restart");

    // Everything was committed, and then there is something new.
    desk.hear(News::Status(Box::default()));
    desk.hear(News::Status(Box::new(changes(1))));
    desk.app.pass(Duration::from_secs(5));
    assert_eq!(desk.app.node(BALLOON).name, "1 change is not committed");
    desk.app.click(BALLOON);
    assert!(!desk.app.has(BALLOON));
    assert_eq!(desk.orders(), [opens("changes")]);
}

#[test]
fn balloons_come_one_at_a_time_and_not_to_someone_who_is_looking() {
    let mut desk = Desk::new();
    let mut shown = mail(5, "Ben Okafor", "The boats are in.", false);
    shown.shown = true;
    desk.hear(News::Missed(vec![shown.clone()]));
    desk.app.pass(Duration::from_secs(5));
    assert!(!desk.app.has(BALLOON), "a notification is on the screen");
    shown.shown = false;
    desk.hear(News::Missed(vec![shown.clone()]));
    desk.app.pass(Duration::from_secs(5));
    assert!(desk.app.has(BALLOON));
    shown.shown = true;
    desk.hear(News::Missed(vec![shown.clone()]));
    assert!(
        !desk.app.has(BALLOON),
        "it gives way to the next notification"
    );
    shown.shown = false;
    desk.hear(News::Missed(vec![shown]));
    desk.app.pass(Duration::from_secs(5));
    assert!(desk.app.has(BALLOON), "and comes back after it");
    desk.app.pass(Duration::from_secs(20));

    let mut status = changes(2);
    status.pending = installed("steam", PendingState::Built);
    desk.hear(News::Status(Box::new(status.clone())));
    desk.app.pass(Duration::from_secs(5));
    assert_eq!(desk.app.node(BALLOON).name, "Steam is built");
    desk.app.pass(Duration::from_secs(20));

    let mut own = window(9, "changes", "Your changes", (0.0, 0.0, 9.0, 9.0));
    own.active = true;
    desk.says(ToProgram::WindowChanged { window: own });
    status.pending = installed("steam", PendingState::Failed);
    desk.hear(News::Status(Box::new(status)));
    desk.app.pass(Duration::from_secs(5));
    assert!(!desk.app.has(BALLOON));
}

fn item(key: &str, id: &str, color: [u8; 4], only_menu: bool) -> Item {
    Item {
        key: key.into(),
        id: id.into(),
        preference: format!("app.{id}"),
        name: id.into(),
        hint: "Two new messages".into(),
        status: ItemStatus::Active,
        telegram_muted: false,
        picture: Picture::Pixels(Arc::new(Pixels {
            width: 22,
            height: 22,
            rgba: color.repeat(22 * 22),
        })),
        only_menu,
        menu: vec![ItemEntry {
            id: 7,
            text: "Quit".into(),
            enabled: true,
            ..ItemEntry::default()
        }],
    }
}

fn mail(id: u32, title: &str, text: &str, new: bool) -> Missed {
    Missed {
        id,
        app: "Firefox".into(),
        entry: Some("firefox".into()),
        title: title.into(),
        text: text.into(),
        time: "2026-12-24T11:20:00Z".into(),
        urgent: false,
        new,
        opens: true,
        ..Missed::default()
    }
}

/// A laptop with everything in the tray there can be.
fn laptop() -> Desk {
    let mut desk = Desk::new();
    desk.hear(News::Battery(Some(Battery {
        percent: 82,
        minutes: Some(190),
        ..Battery::default()
    })));
    desk.hear(News::Items(vec![
        item(":1.5/a", "signal", [40, 90, 200, 255], false),
        item(":1.6/a", "nextcloud", [30, 140, 90, 255], true),
    ]));
    desk.hear(News::Missed(vec![
        mail(
            5,
            "Ben Okafor",
            "The boats are in. Are you coming down to the harbor before it gets dark?",
            true,
        ),
        mail(4, "Download finished", "tide-tables-december.pdf", true),
        mail(2, "Low disk space", "", false),
    ]));
    desk.orders();
    desk
}

fn builds(count: u32) -> Vec<Build> {
    (0..count)
        .map(|i| Build {
            id: i.to_string(),
            project: "doma-os".into(),
            command: "cargo build".into(),
            stage: if i < 2 { "Building" } else { "Queued" }.into(),
            progress: None,
            queued: i >= 2,
        })
        .collect()
}

#[test]
fn the_hammer_counts_running_and_queued_jobs() {
    use doma_look::{Look, Paint};
    let mut desk = laptop();
    let red = Look::built_in().color(Paint::Unread).to_array();
    let mut previous = Vec::new();
    for count in [0, 1, 3, 2, 1, 0, 99, 100, 101] {
        desk.hear(News::Builds(Some(builds(count))));
        if count == 3 {
            assert_eq!(
                desk.app.node("tray.builds").value.as_deref(),
                Some("2 running, 1 queued")
            );
            desk.save("build-server-active");
            // Let the laptop's announcement about uncommitted changes finish.
            desk.app.pass(Duration::from_secs(60));
            let rest = desk.app.counts();
            desk.app.pass(Duration::from_secs(3600));
            assert_eq!(desk.app.counts().frames, rest.frames);
            assert_eq!(desk.app.counts().wakeups, rest.wakeups);
        }
        let pixels = desk.app.picture();
        let area = desk.app.node("tray.builds").bounds;
        let mut badge = Vec::new();
        for y in 0..area.height as u32 {
            for x in 0..area.width as u32 {
                badge.push(pixels.pixel(area.x as u32 + x, area.y as u32 + y) == red);
            }
        }
        assert_eq!(badge.contains(&true), count > 0, "{count} jobs");
        assert_ne!(badge, previous, "the count changes even beyond 99");
        previous = badge;
    }
    desk.hear(News::Builds(None));
    assert!(!desk.app.has("tray.builds"));
}

#[test]
fn the_build_server_sign_only_appears_when_enabled_and_opens_a_live_list() {
    let mut desk = laptop();
    assert!(!desk.app.has("tray.builds"));
    desk.hear(News::Builds(Some(vec![])));
    desk.save("build-server-tray");
    assert_eq!(desk.app.node("tray.builds").value.as_deref(), Some("Idle"));
    desk.app.click("tray.builds");
    assert!(desk.app.has("tray.builds.empty"));
    desk.save("build-server-idle");
    let job = |id: &str, project: &str, command: &str, stage: &str, progress| Build {
        id: id.into(),
        project: project.into(),
        command: command.into(),
        stage: stage.into(),
        progress,
        queued: stage == "Queued",
    };
    let mut jobs = vec![
        job(
            "a",
            "doma-os · main",
            "cargo build",
            "Building · 143 of 208 crates",
            Some((143, 208)),
        ),
        job(
            "b",
            "doma-os · explorer",
            "cargo test",
            "Testing · 12 of 50 tests",
            Some((12, 50)),
        ),
        job("c", "clipboard · main", "cargo check", "Queued", None),
    ];
    desk.hear(News::Builds(Some(jobs.clone())));
    assert!(!desk.app.has("tray.builds.empty"));
    assert!(desk.app.has("tray.builds.c.stage"));
    assert!(!desk.app.has("tray.builds.c.progress"));
    assert_eq!(
        desk.app.node("tray.builds.b.progress").value.as_deref(),
        Some("24 %")
    );
    desk.save("build-server-panel");
    jobs.remove(1);
    jobs[0].stage = "Linking".into();
    jobs[0].progress = None;
    desk.hear(News::Builds(Some(jobs.clone())));
    assert!(!desk.app.has("tray.builds.b.stage"));
    assert!(!desk.app.has("tray.builds.a.progress"));
    for i in 0..25 {
        jobs.push(job(
            &format!("wait{i}"),
            "A very long project name ".repeat(8).as_str(),
            "cargo nextest",
            "Queued",
            None,
        ));
    }
    desk.hear(News::Builds(Some(jobs)));
    assert!(desk.app.size_of("tray.builds.menu").1 < 550.0);
    desk.app.scroll("tray.builds.list", 3000.0);
    desk.app.click("tray.builds.open");
    assert_eq!(
        desk.orders(),
        [Order::Open {
            app: "builds".into(),
            files: vec![]
        }]
    );
    assert_eq!(desk.app.windows().len(), 1);
    desk.app.click("tray.builds");
    desk.hear(News::Builds(None));
    assert_eq!(desk.app.windows().len(), 1);
    assert!(!desk.app.has("tray.builds"));
}

#[test]
fn notification_center_selects_opens_and_reopens_after_dismissing_all() {
    let mut desk = laptop();
    desk.save("laptop");
    assert_eq!(
        desk.app.node("tray.battery").value.as_deref(),
        Some("82%, 3:10 hours left")
    );
    let missed = desk.app.node("taskbar.missed");
    assert_eq!(missed.name, "2 unread");
    let tail = 1440.0 - f64::from(SIGN);
    assert!(
        (missed.bounds.x..missed.bounds.x + missed.bounds.width).contains(&tail),
        "the tail of the balloon must still point to the bell"
    );
    desk.app.click("taskbar.missed");
    desk.save("missed");
    assert_eq!(desk.app.node("taskbar.missed.5").name, "Ben Okafor");
    desk.app.press("Down");
    desk.app.press("Down");
    desk.save("missed-marked");
    desk.app.press("Return");
    assert_eq!(desk.orders(), [Order::MarkRead(vec![4])]);
    desk.save("missed-selected");
    desk.app.click("taskbar.missed.4.open");
    assert_eq!(desk.orders(), [Order::AnswerMissed(4, String::new())]);
    assert_eq!(desk.app.windows().len(), 1, "the list closes");
    assert_eq!(desk.app.node("taskbar.missed").name, "1 unread");

    desk.app.click("taskbar.missed");
    assert_eq!(
        desk.app.node("taskbar.missed.4").value.as_deref(),
        Some("seen")
    );
    desk.app.click("taskbar.missed.read");
    assert_eq!(desk.orders(), [Order::MarkRead(vec![5])]);
    assert!(desk.app.node("taskbar.missed.read").disabled);
    desk.app.click("taskbar.missed.clear");
    assert_eq!(desk.orders(), [Order::ForgetMissed(vec![5, 4, 2])]);
    desk.app.click("taskbar.missed");
    assert!(desk.app.has("taskbar.missed.empty"));
    assert!(desk.app.node("taskbar.missed.clear").disabled);
}

#[test]
fn notification_center_closing_keeps_unread_and_read_entries() {
    let mut desk = Desk::new();
    desk.hear(News::Missed(vec![
        mail(
            5,
            "Download finished",
            "Harbor map.pdf is in Downloads.",
            true,
        ),
        mail(
            4,
            "Updates available",
            "New versions of 3 apps are available.",
            true,
        ),
        mail(2, "Screenshot saved", "The picture is in Pictures.", false),
    ]));
    desk.app.click("taskbar.missed");
    desk.app.press("Escape");
    assert!(desk.orders().is_empty());
    assert_eq!(desk.app.node("taskbar.missed").name, "2 unread");
    desk.app.click("taskbar.missed");
    desk.app.click("taskbar.missed.4");
    assert!(desk.app.node("taskbar.missed.4").selected);
    assert!(desk.app.has("taskbar.missed.4.open"));
    assert!(!desk.app.has("taskbar.missed.5.open"));
    desk.app.click("taskbar.missed.read");
    desk.app.press("Escape");
    assert_eq!(
        desk.orders(),
        [Order::MarkRead(vec![4]), Order::MarkRead(vec![5])]
    );
    assert_eq!(desk.app.node("taskbar.missed").name, "3 notifications");
    desk.app.click("taskbar.missed");
    assert!(!desk.app.has("taskbar.missed.4.open"));
    for id in [5, 4, 2] {
        assert_eq!(
            desk.app
                .node(&format!("taskbar.missed.{id}"))
                .value
                .as_deref(),
            Some("seen")
        );
        assert!(desk.app.has(&format!("taskbar.missed.{id}.close")));
    }
}

#[test]
fn notification_center_dismisses_without_reading_and_scrolls_past_eight() {
    let mut desk = Desk::new();
    desk.hear(News::Missed(
        (1..=30)
            .rev()
            .map(|id| mail(id, "Message", "Still here", true))
            .collect(),
    ));
    desk.app.click("taskbar.missed");
    assert!(!desk.app.has("taskbar.missed.30.open"));
    desk.app.click("taskbar.missed.30.close");
    assert_eq!(desk.orders(), [Order::ForgetMissed(vec![30])]);
    assert!(desk.app.size_of("taskbar.missed.menu").1 < 550.0);
    desk.app.scroll("taskbar.missed.history", 3000.0);
    desk.app.click("taskbar.missed.1");
    assert_eq!(desk.orders(), [Order::MarkRead(vec![1])]);
    desk.save("missed-history");
    desk.app.press("Escape");
    assert!(desk.orders().is_empty());
    assert_eq!(desk.app.node("taskbar.missed").name, "28 unread");
}

#[test]
fn notification_center_unfolds_long_messages_and_keeps_live_actions() {
    let mut desk = laptop();
    let mut long = mail(7, "Backup", &"Copied Home to the attic. ".repeat(18), true);
    long.opens = false;
    let mut slow = mail(5, "Ben Okafor", "The boats are in.", true);
    slow.buttons = vec![doma_bus::types::MissedButton {
        key: "reply".into(),
        text: "Reply".into(),
    }];
    desk.hear(News::Missed(vec![long, slow, mail(4, "Mail", "Hi", false)]));
    desk.app.click("taskbar.missed");
    let height = |desk: &Desk| desk.app.size_of("taskbar.missed.menu").1;
    let before = height(&desk);
    desk.app.click("taskbar.missed.7");
    desk.save("missed-long");
    assert!(height(&desk) > before + 60.0, "all of it shows");
    assert_eq!(desk.orders(), [Order::MarkRead(vec![7])]);

    // With keys alone: the next one, its button, and the last one off the list.
    desk.app.press("Down");
    desk.app.press("Return");
    desk.save("missed-buttons");
    assert_eq!(desk.orders(), [Order::MarkRead(vec![5])]);
    assert!(desk.app.has("taskbar.missed.5.open"));
    desk.app.press("Down");
    desk.app.press("Delete");
    assert_eq!(desk.orders(), [Order::ForgetMissed(vec![4])]);
    desk.app.press("Down");
    assert!(desk.app.node("taskbar.missed.7").selected, "it goes round");
    desk.app.click("taskbar.missed.5.action.reply");
    assert_eq!(desk.orders(), [Order::AnswerMissed(5, "reply".into())]);
}

#[test]
fn return_chooses_the_line_that_is_marked() {
    let mut desk = Desk::new();
    let marked = |desk: &Desk| -> Vec<String> {
        ["Studio speaker", "Built-in sound"]
            .iter()
            .filter(|name| {
                desk.app
                    .node(&format!("tray.volume.output.{name}"))
                    .selected
            })
            .map(|name| (*name).to_owned())
            .collect()
    };
    desk.app.click("tray.volume");
    desk.orders();
    assert_eq!(focused(&desk.app.tree()), ["tray.volume.level"]);
    assert!(marked(&desk).is_empty());
    desk.app.press("Tab");
    assert!(
        desk.app.node("tray.volume.mute").selected,
        "Tab marks as well"
    );
    desk.app.press("Down");
    assert_eq!(marked(&desk), ["Studio speaker"]);
    desk.app.press("Down");
    assert_eq!(marked(&desk), ["Built-in sound"], "and only one is marked");
    desk.app.press("Return");
    assert_eq!(
        desk.orders(),
        [Order::System(Wish::Output("Built-in sound".into()))]
    );

    // The next time, the arrow keys change the volume again.
    desk.on_the_bar();
    desk.app.click("tray.volume");
    assert_eq!(focused(&desk.app.tree()), ["tray.volume.level"]);
    desk.app.press("Right");
    assert!(matches!(
        desk.orders()[..],
        [Order::System(Wish::Volume(_))]
    ));
    // The pointer marks too, and the arrows go on from there.
    desk.app.hover("tray.volume.output.Studio speaker");
    assert_eq!(marked(&desk), ["Studio speaker"]);
    desk.app.press("Up");
    assert_eq!(marked(&desk), ["Built-in sound"]);
}

#[test]
fn a_shortcut_leads_to_the_taskbar_and_back() {
    use doma_toolkit::BarKeyboard;
    let mut desk = laptop();
    let keyboard = |desk: &Desk| match &desk.app.windows()[0].kind {
        Sort::Bar(bar) => bar.keyboard,
        other => panic!("{other:?}"),
    };
    assert_eq!(keyboard(&desk), BarKeyboard::OnDemand);
    desk.hear(News::Called);
    assert_eq!(keyboard(&desk), BarKeyboard::Exclusive);
    assert_eq!(focused(&desk.app.tree()), ["taskbar.start"]);
    desk.save("by-key");
    desk.app.press("Tab");
    assert_eq!(focused(&desk.app.tree()), ["taskbar.show-desktop"]);
    desk.app.press("Escape");
    assert_eq!(keyboard(&desk), BarKeyboard::OnDemand, "Esc goes back");

    // Whatever opens something gives the keyboard away, and a question has a window of its own.
    desk.hear(News::Called);
    desk.app.click("taskbar.changes");
    assert_eq!(keyboard(&desk), BarKeyboard::OnDemand);
    desk.hear(News::Called);
    desk.app.click("taskbar.clock");
    assert_eq!(
        keyboard(&desk),
        BarKeyboard::Exclusive,
        "a popup is a part of it"
    );
}

#[test]
fn muting_telegram_changes_only_its_badge_even_at_the_same_count() {
    use doma_look::{Look, Paint};
    let mut desk = Desk::new();
    desk.hear(News::Builds(Some(builds(2))));
    desk.hear(News::Missed(vec![mail(1, "Message", "Hello", true)]));
    let mut telegram = item(":1.5/a", "telegramdesktop", [0; 4], false);
    telegram.hint = "Telegram Desktop (153)".into();
    desk.hear(News::Items(vec![telegram.clone()]));
    let id = "tray.item.telegramdesktop";
    let bounds = desk.app.node(id).bounds;
    let active = desk.app.picture();
    telegram.telegram_muted = true;
    desk.hear(News::Items(vec![telegram.clone()]));
    let muted = desk.app.picture();
    assert_eq!(bounds, desk.app.node(id).bounds);

    let look = Look::built_in();
    let red = look.color(Paint::Unread).to_array();
    let grey = look.color(Paint::Dark).to_array();
    let white = look.color(Paint::Light).to_array();
    let mut changed = false;
    for y in 0..active.height {
        for x in 0..active.width {
            let before = active.pixel(x, y);
            let after = muted.pixel(x, y);
            if before != after {
                assert_ne!(before, white, "the digits stay in place");
                assert!((bounds.x as u32..(bounds.x + bounds.width) as u32).contains(&x));
                if before == red {
                    assert_eq!(after, grey);
                    changed = true;
                }
            }
        }
    }
    assert!(changed);
    telegram.telegram_muted = false;
    desk.hear(News::Items(vec![telegram]));
    assert_eq!(desk.app.picture(), active);
}

#[test]
fn telegram_keeps_the_plane_level_and_every_digit_visible() {
    use doma_look::{Look, Paint};
    const ID: &str = "tray.item.telegramdesktop";
    let look = Look::built_in();
    let mut desk = Desk::new();
    let mut plain = item(":1.4/a", "plain", [0; 4], false);
    plain.picture = Picture::Icon(Icon::look("telegram"));
    // Even when Telegram sends the very same picture for two different counts.
    let mut telegram = item(":1.5/a", "telegramdesktop", [40, 90, 200, 255], false);
    telegram.name = "TelegramDesktop".into();
    for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        desk.app.set_scale(scale);
        let px = |n: f64| (n * f64::from(scale)).round() as u32;
        let mut previous = Vec::new();
        for count in [3, 103, 213, 999, u32::MAX, 0] {
            telegram.hint = match count {
                0 => "Telegram Desktop".into(),
                _ => format!("Telegram Desktop ({count})"),
            };
            desk.hear(News::Items(vec![plain.clone(), telegram.clone()]));
            let picture = desk.app.picture();
            let app = desk.app.node(ID).bounds;
            let other = desk.app.node("tray.item.plain").bounds;
            let left = px(app.x);
            let right = px(app.x + app.width);
            assert_eq!(right, px(desk.app.node("taskbar.changes").bounds.x));
            let rows = (px(app.y) + px(1.0))..(px(app.y + app.height) - px(1.0));
            let side = px(look.size.icon_small.into());
            // Everything to the left of the count matches an ordinary tray icon, including its height.
            for y in rows.clone() {
                for x in 0..side {
                    assert_eq!(
                        picture.pixel(left + x, y),
                        picture.pixel(px(other.x) + x, y)
                    );
                }
            }
            let badge = if count == 0 {
                Paint::Dark
            } else {
                Paint::Unread
            };
            let mut columns = Vec::new();
            let mut fill = false;
            for x in left + side..right {
                let mut stroke = 0;
                for y in rows.clone() {
                    let dot = picture.pixel(x, y);
                    fill |= dot == look.color(badge).to_array();
                    stroke += u32::from(dot == look.color(Paint::Light).to_array());
                }
                columns.push(stroke);
            }
            assert!(fill);
            // At whole scales the pixel font has a clear gap between digits. Fractional scales smooth them.
            assert!(columns.iter().any(|&ink| ink > 0));
            assert_eq!(columns.last(), Some(&0), "the last digit fits");
            if scale.fract() == 0. {
                let digits = columns
                    .split(|&ink| ink == 0)
                    .filter(|s| !s.is_empty())
                    .count();
                assert_eq!(digits, count.to_string().len(), "{count} at {scale}");
            }
            if count == 213 {
                assert_ne!(columns, previous, "103 and 213 share their last digit");
            }
            previous = columns;
        }
    }
    desk.orders();
    desk.app.point_at(ID, 0.75, 0.65);
    desk.app.press_button(MouseButton::Left);
    desk.app.release_button(MouseButton::Left);
    assert_eq!(
        desk.orders(),
        [Order::Item(
            telegram.key,
            ItemUse::Activate("a-token".into())
        )]
    );
}
#[test]
fn the_clock_and_notification_shortcut_work_with_every_icon_hidden() {
    let mut desk = laptop();
    desk.hear(News::Sharing(vec![doma_bus::types::Shared {
        id: "/a".into(),
        app: "Firefox".into(),
        sees: vec!["Notes".into()],
    }]));
    desk.hear(News::Builds(Some(builds(0))));
    let signs = [
        "tray.sharing",
        "taskbar.changes",
        "tray.builds",
        "tray.awake",
        "tray.wifi",
        "tray.bluetooth",
        "tray.volume",
        "tray.night-light",
        "tray.battery",
        "taskbar.missed",
    ];
    let hidden = signs.into_iter().chain(["app.signal", "app.nextcloud"]);
    desk.hear(News::TrayIcons(
        hidden.map(|key| (key.into(), Place::Hidden)).collect(),
    ));
    for id in signs
        .into_iter()
        .chain(["tray.item.signal", "tray.item.nextcloud", "tray.arrow"])
    {
        assert!(!desk.app.has(id), "{id}");
    }
    assert!(desk.app.has("taskbar.clock"));
    desk.save("tray-clock-only");
    desk.hear(News::Key(Key::Missed));
    assert!(desk.app.has("taskbar.missed.5"));
    desk.app.press("Escape");
    desk.app.click("taskbar.clock");
    assert!(desk.app.has("taskbar.today"));
    desk.app.press("Escape");
    desk.hear(News::TrayIcons(Default::default()));
    for id in signs
        .into_iter()
        .chain(["tray.item.signal", "tray.item.nextcloud"])
    {
        assert!(desk.app.has(id), "{id}");
    }
    assert_eq!(desk.app.node("taskbar.missed").value.as_deref(), Some("2"));
}

#[test]
fn menus_and_panels_behind_the_arrow_stay_on_the_same_display() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    let second = "taskbar@Dell 1";
    let moved = ["tray.awake", "tray.wifi", "tray.volume"];
    desk.hear(News::TrayIcons(
        moved.map(|id| (id.into(), Place::Arrow)).into(),
    ));
    for bar in ["taskbar", second] {
        desk.app.activate_window(bar);
        assert!(desk.app.has("tray.arrow"));
        for id in moved {
            assert!(!desk.app.has(id));
        }
    }
    desk.app.click("tray.arrow");
    assert_eq!(
        desk.app.parent_of("tray.arrow.menu").as_deref(),
        Some(second)
    );
    assert_eq!(focused(&desk.app.tree()), ["tray.awake"]);
    desk.save("tray-arrow");
    desk.app.press("Right");
    assert_eq!(focused(&desk.app.tree()), ["tray.wifi"]);
    desk.app.press("Return");
    assert!(!desk.app.open_menu().is_empty());
    desk.app.press("Escape");
    assert!(desk.app.has("tray.awake"));
    desk.app.press("Tab");
    assert_eq!(focused(&desk.app.tree()), ["tray.volume"]);
    desk.app.press("Return");
    assert_eq!(
        desk.app.parent_of("tray.volume.menu").as_deref(),
        Some(second)
    );
    assert!(desk.app.has("tray.volume.level"));
    desk.app.press("Escape");
    desk.app.activate_window(second);
    desk.app.click("tray.arrow");
    desk.app.click("tray.awake");
    assert!(!desk.app.open_menu().is_empty());
    desk.app.press("Escape");
    desk.app.press("Escape");
    assert_eq!(desk.app.windows().len(), 2);
}

#[test]
fn tray_apps_behind_the_arrow_keep_their_menus_clicks_and_wheel() {
    let mut desk = laptop();
    desk.hear(News::TrayIcons(
        [
            ("app.signal".into(), Place::Arrow),
            ("app.nextcloud".into(), Place::Hidden),
        ]
        .into(),
    ));
    let id = "tray.item.signal";
    assert!(!desk.app.has(id));
    desk.app.click("tray.arrow");
    assert!(!desk.app.has("tray.item.nextcloud"));
    desk.app.scroll(id, 60.0);
    desk.app.right_click(id);
    assert_eq!(
        desk.orders(),
        [
            Order::Item(":1.5/a".into(), ItemUse::Scroll(60)),
            Order::Item(":1.5/a".into(), ItemUse::MenuOpens),
        ]
    );
    desk.app.click("tray.entry.7");
    assert_eq!(
        desk.orders(),
        [Order::Item(":1.5/a".into(), ItemUse::Choose(7))]
    );
    assert_eq!(desk.app.windows().len(), 1);
    desk.app.click("tray.arrow");
    desk.app.click_with(id, MouseButton::Middle, Mods::NONE);
    assert_eq!(
        desk.orders(),
        [Order::Item(":1.5/a".into(), ItemUse::Secondary)]
    );
    desk.app.click("tray.arrow");
    desk.app.click(id);
    assert_eq!(
        desk.orders(),
        [Order::Item(
            ":1.5/a".into(),
            ItemUse::Activate("a-token".into())
        )]
    );
    desk.app.click("tray.arrow");
    desk.app.close("tray.arrow.menu");
    desk.app.click("tray.arrow");
    assert_eq!(desk.app.windows().len(), 1, "the release cannot reopen it");
    desk.app.click("tray.arrow");
    desk.hear(News::Items(Vec::new()));
    assert_eq!(desk.app.windows().len(), 1);
    assert!(!desk.app.has("tray.arrow"));
}

#[test]
fn the_arrow_follows_live_counts_and_only_signs_in_use() {
    let mut desk = Desk::new();
    desk.hear(News::TrayIcons(
        [
            ("tray.builds".into(), Place::Arrow),
            ("app.telegramdesktop".into(), Place::Arrow),
        ]
        .into(),
    ));
    assert!(!desk.app.has("tray.arrow"));
    desk.hear(News::Builds(Some(builds(0))));
    desk.app.click("tray.arrow");
    let idle = desk.app.node("tray.builds").bounds;
    let mut telegram = item(":1.5/a", "telegramdesktop", [0; 4], false);
    telegram.hint = "Telegram Desktop (153)".into();
    let id = "tray.item.telegramdesktop";
    desk.hear(News::Items(vec![telegram]));
    desk.hear(News::Builds(Some(builds(153))));
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        desk.app.set_scale(scale);
        let busy = desk.app.node("tray.builds").bounds;
        assert!(busy.width > idle.width);
        let app = desk.app.node(id).bounds;
        assert_eq!(busy.width, app.width);
        assert!(app.x + app.width <= busy.x, "{scale} {app:?} {busy:?}");
        assert!(busy.x + busy.width <= f64::from(desk.app.size_of("tray.arrow.menu").0));
    }
    desk.save("tray-arrow-counts");
    desk.hear(News::Builds(None));
    assert!(desk.app.has(id));
    let mut passive = item(":1.5/a", "telegramdesktop", [0; 4], false);
    passive.status = ItemStatus::Passive;
    desk.hear(News::Items(vec![passive]));
    assert!(!desk.app.has("tray.arrow"));
    assert!(desk.app.has("taskbar.clock"));
}

#[test]
fn many_icons_wrap_behind_the_arrow_and_the_last_has_its_menu() {
    let mut desk = Desk::new();
    let mut icons = Vec::new();
    let mut places = std::collections::BTreeMap::new();
    for index in 0..40 {
        let id = format!("test{index}");
        let mut app = item(&format!(":1.{index}/a"), &id, [40, 90, 200, 255], true);
        app.menu = (1..=32)
            .map(|id| ItemEntry {
                id,
                enabled: true,
                text: format!("Entry {id}"),
                ..ItemEntry::default()
            })
            .collect();
        places.insert(app.preference.clone(), Place::Arrow);
        icons.push(app);
    }
    desk.hear(News::Items(icons));
    desk.hear(News::TrayIcons(places));
    desk.app.click("tray.arrow");
    let first = desk.app.node("tray.item.test0").bounds;
    let last = desk.app.node("tray.item.test39").bounds;
    let (width, height) = desk.app.size_of("tray.arrow.menu");
    assert!(last.y >= first.y + first.height);
    assert!(last.x + last.width <= f64::from(width));
    assert!(last.y + last.height <= f64::from(height));
    desk.app.click("tray.item.test39");
    assert_eq!(desk.app.open_menu().len(), 32);
    desk.app.click("tray.entry.32");
    assert_eq!(
        desk.orders(),
        [
            Order::Item(":1.39/a".into(), ItemUse::MenuOpens),
            Order::Item(":1.39/a".into(), ItemUse::Choose(32)),
        ]
    );
}

#[test]
fn icons_of_other_apps_are_used_and_show_their_menu() {
    let mut desk = laptop();
    desk.app.click("tray.item.signal");
    assert_eq!(
        desk.orders(),
        [Order::Item(
            ":1.5/a".into(),
            ItemUse::Activate("a-token".into())
        )]
    );
    desk.app.right_click("tray.item.signal");
    assert_eq!(
        desk.orders(),
        [Order::Item(":1.5/a".into(), ItemUse::MenuOpens)]
    );
    desk.app.click("tray.entry.7");
    assert_eq!(
        desk.orders(),
        [Order::Item(":1.5/a".into(), ItemUse::Choose(7))]
    );
    desk.app.click("tray.item.nextcloud");
    assert_eq!(
        desk.orders(),
        [Order::Item(":1.6/a".into(), ItemUse::MenuOpens)],
        "this one has nothing but its menu"
    );
    assert_eq!(desk.app.open_menu().len(), 1);
    // It quits meanwhile.
    desk.hear(News::Items(vec![]));
    assert!(desk.app.open_menu().is_empty());
    desk.app.scroll("tray.volume", 60.0);
}

#[test]
fn the_menu_opens_apps_and_ends_the_session() {
    let mut desk = Desk::new();
    desk.hear(News::Recent(vec![Recent {
        path: "/home/ana/Projects/film/script.txt".into(),
        name: "script.txt".into(),
        icon: "text",
    }]));
    desk.hear(News::Version("1.0".into()));
    desk.app.click("taskbar.start");
    assert_eq!(desk.orders(), [Order::ReadApps]);
    desk.save("menu");
    let names: Vec<String> = desk
        .app
        .open_menu()
        .into_iter()
        .map(|item| item.text)
        .filter(|text| !text.is_empty())
        .collect();
    assert_eq!(
        names,
        [
            "Doma OS",
            "Software",
            "Doma Update",
            "Programs",
            "Documents",
            "Control Panel",
            "Search",
            "System Properties",
            "Lock",
            "Shut down…",
        ]
    );
    desk.app.click("menu.apps");
    desk.save("menu-apps");
    desk.app.click("menu.firefox");
    assert_eq!(desk.orders(), [opens("firefox")]);
    desk.app.click("taskbar.start");
    desk.orders();
    desk.app.click("menu.recent");
    desk.app.click("menu.recent.1");
    let script = "/home/ana/Projects/film/script.txt".to_owned();
    assert_eq!(
        desk.orders(),
        [Order::Open {
            app: "explorer".into(),
            files: vec![script]
        }]
    );

    desk.app.click("taskbar.start");
    desk.orders();
    desk.app.click("menu.shut-down");
    assert_eq!(desk.sent.borrow()[0].order, Order::AtRisk);
    assert_eq!(desk.app.active_window(), "leaving");
    desk.answer(Ok(Reply::AtRisk(vec![
        "~/Renders".into(),
        "~/Scratch".into(),
    ])));
    desk.save("leaving");
    assert_eq!(
        desk.app.node("alert.text").name,
        "These will be gone after the next restart:"
    );
    desk.app.press("Return");
    assert!(desk.orders().is_empty(), "Return means Cancel here");
    assert_eq!(desk.app.windows().len(), 1);

    desk.app.click("taskbar.start");
    desk.orders();
    desk.app.click("menu.shut-down");
    desk.answer(Ok(Reply::AtRisk(vec![])));
    desk.app.click("alert.how");
    desk.app.click("alert.restart");
    desk.save("leaving-nothing");
    desk.app.press("Return");
    let leave = |anyway| Order::Leave {
        how: How::Restart,
        anyway,
    };
    assert_eq!(desk.sent.borrow()[0].order, leave(false));
    desk.answer(Err(Refusal {
        busy: true,
        text: "Blender asks to wait: rendering.".into(),
    }));
    desk.save("busy");
    desk.app.click("alert.restart");
    assert_eq!(desk.orders(), [leave(true)]);
    // Until the session ends, it says what goes on, and there is nothing more to choose.
    assert_eq!(desk.app.node("alert.question").name, "Restarting");
    desk.save("going");
}

#[test]
fn a_right_click_on_an_app_leads_to_a_folder_for_it() {
    let mut desk = Desk::new();
    desk.app.click("taskbar.start");
    desk.app.click("menu.apps");
    desk.app.right_click("menu.blender");
    desk.app.click("menu.blender.move");
    desk.save("menu-move");
    desk.app.click("menu.blender.new-folder");
    desk.orders();
    assert_eq!(desk.app.active_window(), "folder");
    assert!(desk.app.node("folder.ok").disabled);
    desk.app.type_text("Work");
    desk.save("menu-new-folder");
    desk.app.click("folder.in");
    desk.app.click("folder.in.2");
    desk.app.press("Return");
    let place = doma_profile::Change::Set {
        key: "start-menu.blender".into(),
        value: "System apps/Work".into(),
        computers: doma_profile::Computers::All,
    };
    assert_eq!(desk.orders(), [Order::Apply(vec![place])]);
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn super_opens_the_menu_and_a_letter_there_opens_search() {
    let mut desk = Desk::new();
    desk.says(ToProgram::Super);
    assert!(!desk.app.open_menu().is_empty());
    desk.orders();
    desk.app.press("f");
    assert!(desk.app.open_menu().is_empty());
    assert_eq!(
        desk.orders(),
        [Order::Open {
            app: "search".into(),
            files: vec!["doma:search/f".into()]
        }]
    );
}

#[test]
fn search_gets_the_display_of_the_start_menu() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    desk.says(ToProgram::Super);
    desk.orders();
    desk.app.press("f");
    let search = |files: &[&str]| Order::Open {
        app: "search".into(),
        files: files.iter().map(|file| (*file).into()).collect(),
    };
    assert_eq!(
        desk.orders(),
        [search(&["doma:search/f", "doma:search-on/eDP-1"])]
    );

    desk.app.activate_window("taskbar@Dell 1");
    desk.app.click("taskbar.start");
    desk.orders();
    desk.app.click("menu.search");
    assert_eq!(desk.orders(), [search(&["doma:search-on/Dell%201"])]);
}

#[test]
fn a_button_shows_and_minimizes_its_window() {
    let mut desk = Desk::new();
    desk.app.told_desktop.clear();
    desk.app.click("taskbar.window.1");
    desk.app.click("taskbar.window.3");
    desk.app.right_click("taskbar.window.0");
    desk.app.click("taskbar.show-desktop");
    let does = |id, action| ToCompositor::Window { id, action };
    assert_eq!(
        desk.app.told_desktop,
        [
            does(2, WindowAction::Activate),
            does(4, WindowAction::Minimize),
            ToCompositor::WindowMenu {
                id: 1,
                pinned: Some(true),
                properties: true,
                explorer: true,
            },
            ToCompositor::ToggleDesktop,
        ]
    );
    assert!(desk.orders().is_empty(), "nobody else is asked");
    desk.app.click("taskbar.quick.firefox");
    assert_eq!(desk.orders(), [opens("firefox")]);

    let mut hidden = windows()[1].clone();
    hidden.minimized = true;
    desk.says(ToProgram::WindowChanged { window: hidden });
    let value = |desk: &Desk, id: &str| desk.app.node(id).value.unwrap();
    assert_eq!(value(&desk, "taskbar.window.1"), "hidden");
    desk.says(ToProgram::WindowClosed { id: 1 });
    assert_eq!(desk.app.node("taskbar.window.0").name, "Terminal");
}

#[test]
fn a_window_that_calls_blinks_for_a_while() {
    let mut desk = Desk::new();
    desk.hear(News::Status(Box::default()));
    let mut asks = windows()[2].clone();
    asks.attention = true;
    let before = desk.app.counts().frames;
    desk.says(ToProgram::WindowChanged {
        window: asks.clone(),
    });
    desk.save("calls");
    let node = desk.app.node("taskbar.window.2");
    assert_eq!(node.value.as_deref(), Some("needs-attention"));
    desk.app.pass(Duration::from_secs(60));
    let after = desk.app.counts().frames;
    assert_eq!(after - before, 7, "it stays dark after six changes");
    desk.app.pass(Duration::from_secs(60));
    assert_eq!(desk.app.counts().frames, after, "and nothing wakes up");
    asks.attention = false;
    desk.says(ToProgram::WindowChanged { window: asks });
    assert_eq!(desk.app.counts().frames, after + 1);
}

#[test]
fn many_windows_get_narrower_buttons_and_then_a_menu() {
    let mut desk = Desk::new();
    let many = |count: u64| ToProgram::Windows {
        list: (0..count)
            .map(|n| {
                let title = format!("A window with quite a long title, number {n}");
                window(n + 1, "firefox", &title, (0.0, 0.0, 100.0, 100.0))
            })
            .collect(),
    };
    desk.says(many(12));
    desk.save("many");
    let wide = |desk: &Desk, n: u32| {
        let bounds = desk.app.node(&format!("taskbar.window.{n}")).bounds;
        (bounds.width, bounds.x + bounds.width)
    };
    let tray = desk.app.node("taskbar.changes").bounds.x;
    assert!(wide(&desk, 11).1 <= tray - 5.0);
    // Leave 5 pixels inside the tray and a 3-pixel gap after each button.
    let start = desk.app.node("taskbar.window.0").bounds.x;
    let expected = (tray - 5.0 - start) / 12.0 - 3.0;
    for n in 0..12 {
        let width = wide(&desk, n).0;
        assert!((width - expected).abs() < 1.0, "{n}: {width} vs {expected}");
    }

    desk.says(many(60));
    desk.save("too-many");
    let shown = (0..60).take_while(|n| desk.app.has(&format!("taskbar.window.{n}")));
    let shown = shown.count();
    assert!((20..60).contains(&shown), "{shown}");
    let more = format!("taskbar.more.{shown}");
    assert!(desk.app.node(&more).bounds.x + 34.0 <= tray - 5.0);
    desk.app.click(&more);
    desk.app.click("taskbar.window.59");
    let told = desk.app.told_desktop.last();
    assert!(
        matches!(told, Some(ToCompositor::Window { id: 60, .. })),
        "{told:?}"
    );
}

#[test]
fn the_volume_follows_the_hand() {
    let mut desk = Desk::new();
    desk.app.click("tray.volume");
    desk.save("volume");
    assert_eq!(
        desk.app.node("tray.volume.level").value.as_deref(),
        Some("62")
    );
    desk.app.point_at("tray.volume.level", 0.3, 0.5);
    desk.app.press_button(MouseButton::Left);
    desk.app.point_at("tray.volume.level", 0.5, 0.5);
    desk.app.release_button(MouseButton::Left);
    assert_eq!(
        desk.app.node("tray.volume.level").value.as_deref(),
        Some("50")
    );
    assert_eq!(
        desk.orders(),
        [Order::System(Wish::Volume(30))],
        "one at a time"
    );
    desk.app.press("Up");
    assert_eq!(
        desk.app.node("tray.volume.level").value.as_deref(),
        Some("55")
    );
    desk.app.click("tray.volume.output.Built-in sound");
    assert_eq!(
        desk.orders(),
        [Order::System(Wish::Output("Built-in sound".into()))]
    );
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn a_desktop_can_turn_on_night_light_without_a_brightness_slider() {
    let mut desk = Desk::new();
    desk.hear(News::Night(Night::Off));
    desk.orders();
    desk.app.click("tray.night-light");
    assert!(!desk.app.has("tray.brightness.level"));
    desk.app.click("tray.night-light.warmer");
    assert!(matches!(desk.orders().as_slice(), [Order::Apply(_)]));
    assert_eq!(
        desk.app.node("tray.night-light").value.as_deref(),
        Some("Warmer")
    );
}

#[test]
fn the_brightness_follows_the_hand_and_the_wheel() {
    let mut desk = laptop();
    desk.hear(News::Night(Night::Off));
    desk.hear(News::Brightness(Some(80)));
    for _ in 0..14 {
        desk.app.scroll("tray.night-light", 4.0);
    }
    assert_eq!(desk.orders(), [], "two fingers aren't a whole notch yet");
    desk.app.scroll("tray.night-light", 4.0);
    assert_eq!(desk.orders(), [Order::System(Wish::Brightness(75))]);
    desk.app.click("tray.night-light");
    desk.save("brightness");
    let level = "tray.brightness.level";
    assert_eq!(focused(&desk.app.tree()), [level]);
    assert_eq!(desk.app.node(level).value.as_deref(), Some("75"));
    desk.app.point_at(level, 0.5, 0.5);
    desk.app.press_button(MouseButton::Left);
    desk.app.point_at(level, 0.0, 0.5);
    desk.app.release_button(MouseButton::Left);
    assert_eq!(
        desk.app.node(level).value.as_deref(),
        Some("5"),
        "never so dark that nobody finds the way back"
    );
    desk.app.click("tray.night-light.warm");
    assert_eq!(desk.app.windows().len(), 1);
    let node = desk.app.node("tray.night-light");
    assert_eq!(node.value.as_deref(), Some("5%, night light warm"));
}

#[test]
fn a_click_on_the_letters_opens_the_layouts() {
    let mut desk = laptop();
    assert!(!desk.app.has("tray.layout"));
    let names = ["English (US)", "German", "Greek"].map(str::to_owned);
    desk.hear(News::Layouts(names.into(), 0));
    desk.app.click("tray.layout");
    desk.save("layouts");
    desk.app.click("tray.layout.2");
    let told = desk.app.told_desktop.last();
    assert_eq!(told, Some(&ToCompositor::SetLayout { layout: 1 }));
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn the_slider_of_a_key_has_the_sign_that_is_in_the_tray() {
    // The left end of what a key shows, where the sign is.
    let sign = |percent: u8, brightness: bool| {
        let mut desk = laptop();
        desk.hear(News::Night(Night::Off));
        desk.hear(News::Brightness(Some(percent)));
        desk.hear(News::Sound(Some(Sound {
            volume: percent,
            ..Sound::default()
        })));
        let key = if brightness {
            Key::Darker
        } else {
            Key::Quieter
        };
        desk.hear(News::Key(key));
        let picture = desk.app.picture();
        let left = |row: &[[u8; 4]]| row[..30].to_vec();
        let rows = picture.pixels.chunks(picture.width as usize);
        rows.map(left).collect::<Vec<_>>()
    };
    for brightness in [true, false] {
        let [low, half, high] = [30, 60, 100].map(|percent| sign(percent, brightness));
        assert!(low != half && half != high && low != high);
        assert!(high == sign(90, brightness), "only the sign is compared");
    }
}

#[test]
fn a_key_shows_the_slider_that_it_moves_for_a_moment() {
    let mut desk = laptop();
    desk.hear(News::Night(Night::Off));
    desk.hear(News::Brightness(Some(80)));
    let volume = "tray.volume.level";
    desk.hear(News::Key(Key::Louder));
    desk.save("key-volume");
    assert_eq!(desk.app.windows().len(), 2);
    assert_eq!(desk.app.node(volume).value.as_deref(), Some("67"));
    assert!(!desk.app.has("tray.volume.output.Studio speaker"));

    // Each press counts anew, and the other key takes its place.
    desk.app.pass(Duration::from_millis(1000));
    desk.hear(News::Key(Key::Louder));
    desk.app.pass(Duration::from_millis(1000));
    assert_eq!(desk.app.node(volume).value.as_deref(), Some("72"));
    desk.hear(News::Key(Key::Darker));
    desk.save("key-brightness");
    assert!(!desk.app.has(volume));
    let node = desk.app.node("tray.brightness.level");
    assert_eq!(node.value.as_deref(), Some("70"));
    desk.app.pass(Duration::from_millis(1600));
    assert_eq!(desk.app.windows().len(), 1);

    // The menu has the same slider, and stays the only one.
    desk.on_the_bar();
    desk.app.click("tray.volume");
    desk.hear(News::Key(Key::Quieter));
    assert_eq!(desk.app.windows().len(), 2);
    assert_eq!(desk.app.node(volume).value.as_deref(), Some("67"));
    desk.app.press("Escape");
    assert_eq!(desk.app.windows().len(), 1);

    // There is nothing to show on a computer without sound.
    desk.hear(News::Sound(None));
    desk.hear(News::Key(Key::Louder));
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn a_key_says_what_it_has_turned_on_or_off() {
    let mut desk = laptop();
    let radio = |on: bool| {
        let wifi = Some(Wifi {
            on,
            networks: Vec::new(),
        });
        News::Network(Some(Network {
            wifi,
            ..Network::default()
        }))
    };
    let bluetooth = |on: bool| {
        News::Bluetooth(Some(Bluetooth {
            on,
            devices: Vec::new(),
        }))
    };
    let words = |desk: &Desk| {
        let there = desk.app.has("tray.level");
        there.then(|| desk.app.node("tray.level").name)
    };
    desk.hear(radio(true));
    desk.hear(bluetooth(true));
    assert_eq!(words(&desk), None);

    // The key comes first and the radio follows. The window waits for it, so that it never says what isn't so any more.
    desk.hear(News::Key(Key::Wifi));
    assert_eq!(words(&desk), None);
    desk.hear(radio(false));
    assert_eq!(words(&desk).as_deref(), Some("Wi-Fi off"));
    desk.save("key-wifi-off");
    // The kernel is the only one that turns it.
    assert_eq!(desk.orders(), []);
    desk.app.pass(Duration::from_millis(1600));
    assert_eq!(words(&desk), None);

    // A switch on the computer holds it off, so nothing changes. That is worth saying as well.
    desk.hear(News::Key(Key::Wifi));
    desk.app.pass(Duration::from_millis(900));
    assert_eq!(words(&desk).as_deref(), Some("Wi-Fi off"));

    desk.hear(News::Key(Key::Radios));
    desk.hear(radio(true));
    assert_eq!(words(&desk).as_deref(), Some("Wi-Fi and Bluetooth on"));
    desk.save("key-radios-on");
    desk.hear(bluetooth(false));
    assert_eq!(words(&desk).as_deref(), Some("Wi-Fi on, Bluetooth off"));
    desk.save("key-radios-one");
    desk.hear(News::Key(Key::Bluetooth));
    desk.hear(bluetooth(true));
    assert_eq!(words(&desk).as_deref(), Some("Bluetooth on"));
    desk.save("key-bluetooth-on");
    // Whatever else changes it isn't the key's work.
    desk.app.pass(Duration::from_millis(1600));
    desk.hear(radio(false));
    assert_eq!(words(&desk), None);

    // Without a microphone, its key says nothing.
    desk.hear(News::Key(Key::Microphone));
    assert_eq!(words(&desk), None);
    desk.hear(News::Microphone(Some(true)));
    desk.hear(News::Key(Key::Microphone));
    assert_eq!(words(&desk).as_deref(), Some("Microphone off"));
    desk.save("key-microphone-off");
    assert_eq!(desk.orders(), [Order::System(Wish::Microphone(false))]);
    desk.hear(News::Key(Key::Microphone));
    assert_eq!(words(&desk).as_deref(), Some("Microphone on"));
    desk.save("key-microphone-on");
    assert_eq!(desk.orders(), [Order::System(Wish::Microphone(true))]);

    desk.hear(News::Key(Key::Touchpad(false)));
    assert_eq!(words(&desk).as_deref(), Some("Touchpad off"));
    desk.save("key-touchpad-off");
    desk.hear(News::Key(Key::Touchpad(true)));
    assert_eq!(words(&desk).as_deref(), Some("Touchpad on"));
    desk.save("key-touchpad-on");
}

#[test]
fn the_light_of_the_keyboard_shows_whoever_changes_it() {
    let mut desk = laptop();
    let level = "tray.keyboard-light.level";
    let light = |level| News::KeyboardLight(Some(Light { level, most: 2 }));
    // How it is at the start is no news.
    desk.hear(light(1));
    assert!(!desk.app.has(level));
    // A ThinkPad does it by itself and tells no key.
    desk.hear(light(2));
    assert_eq!(desk.app.node(level).value.as_deref(), Some("100"));
    desk.save("key-light-bright");
    desk.hear(light(0));
    assert_eq!(desk.app.node(level).value.as_deref(), Some("0"));
    desk.save("key-light-off");
    desk.app.pass(Duration::from_millis(1600));
    assert!(!desk.app.has(level));
    // Others only send a key.
    for (key, wish, shown) in [
        (Key::LightNext, 1, "50"),
        (Key::LightUp, 2, "100"),
        (Key::LightNext, 0, "0"),
        (Key::LightDown, 0, "0"),
    ] {
        desk.hear(News::Key(key));
        let order = desk.sent.borrow().last().map(|sent| sent.order.clone());
        assert_eq!(order, Some(Order::System(Wish::Light(wish))));
        assert_eq!(desk.app.node(level).value.as_deref(), Some(shown));
        desk.answer(Ok(Reply::Done));
        desk.hear(light(wish));
    }
}

#[test]
fn notification_center_key_works_when_empty_and_a_menu_hides_no_slider() {
    let mut desk = laptop();
    desk.hear(News::Brightness(Some(80)));
    desk.app.click("tray.wifi");
    desk.hear(News::Key(Key::Darker));
    assert!(desk.app.has("tray.brightness.level"));
    desk.app.press("Escape");
    desk.hear(News::Missed(Vec::new()));
    desk.app.pass(Duration::from_millis(1600));
    desk.hear(News::Key(Key::Missed));
    assert!(desk.app.has("taskbar.missed.empty"));
}

#[test]
fn a_click_on_the_clock_opens_the_month_and_another_one_closes_it() {
    let mut desk = Desk::new();
    desk.app.click("taskbar.clock");
    desk.save("clock");
    assert_eq!(
        desk.app.node("taskbar.date").name,
        "Thursday, 24 December 2026"
    );
    assert_eq!(desk.app.node("taskbar.today").name, "24");
    desk.on_the_bar();
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.windows().len(), 1);
    // The compositor closes it at the press. The release must not open it again.
    desk.app.pass(Duration::from_secs(1));
    desk.app.click("taskbar.clock");
    desk.app.close("taskbar.clock.menu");
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.windows().len(), 1);
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.windows().len(), 2);
    desk.app.press("Escape");
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn browsing_the_calendar_crosses_new_year_and_only_changes_the_month_in_view() {
    let mut desk = Desk::new();
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.node("taskbar.month").name, "December 2026");
    desk.app.click("taskbar.clock.next");
    assert_eq!(desk.app.node("taskbar.month").name, "January 2027");
    assert!(!desk.app.has("taskbar.today"));
    assert_eq!(
        desk.app.node("taskbar.date").name,
        "Thursday, 24 December 2026"
    );
    desk.save("clock-next");
    desk.app.click("taskbar.clock.previous");
    assert_eq!(desk.app.node("taskbar.month").name, "December 2026");
    assert_eq!(desk.app.node("taskbar.today").name, "24");

    desk.app.click("taskbar.clock.previous");
    assert_eq!(desk.app.node("taskbar.month").name, "November 2026");
    desk.app.click("taskbar.date");
    assert_eq!(desk.app.node("taskbar.month").name, "December 2026");
    assert_eq!(desk.app.node("taskbar.today").name, "24");

    desk.app.click("taskbar.clock.next");
    desk.app.press("Escape");
    assert_eq!(desk.app.node("taskbar.clock").name, "14:05");
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.node("taskbar.month").name, "December 2026");
    assert_eq!(desk.app.node("taskbar.today").name, "24");
    assert!(desk.orders().is_empty());
}

#[test]
fn the_other_mouse_button_on_the_clock_leads_to_date_and_time() {
    let mut desk = Desk::new();
    let settings = || Order::Open {
        app: "settings".into(),
        files: vec!["doma:settings/time".into()],
    };
    desk.app.right_click("taskbar.clock");
    desk.save("clock-menu");
    assert_eq!(desk.app.open_menu().len(), 1);
    desk.app.press("Escape");
    assert!(desk.app.open_menu().is_empty());
    assert_eq!(desk.orders(), []);
    desk.app.right_click("taskbar.clock");
    desk.app.click("taskbar.clock.adjust");
    assert_eq!(desk.orders(), [settings()]);
    assert!(desk.app.open_menu().is_empty());

    // It takes the place of the month, and a click still opens that one.
    desk.on_the_bar();
    desk.app.click("taskbar.clock");
    assert!(desk.app.has("taskbar.today"));
    desk.on_the_bar();
    desk.app.right_click("taskbar.clock");
    assert!(!desk.app.has("taskbar.today"));
    assert_eq!(desk.app.open_menu().len(), 1);
    desk.app.press("Escape");
    desk.on_the_bar();
    desk.app.click("taskbar.clock");
    desk.app.click("taskbar.clock.adjust");
    assert_eq!(desk.orders(), [settings()]);
    assert_eq!(desk.app.windows().len(), 1);

    // With the keyboard, from the last control of the bar on.
    for keys in ["Menu", "Shift+F10"] {
        desk.hear(News::Called);
        desk.app.press("Shift+Tab");
        assert_eq!(focused(&desk.app.tree()), ["taskbar.clock"]);
        desk.app.press(keys);
        assert_eq!(desk.app.open_menu().len(), 1, "{keys}");
        desk.app.press("Return");
        assert_eq!(desk.orders(), [settings()], "{keys}");
    }
}

#[test]
fn a_menu_takes_the_place_of_a_popup() {
    let mut desk = Desk::new();
    desk.app.click("taskbar.clock");
    assert_eq!(desk.app.windows().len(), 2);
    desk.on_the_bar();
    desk.app.click("tray.wifi");
    assert_eq!(desk.app.windows().len(), 1);
    assert!(!desk.app.open_menu().is_empty());
}

#[test]
fn its_own_question_has_no_button() {
    let mut desk = Desk::empty();
    let own = window(1, "taskbar", "Restart", (0.0, 0.0, 400.0, 150.0));
    desk.says(ToProgram::Windows { list: vec![own] });
    assert!(!desk.app.has("taskbar.window.0"));
}

#[test]
fn tray_menus_open_above_their_signs() {
    let mut desk = Desk::new();
    for (id, name) in [
        ("tray.wifi", "wifi"),
        ("tray.bluetooth", "bluetooth"),
        ("tray.night-light", "night-light"),
    ] {
        desk.app.click(id);
        desk.save(name);
        desk.app.press("Escape");
        assert!(desk.app.open_menu().is_empty());
    }
    desk.orders();
    desk.app.click("tray.wifi");
    desk.orders();
    desk.app.click("tray.wifi.on");
    assert_eq!(desk.orders(), [Order::System(Wish::Wifi(false))]);
    desk.save("wifi-off");
    assert_eq!(desk.app.node("tray.wifi").value.as_deref(), Some("Off"));
}

/// The networks in the open menu from top to bottom, and where each of them is on the display.
fn networks(desk: &Desk) -> Vec<(String, f64)> {
    let lines = desk.app.open_menu().into_iter().map(|item| item.id);
    let lines = lines.filter(|id| id.starts_with("tray.wifi.network."));
    lines
        .map(|id| {
            let place = desk.app.node(&id).bounds.y;
            (id["tray.wifi.network.".len()..].to_owned(), place)
        })
        .collect()
}

#[test]
fn the_menu_with_the_networks_holds_still_until_it_closes() {
    let mut desk = Desk::new();
    let news = |networks: &[(&str, Use, bool, u8)]| {
        let networks = networks
            .iter()
            .map(|(name, used, secured, waves)| Wireless {
                id: (*name).into(),
                name: (*name).into(),
                used: *used,
                ready: true,
                secured: *secured,
                gone: false,
                waves: *waves,
            });
        News::Network(Some(Network {
            wifi: Some(Wifi {
                on: true,
                networks: networks.collect(),
            }),
            ..Network::default()
        }))
    };
    desk.app.click("tray.wifi");
    desk.save("wifi-before");
    let names =
        |desk: &Desk| -> Vec<String> { networks(desk).into_iter().map(|(name, _)| name).collect() };
    assert_eq!(names(&desk), ["Atelier", "Atelier Guests", "Harbor Cafe"]);
    let line = desk.app.node("tray.wifi.network.Harbor Cafe");
    assert_eq!(line.value.as_deref(), Some("Strong, open"));

    desk.hear(news(&[
        ("Atelier", Use::Yes, true, 3),
        ("Harbor Cafe", Use::No, false, 3),
        ("Phone", Use::No, true, 2),
        ("Lindqvist", Use::No, true, 0),
    ]));
    desk.save("wifi-later");
    assert_eq!(
        names(&desk),
        [
            "Atelier",
            "Phone",
            "Lindqvist",
            "Atelier Guests",
            "Harbor Cafe"
        ]
    );
    assert!(desk.app.node("tray.wifi.network.Atelier Guests").disabled);
    // They stand as close to the end of the menu as before, and that end stands on the taskbar.
    let last = |desk: &Desk| desk.app.node("tray.wifi.settings").bounds.y;
    let from_end = last(&desk) - networks(&desk)[4].1;
    assert_eq!(from_end, 19.0 + 9.0);

    desk.app.press("Escape");
    desk.on_the_bar();
    desk.app.click("tray.wifi");
    let best = ["Atelier", "Harbor Cafe", "Phone", "Lindqvist"];
    assert_eq!(names(&desk), best);
    // Choosing one closes the menu, too.
    desk.orders();
    desk.app.click("tray.wifi.network.Phone");
    assert_eq!(desk.orders(), [Order::System(Wish::Join("Phone".into()))]);
    desk.on_the_bar();
    desk.app.click("tray.wifi");
    assert_eq!(names(&desk)[0], "Phone");
}

#[test]
fn everything_can_be_reached_with_the_keyboard() {
    let mut desk = Desk::new();
    desk.app.press("Tab");
    desk.save("keyboard");
    desk.app.press("Return");
    assert!(
        !desk.app.open_menu().is_empty(),
        "the first one is the menu"
    );
    desk.app.press("Escape");
    let mut reached = Vec::new();
    for _ in 0..16 {
        desk.app.press("Tab");
        reached.extend(focused(&desk.app.tree()));
    }
    for id in [
        "taskbar.quick.explorer",
        "taskbar.window.3",
        "taskbar.changes",
        "tray.wifi",
        "tray.volume",
        "taskbar.clock",
    ] {
        assert!(
            reached.iter().any(|other| other == id),
            "{id} isn't among {reached:?}"
        );
    }
}

fn focused(node: &doma_screens::protocol::Node) -> Vec<String> {
    let mut found: Vec<String> = node.children.iter().flat_map(focused).collect();
    if node.focused && !node.id.is_empty() {
        found.push(node.id.clone());
    }
    found
}

#[test]
fn only_what_changed_is_drawn() {
    let mut desk = laptop();
    desk.app.pass(Duration::from_secs(60));
    let before = desk.app.counts();
    desk.app.pass(Duration::from_secs(3600));
    let rest = desk.app.counts();
    assert_eq!(rest.frames, before.frames, "nothing is drawn at rest");

    desk.hear(News::Time(
        "2026-12-24T14:06:00+01:00[Europe/Berlin]".parse().unwrap(),
    ));
    let after = desk.app.counts();
    assert_eq!(after.frames, rest.frames + 1);
    let pixels = after.damaged_pixels - rest.damaged_pixels;
    assert!(pixels < 60 * 20, "{pixels} pixels for the clock");
    // The same news again is no news.
    desk.hear(News::Time(
        "2026-12-24T14:06:00+01:00[Europe/Berlin]".parse().unwrap(),
    ));
    desk.hear(News::Battery(Some(Battery {
        percent: 82,
        minutes: Some(190),
        ..Battery::default()
    })));
    assert_eq!(desk.app.counts().frames, after.frames);
    assert!(desk.app.repaint("taskbar").1 <= 2, "nothing was forgotten");
}

#[test]
fn after_a_restart_the_icons_of_other_apps_are_looked_for() {
    let mut desk = laptop();
    assert!(desk.before.borrow().is_empty());
    desk.app.restart();
    assert_eq!(*desk.before.borrow(), [":1.5/a", ":1.6/a"]);
    desk.app
        .restart_with(serde_json::json!({"app": {"items": 7, "more": true}}));
    assert!(
        desk.before.borrow().is_empty(),
        "nonsense counts as nothing"
    );
}

#[test]
fn nothing_covers_the_sign_that_somebody_is_watching() {
    let mut desk = Desk::new();
    let layer = |desk: &Desk| match &desk.app.windows()[0].kind {
        Sort::Bar(bar) => bar.layer,
        other => panic!("{other:?}"),
    };
    assert_eq!(layer(&desk), Layer::Top);
    desk.hear(News::Sharing(vec![doma_bus::types::Shared {
        id: "/a".into(),
        app: "Firefox".into(),
        sees: vec!["Notes".into()],
    }]));
    assert_eq!(layer(&desk), Layer::Overlay, "also over a full screen");
    desk.hear(News::Sharing(Vec::new()));
    assert_eq!(layer(&desk), Layer::Top);
}

#[test]
fn a_name_from_tailscale_is_copied_in_the_tray() {
    let mut desk = Desk::new();
    let device = |name: &str| Peer {
        name: name.into(),
        full_name: format!("{name}.olive-heron.ts.net"),
        address: "100.92.14.2".into(),
        ssh: Some(name.into()),
    };
    desk.hear(News::Tailscale(Some(Tailscale {
        link: Link::On,
        devices: vec![device("desktop"), device("harbor")],
        exits: vec![("n-harbor".into(), "harbor".into())],
        exit: Some(Exit {
            id: "n-harbor".into(),
            name: "harbor".into(),
            works: true,
        }),
    })));
    desk.save("tailscale");
    assert_eq!(
        desk.app.node("tray.tailscale").value.as_deref(),
        Some("Internet through harbor")
    );
    desk.app.click("tray.tailscale");
    desk.save("tailscale-menu");
    desk.app.click("tray.tailscale.device.desktop");
    desk.save("tailscale-device");
    desk.app.click("tray.tailscale.device.desktop.copy-name");
    assert_eq!(desk.app.clipboard(), "desktop.olive-heron.ts.net");
    // The window does that itself.
    assert_eq!(desk.orders(), []);
}

#[test]
fn ctrl_alt_del_opens_a_box_in_front_of_everything() {
    let mut desk = Desk::new();
    let open = |desk: &mut Desk| desk.hear(News::Key(Key::Box));
    open(&mut desk);
    desk.save("box");
    // `Return` leads to Task Manager, which is what somebody needs when nothing answers.
    desk.app.press("Return");
    let tasks = Order::Open {
        app: "tasks".into(),
        files: vec![],
    };
    assert_eq!(desk.orders(), [tasks]);
    assert!(!desk.app.has("box.lock"));

    open(&mut desk);
    desk.app.click("box.lock");
    assert_eq!(desk.orders(), [Order::Lock]);
    open(&mut desk);
    desk.app.press("Escape");
    assert_eq!(desk.orders(), []);
    open(&mut desk);
    desk.app.click("box.sign-out");
    desk.save("box-sign-out");
    desk.app.click("alert.cancel");
    assert_eq!(desk.orders(), []);
    // Whatever was used in it the last time.
    open(&mut desk);
    desk.app.press("Return");
    assert_eq!(desk.orders().len(), 1);
    assert_eq!(desk.app.windows().len(), 1);
    open(&mut desk);
    desk.app.click("box.sign-out");
    desk.app.press("Escape");
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn the_other_mouse_button_on_the_empty_taskbar_opens_its_menu() {
    let mut desk = Desk::new();
    // Right of the last window.
    desk.app.point_at("taskbar", 0.75, 0.5);
    desk.app.press_button(MouseButton::Right);
    desk.app.release_button(MouseButton::Right);
    desk.save("taskbar-menu");
    assert_eq!(desk.app.open_menu().len(), 4);
    desk.app.told_desktop.clear();
    desk.app.click("menu.show-desktop");
    assert_eq!(desk.app.told_desktop, [ToCompositor::ToggleDesktop]);
}

/// What the session manager says on a computer with all power modes.
fn power(warning: Option<BatteryWarning>) -> News {
    News::Power(PowerNow {
        modes: PowerMode::ALL.into(),
        mode: Some(PowerMode::Balanced),
        warning,
        ..PowerNow::default()
    })
}

fn warning(level: BatteryLevel, then: PowerAction) -> Option<BatteryWarning> {
    Some(BatteryWarning {
        ups: false,
        level,
        then,
        seconds: (then != PowerAction::Nothing).then_some(60),
        answered: false,
        percent: None,
    })
}

/// The laptop of the pictures.
fn thinkpad() -> Battery {
    Battery {
        percent: 62,
        minutes: Some(190),
        each: vec![(80, Turn::Waiting), (46, Turn::InUse)],
        ..Battery::default()
    }
}

fn low(percent: u8, minutes: u32) -> Battery {
    Battery {
        percent,
        minutes: Some(minutes),
        each: vec![(0, Turn::Empty), (percent * 2, Turn::InUse)],
        ..Battery::default()
    }
}

/// With nothing to say but about the battery.
fn nearly_empty() -> Desk {
    let mut desk = Desk::new();
    desk.hear(News::Status(Box::default()));
    desk.hear(News::Battery(Some(low(5, 14))));
    desk
}

const PANEL: &str = "tray.battery.menu";

#[test]
fn a_click_on_the_battery_opens_what_there_is_to_know() {
    let mut desk = Desk::new();
    desk.hear(News::Battery(Some(thinkpad())));
    desk.hear(power(None));
    let name = |desk: &Desk, id: &str| desk.app.node(id).name;
    desk.app.click("tray.battery");
    assert_eq!(name(&desk, "tray.battery.left"), "62%, 3:10 hours left");
    assert_eq!(name(&desk, "tray.battery.runs"), "Running on battery");
    let gauge = |desk: &Desk, id: &str| desk.app.node(id).value.unwrap();
    assert_eq!(gauge(&desk, "tray.battery.1"), "80%, waiting");
    assert_eq!(gauge(&desk, "tray.battery.2"), "46%, in use");
    desk.save("battery");

    // It stays up to date while it is open.
    let charging = Battery {
        percent: 71,
        plugged_in: true,
        charging: true,
        minutes: Some(20),
        each: vec![(80, Turn::Charged), (62, Turn::Charging)],
        stops_at: Some(80),
    };
    desk.hear(News::Battery(Some(charging.clone())));
    assert_eq!(
        name(&desk, "tray.battery.left"),
        "71%, charged in 20 minutes"
    );
    desk.save("battery-charging");
    desk.hear(News::Battery(Some(Battery {
        percent: 80,
        charging: false,
        minutes: None,
        each: vec![(80, Turn::Charged), (80, Turn::Charged)],
        ..charging
    })));
    assert_eq!(
        name(&desk, "tray.battery.runs"),
        "Plugged in. Charging stops at 80%."
    );
    desk.save("battery-plugged-in");
    desk.hear(News::Battery(Some(low(7, 20))));
    desk.hear(News::Power(PowerNow {
        modes: PowerMode::ALL.into(),
        mode: Some(PowerMode::PowerSaver),
        ..PowerNow::default()
    }));
    let marked = |desk: &Desk| {
        let id = |mode: &PowerMode| format!("tray.battery.mode.{}", mode.name());
        let mut modes = PowerMode::ALL.to_vec();
        modes.retain(|mode| desk.app.node(&id(mode)).checked == Some(true));
        modes
    };
    assert_eq!(marked(&desk), [PowerMode::PowerSaver]);
    desk.save("battery-low");

    // With the keyboard, as in every menu.
    desk.orders();
    desk.app.activate_window(PANEL);
    desk.app.press("Down");
    desk.app.press("Down");
    desk.app.press("Return");
    let balanced = Wish::Mode(PowerMode::Balanced);
    assert_eq!(desk.orders(), [Order::System(balanced)]);
    assert_eq!(desk.app.windows().len(), 1, "it closes");
    desk.app.click("tray.battery");
    assert_eq!(marked(&desk), [PowerMode::Balanced]);
    desk.app.click("tray.battery.settings");
    assert_eq!(
        desk.orders(),
        [Order::Open {
            app: "settings".into(),
            files: vec!["doma:settings/power".into()]
        }]
    );
    desk.app.click("tray.battery");
    desk.app.press("Escape");
    assert_eq!(desk.app.windows().len(), 1);
}

#[test]
fn what_a_computer_does_not_have_is_not_in_its_panel() {
    let mut desk = Desk::new();
    assert!(!desk.app.has("tray.battery"), "no battery, no sign");
    let one = Battery {
        each: vec![(62, Turn::InUse)],
        ..thinkpad()
    };
    desk.hear(News::Battery(Some(one)));
    // An older session manager, or a computer with a single mode.
    desk.hear(News::Power(PowerNow::default()));
    desk.app.click("tray.battery");
    desk.save("battery-single");
    assert!(!desk.app.has("tray.battery.1"));
    assert!(!desk.app.has("tray.battery.mode.balanced"));
    assert!(desk.app.has("tray.battery.settings"));
}

#[test]
fn a_low_battery_is_said_once_until_the_computer_was_plugged_in() {
    let mut desk = Desk::new();
    desk.orders();
    let is_low = || power(warning(BatteryLevel::Low, PowerAction::Nothing));
    // The session manager is faster than UPower.
    desk.hear(is_low());
    assert_eq!(desk.orders(), []);
    desk.hear(News::Battery(Some(low(10, 25))));
    let said = desk.sent.borrow_mut().split_off(0);
    let [
        Sent {
            ticket,
            order:
                Order::Warn {
                    ups: false,
                    title,
                    text,
                },
        },
    ] = said.as_slice()
    else {
        panic!("{said:?}");
    };
    assert_eq!(title, "The battery is low: 10%");
    assert_eq!(
        text,
        "About 25 minutes are left. Plug this computer in soon."
    );
    desk.hear(News::Answer(*ticket, Ok(Reply::Warned(7))));
    desk.hear(News::Battery(Some(low(9, 20))));
    desk.hear(is_low());
    assert_eq!(desk.orders(), [], "once is enough");
    assert_eq!(desk.app.windows().len(), 1, "and it needs no window");

    // Another version of the taskbar knows about it, and nobody answers for the session at first.
    desk.app.restart();
    desk.hear(News::Power(PowerNow::default()));
    desk.hear(News::Battery(Some(low(8, 18))));
    desk.hear(is_low());
    assert_eq!(desk.orders(), []);
    desk.hear(News::Battery(Some(Battery {
        plugged_in: true,
        charging: true,
        ..low(8, 60)
    })));
    assert_eq!(desk.orders(), [Order::TakeBack(7)], "it isn't so any more");
    desk.hear(News::Battery(Some(low(8, 18))));
    assert!(matches!(desk.orders().as_slice(), [Order::Warn { .. }]));
}

#[test]
fn the_message_counts_and_takes_an_answer() {
    let mut desk = nearly_empty();
    let more = |desk: &Desk| desk.app.node("alert.more").name;
    let there = |desk: &Desk| desk.app.has("alert.more");
    let is_empty = |then| power(warning(BatteryLevel::NearlyEmpty, then));
    desk.app.click("tray.battery");
    desk.orders();
    desk.hear(is_empty(PowerAction::Sleep));
    assert_eq!(
        desk.app.active_window(),
        "battery",
        "in front of everything"
    );
    assert!(
        !desk.app.has("tray.battery.settings"),
        "and nothing above it"
    );
    desk.app.pass(Duration::from_secs(8));
    assert!(more(&desk).contains("in 52 seconds."), "{}", more(&desk));
    assert_eq!(
        desk.app.node("alert.question").name,
        "The battery is nearly empty: 5%, about 14 minutes."
    );
    desk.save("battery-nearly-empty");
    assert!(desk.app.node("battery.sleep-now").focused);

    // The session manager says it again, with what is left.
    let again = warning(BatteryLevel::NearlyEmpty, PowerAction::Sleep);
    desk.hear(power(again.map(|again| BatteryWarning {
        seconds: Some(40),
        ..again
    })));
    desk.app.pass(Duration::from_secs(1));
    assert!(more(&desk).contains("in 39 seconds."), "one clock, not two");
    desk.app.press("Return");
    let sent = desk.sent.borrow_mut().split_off(0);
    assert_eq!(sent[0].order, Order::Sleep);
    assert!(desk.app.node("battery.stay-on").disabled);
    desk.hear(News::Answer(sent[0].ticket, Ok(Reply::Done)));
    assert!(!desk.app.node("battery.stay-on").disabled);

    desk.app.press("Escape");
    let sent = desk.sent.borrow_mut().split_off(0);
    assert_eq!(sent[0].order, Order::System(Wish::StayOn));
    assert!(!there(&desk), "it goes at once");
    // But not if nobody has heard it.
    let why = Refusal {
        busy: false,
        text: "There was no answer.".into(),
    };
    desk.hear(News::Answer(sent[0].ticket, Err(why)));
    assert!(there(&desk));
    desk.app.close("battery");
    assert!(!there(&desk));
    let sent = desk.sent.borrow_mut().split_off(0);
    let stays = sent
        .iter()
        .find(|sent| sent.order == Order::System(Wish::StayOn));
    desk.hear(News::Answer(stays.unwrap().ticket, Ok(Reply::Done)));
    assert!(!there(&desk));

    // Whoever plugs the computer in needs no answer.
    desk.hear(is_empty(PowerAction::Sleep));
    desk.app.pass(Duration::from_secs(70));
    assert!(more(&desk).contains("goes to sleep now."));
    desk.hear(power(None));
    assert!(!there(&desk));

    desk.orders();
    desk.hear(is_empty(PowerAction::ShutDown));
    desk.save("battery-shuts-down");
    assert!(desk.app.node("battery.stay-on").focused);
    desk.app.click("battery.shut-down-now");
    let how = How::ShutDown;
    assert_eq!(desk.orders(), [Order::Leave { how, anyway: false }]);
    assert!(!desk.app.has("battery.stay-on"));

    let mut desk = nearly_empty();
    desk.hear(is_empty(PowerAction::Nothing));
    desk.save("battery-only-warns");
    desk.orders();
    desk.app.press("Return");
    assert_eq!(desk.orders(), [Order::System(Wish::StayOn)]);
}

#[test]
fn nothing_wakes_up_for_a_battery_at_rest() {
    let mut desk = nearly_empty();
    let level = BatteryLevel::NearlyEmpty;
    desk.hear(power(warning(level, PowerAction::Sleep)));
    desk.app.pass(Duration::from_secs(5));
    desk.app.click("battery.stay-on");
    desk.app.click("tray.battery");
    desk.app.press("Escape");
    // What a pointer and a balloon leave behind.
    desk.app.pass(Duration::from_secs(60));
    let before = desk.app.counts();
    desk.app.pass(Duration::from_secs(3600));
    let after = desk.app.counts();
    assert_eq!(after.frames, before.frames);
    assert_eq!(after.wakeups, before.wakeups);
}

#[test]
fn the_cup_is_always_there_and_opens_its_menu_with_both_buttons_and_the_keyboard() {
    let mut desk = Desk::new();
    let awake = |awake| PowerNow {
        modes: PowerMode::ALL.into(),
        awake,
        ..PowerNow::default()
    };
    desk.save("awake-off");
    desk.app.click("tray.awake");
    assert!(desk.app.node("tray.awake.off").disabled);
    desk.save("awake-menu");
    desk.app.press("Escape");
    desk.on_the_bar();
    desk.app.right_click("tray.awake");
    desk.app.click("tray.awake.60");
    let sent = desk.orders();
    let [Order::System(Wish::StayAwake(Some(hour)))] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    desk.hear(News::Power(awake(Some(*hour))));
    let node = desk.app.node("tray.awake");
    assert_eq!(node.value.as_deref(), Some("until 15:05"));
    desk.on_the_bar();
    desk.app.click("tray.awake");
    assert_eq!(desk.app.node("tray.awake.60").checked, Some(true));
    desk.save("awake-hour");
    desk.app.click("tray.awake.off");
    assert_eq!(desk.orders(), [Order::System(Wish::StayAwake(None))]);
    desk.hear(News::Power(awake(None)));

    // From the clock back to the cup, which is the first of the signs of the computer.
    desk.hear(News::Called);
    for _ in 0..20 {
        desk.app.press("Shift+Tab");
        if focused(&desk.app.tree()) == ["tray.awake"] {
            break;
        }
    }
    desk.app.press("Return");
    assert!(desk.app.has("tray.awake.0"));
    desk.app.press("Escape");

    // The panel of the battery has one line, which turns it on and off.
    desk.hear(News::Battery(Some(thinkpad())));
    desk.on_the_bar();
    desk.app.click("tray.battery");
    desk.app.click("tray.battery.awake");
    let always = Some(StaysAwake::default());
    assert_eq!(desk.orders(), [Order::System(Wish::StayAwake(always))]);
    desk.hear(News::Power(awake(always)));
    desk.app.click("tray.battery");
    assert_eq!(desk.app.node("tray.battery.awake").checked, Some(true));
    desk.save("awake-battery");
    desk.app.click("tray.battery.awake");
    assert_eq!(desk.orders(), [Order::System(Wish::StayAwake(None))]);
}

/// Which displays are plugged in, and what shows on them.
fn displays(
    names: &[(&str, &str)],
    show: Option<Projection>,
    trial: Option<Projection>,
) -> ToProgram {
    let on = |at: usize| match show {
        Some(Projection::OnlyFirst | Projection::Duplicate) => at == 0,
        Some(Projection::OnlySecond) => at > 0,
        _ => true,
    };
    let list = names.iter().enumerate().filter(|(at, _)| on(*at));
    let twice = show == Some(Projection::Duplicate);
    let copies = names.iter().skip(1).filter(|_| twice);
    ToProgram::Displays {
        list: list
            .map(|(at, (name, _))| Display {
                main: false,
                name: (*name).into(),
                on: true,
                x: 1920 * at as i32,
                y: 0,
                width: 1920,
                height: 1080,
                refresh: 60_000,
                scale: 1.0,
                rotation: 0,
            })
            .collect(),
        unconfirmed: trial.is_some(),
        seconds: trial.map(|_| 15),
        screens: names
            .iter()
            .map(|(name, title)| Screen {
                name: (*name).into(),
                title: (*title).into(),
                built_in: name.starts_with("eDP"),
                ..Screen::default()
            })
            .collect(),
        projection: show,
        copies: copies.map(|(name, _)| (*name).into()).collect(),
        was: trial,
    }
}

const LAPTOP: [(&str, &str); 2] = [("eDP-1", "B140HAN"), ("Dell 1", "Dell U2720Q")];
const DESK: [(&str, &str); 3] = [
    ("LG 1", "LG 40WP95C"),
    ("Dell 1", "Dell U2720Q"),
    ("Dell 2", "Dell U2720Q"),
];
const LIST: &str = "taskbar.projection";

/// A computer with these displays.
fn with_displays(names: &[(&str, &str)], show: Option<Projection>) -> Desk {
    let mut desk = Desk::new();
    let status = Status {
        computer: Some("desktop".into()),
        ..Status::default()
    };
    desk.hear(News::Status(Box::new(status)));
    desk.says(displays(names, show, None));
    desk.app.told_desktop.clear();
    desk.orders();
    desk
}

fn chosen(desk: &Desk) -> Vec<String> {
    let rows = desk.app.node("projection").children.into_iter();
    rows.filter(|row| row.selected)
        .map(|row| row.name)
        .collect()
}

/// What is written on a display.
fn number(node: &Node) -> Option<String> {
    match node.id == "projection.number" {
        true => Some(node.name.clone()),
        false => node.children.iter().find_map(number),
    }
}

/// `Super+P`. `Super` stays down.
fn super_p(desk: &mut Desk) {
    desk.hear(News::Key(Key::named("project").unwrap()));
    desk.app.activate_window(LIST);
}

const SUPER: Mods = Mods {
    logo: true,
    ..Mods::NONE
};

#[test]
fn super_p_opens_a_list_that_takes_what_is_marked_when_super_is_let_go() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    super_p(&mut desk);
    desk.app.hold(SUPER);
    assert_eq!(chosen(&desk), ["Extend"]);
    // Let go at once, it stays.
    desk.app.hold(Mods::NONE);
    assert!(desk.app.has("projection") && desk.app.told_desktop.is_empty());
    desk.app.press("Escape");

    super_p(&mut desk);
    desk.app.hold(SUPER);
    super_p(&mut desk);
    assert_eq!(chosen(&desk), ["Second screen only"]);
    desk.app.press("Super+Up");
    desk.app.press("Super+Up");
    assert_eq!(chosen(&desk), ["Duplicate"]);
    desk.app.hold(Mods::NONE);
    let project = |show, seconds| ToCompositor::Project { show, seconds };
    assert_eq!(
        desk.app.told_desktop,
        [project(Projection::Duplicate, None)]
    );
    let change = Change::SetProjection {
        computer: "desktop".into(),
        displays: vec!["eDP-1".into(), "Dell 1".into()],
        show: Projection::Duplicate,
    };
    assert_eq!(desk.orders(), [Order::Apply(vec![change])]);
    desk.says(displays(&LAPTOP, Some(Projection::Duplicate), None));

    // `Esc` leaves everything as it is, also while `Super` is held, and so do a click elsewhere and the lock screen.
    for leave in ["Escape", "Super+Escape", ""] {
        super_p(&mut desk);
        desk.app.hold(SUPER);
        super_p(&mut desk);
        match leave {
            "" => desk.app.leave_window(LIST),
            keys => desk.app.press(keys),
        }
        assert!(!desk.app.has("projection"), "{leave:?}");
        desk.app.hold(Mods::NONE);
    }
    assert_eq!(desk.app.told_desktop.len(), 1);
}

#[test]
fn the_key_with_a_projector_leaves_the_list_open_until_one_is_chosen() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Duplicate));
    let open = |desk: &mut Desk| {
        desk.hear(News::Key(Key::named("project-stays").unwrap()));
        desk.app.activate_window(LIST);
        desk.app.hold(Mods::NONE);
    };
    let shows = |desk: &Desk| match desk.app.told_desktop.last() {
        Some(ToCompositor::Project { show, .. }) => Some(*show),
        _ => None,
    };
    open(&mut desk);
    assert_eq!(chosen(&desk), ["Duplicate"]);
    // The key once more, `P` alone and the arrows go on.
    open(&mut desk);
    assert_eq!(chosen(&desk), ["Extend"]);
    desk.app.press("P");
    desk.app.press("Down");
    desk.app.press("Down");
    desk.app.press("Down");
    assert_eq!(chosen(&desk), ["Extend"]);
    desk.app.press("Return");
    assert_eq!(shows(&desk), Some(Projection::Extend));
    assert!(!desk.app.has("projection"));
    open(&mut desk);
    desk.app.click("projection.0");
    assert_eq!(shows(&desk), Some(Projection::OnlyFirst));
    assert!(!desk.app.has("projection"));
}

#[test]
fn the_list_says_what_is_true_for_the_displays_that_are_there() {
    let laptop = |show| (&LAPTOP[..], Some(show));
    let cases = [
        ("laptop", laptop(Projection::Extend)),
        ("laptop-twice", laptop(Projection::Duplicate)),
        ("laptop-alone", (&LAPTOP[..1], None)),
        ("desk", (&DESK[..2], Some(Projection::Extend))),
        ("desk-alone", (&DESK[..1], None)),
        ("desk-same", (&DESK[1..], Some(Projection::OnlyFirst))),
        ("desk-three", (&DESK[..], Some(Projection::Extend))),
    ];
    for scale in [1.0, 1.5, 2.0] {
        for (name, (screens, show)) in cases {
            let mut desk = with_displays(screens, show);
            desk.app.set_scale(scale);
            super_p(&mut desk);
            desk.app.hold(SUPER);
            desk.save(&format!("projection-{name}-{scale}"));
            let numbers: Vec<String> = desk
                .app
                .windows()
                .iter()
                .filter(|window| window.key.starts_with("screen-number@"))
                .map(|window| window.key.clone())
                .collect();
            let numbers: Vec<String> = numbers
                .iter()
                .map(|key| number(&desk.app.tree_of(key)).unwrap())
                .collect();
            let wanted: &[&str] = match name {
                "laptop" | "desk" => &["1", "2"],
                "laptop-twice" => &["1 | 2"],
                "desk-same" => &["1"],
                "desk-three" => &["1", "2", "3"],
                _ => &[],
            };
            assert_eq!(numbers, wanted, "{name}");
            if name.ends_with("alone") {
                super_p(&mut desk);
                assert!(desk.app.node("projection.1").disabled);
                let says = desk.app.node("projection.1.says").name;
                assert_eq!(says, "Plug in a second screen first");
                desk.app.press("Return");
                assert!(desk.app.told_desktop.is_empty());
            }
        }
    }
}

#[test]
fn what_makes_a_display_dark_asks_whether_it_stays() {
    let mut desk = with_displays(&DESK[..2], Some(Projection::Extend));
    let dark = Projection::OnlySecond;
    super_p(&mut desk);
    desk.app.click("projection.3");
    let project = ToCompositor::Project {
        show: dark,
        seconds: Some(15),
    };
    assert_eq!(desk.app.told_desktop, [project]);
    assert!(desk.orders().is_empty(), "nobody has said yes");
    let on_trial = displays(&DESK[..2], Some(dark), Some(Projection::Extend));
    for scale in [1.0, 1.5, 2.0] {
        desk.app.set_scale(scale);
        desk.says(on_trial.clone());
        desk.app.activate_window("projection.trial");
        desk.save(&format!("projection-trial-{scale}"));
    }
    desk.app.pass(Duration::from_secs(1));
    let more = desk.app.node("projection.trial.more").name;
    assert_eq!(more, "The previous one returns in 14 seconds.");
    desk.app.told_desktop.clear();
    desk.app.click("projection.keep");
    assert_eq!(
        desk.app.told_desktop,
        [ToCompositor::KeepDisplays { request: 0 }]
    );
    desk.says(displays(&DESK[..2], Some(dark), None));
    assert!(matches!(&desk.orders()[..], [Order::Apply(_)]));
    assert!(!desk.app.has("projection.keep"));

    // Without an answer the compositor goes back, and the question with it. Nothing is written, and nothing goes on to count.
    desk.says(on_trial);
    desk.app.pass(Duration::from_secs(20));
    desk.says(displays(&DESK[..2], Some(Projection::Extend), None));
    assert!(!desk.app.has("projection.keep") && desk.orders().is_empty());
}

#[test]
fn a_low_ups_warns_without_a_battery_sign() {
    let mut desk = Desk::new();
    desk.orders();
    desk.hear(News::Battery(None));
    let outage = |level, then, percent| {
        power(Some(BatteryWarning {
            ups: true,
            percent: Some(percent),
            ..warning(level, then).unwrap()
        }))
    };
    desk.hear(outage(BatteryLevel::Low, PowerAction::Nothing, 10));
    assert!(!desk.app.has("tray.battery"));
    let sent = desk.sent.borrow_mut().split_off(0);
    let [
        Sent {
            ticket,
            order:
                Order::Warn {
                    ups: true,
                    title,
                    text,
                },
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(title, "The UPS is low: 10%");
    assert!(text.contains("Mains power is off"));
    desk.hear(News::Answer(*ticket, Ok(Reply::Warned(7))));
    desk.hear(outage(BatteryLevel::NearlyEmpty, PowerAction::Sleep, 5));
    assert_eq!(desk.orders(), [Order::TakeBack(7)]);
    assert_eq!(
        desk.app.node("alert.question").name,
        "The UPS is nearly empty: 5%."
    );
    assert!(
        desk.app
            .node("alert.more")
            .name
            .contains("sleep in 60 seconds")
    );
    desk.hear(outage(BatteryLevel::Empty, PowerAction::ShutDown, 2));
    assert_eq!(
        desk.app.node("alert.question").name,
        "The UPS is empty: 2%."
    );
    desk.hear(power(None));
    assert!(!desk.app.has("alert.question"));
}

#[test]
fn a_second_outage_warns_even_without_power_modes() {
    let mut desk = Desk::new();
    desk.orders();
    let mains = |mains| News::PowerSupply {
        has_lid: false,
        mains,
    };
    let low = || {
        News::Power(PowerNow {
            warning: Some(BatteryWarning {
                ups: true,
                percent: Some(10),
                ..warning(BatteryLevel::Low, PowerAction::Nothing).unwrap()
            }),
            ..PowerNow::default()
        })
    };
    desk.hear(mains(false));
    desk.hear(low());
    let ticket = desk.sent.borrow_mut().remove(0).ticket;
    desk.hear(News::Answer(ticket, Ok(Reply::Warned(7))));
    desk.hear(News::Power(PowerNow::default()));
    assert!(
        desk.orders().is_empty(),
        "the session could just be restarting"
    );
    desk.hear(mains(true));
    assert_eq!(desk.orders(), [Order::TakeBack(7)]);
    desk.hear(mains(false));
    desk.hear(low());
    assert!(matches!(
        desk.orders().as_slice(),
        [Order::Warn { ups: true, .. }]
    ));
}

#[test]
fn full_taskbar_on_each_display_and_the_tray_opens_where_clicked() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    let second = "taskbar@Dell 1";
    for key in ["taskbar", second] {
        desk.app.activate_window(key);
        for id in [
            "taskbar.start",
            "taskbar.quick.firefox",
            "taskbar.window.3",
            "tray.volume",
            "taskbar.clock",
        ] {
            assert!(desk.app.has(id), "{key} needs {id}");
        }
    }
    desk.app.click("tray.volume");
    assert!(
        desk.app
            .windows()
            .iter()
            .any(|spec| matches!(&spec.kind, Sort::Popup { parent, .. } if parent == second))
    );
    desk.says(displays(&LAPTOP, Some(Projection::Duplicate), None));
    assert_eq!(desk.app.windows().len(), 1);
    assert_eq!(desk.app.windows()[0].key, "taskbar");
}

#[test]
fn the_bell_and_hammer_stay_level_and_show_the_same_count_as_telegram() {
    let look = doma_look::Look::built_in();
    let mut desk = Desk::new();
    let mut telegram = item(":1.5/a", "telegramdesktop", [0; 4], false);
    telegram.name = "TelegramDesktop".into();
    for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        desk.app.set_scale(scale);
        let px = |n: f64| (n * f64::from(scale)).round() as u32;
        let mut empty = None;
        for count in [0, 1, 2, 19, 105] {
            telegram.hint = if count == 0 {
                "Telegram Desktop".into()
            } else {
                format!("Telegram Desktop ({count})")
            };
            desk.hear(News::Items(vec![telegram.clone()]));
            desk.hear(News::Builds(Some(builds(count))));
            desk.hear(News::Missed(
                (1..=count)
                    .map(|i| mail(i, "Message", "Hello", true))
                    .collect(),
            ));
            let picture = desk.app.picture();
            let plane = desk.app.node("tray.item.telegramdesktop").bounds;
            let signs = ["taskbar.missed", "tray.builds"].map(|id| desk.app.node(id).bounds);
            if count == 0 {
                empty = Some(signs);
            } else if count == 1 {
                assert_eq!(Some(signs), empty, "the first count moves no sign");
            }
            let side = px(look.size.icon_small.into());
            let gap = px(look.size.taskbar.tray_gap.into());
            let rows = px(plane.y) + px(1.0)..px(plane.y + plane.height) - px(1.0);
            let background = picture.pixel(px(plane.x) + 1, rows.start);
            // Only the icon reaches into these columns, even where the count overlaps its rim.
            let painted = |left: u32| {
                let mut ink = rows
                    .clone()
                    .filter(|&y| (gap..side).any(|x| picture.pixel(left + x, y) != background));
                (ink.next().unwrap(), ink.next_back().unwrap())
            };
            let width = |area: Rect| px(area.x + area.width) - px(area.x);
            for sign in signs {
                assert_eq!(
                    painted(px(plane.x)),
                    painted(px(sign.x)),
                    "{count} at {scale}"
                );
                // Beyond the icons the badges and all their digits must match.
                assert!(width(sign).abs_diff(width(plane)) <= 1);
                for x in side + gap..width(sign).min(width(plane)) {
                    for y in rows.clone() {
                        assert_eq!(
                            picture.pixel(px(plane.x) + x, y),
                            picture.pixel(px(sign.x) + x, y),
                            "{count} at {scale}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn notification_count_shows_on_each_display_and_the_silver_bell_still_opens() {
    use doma_look::{Look, Paint};
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    desk.hear(News::Battery(Some(Battery {
        percent: 82,
        minutes: Some(190),
        ..Battery::default()
    })));
    let red = Look::built_in().color(Paint::Unread).to_array();
    let silver = Look::built_in().color(Paint::TitleIdleTo).to_array();
    for scale in [1.0, 1.5, 2.0] {
        desk.app.set_scale(scale);
        for count in [0u32, 4, 27, 105] {
            desk.hear(News::Missed(
                (1..=count)
                    .map(|id| mail(id, "Message", "Hello", true))
                    .collect(),
            ));
            for window in ["taskbar", "taskbar@Dell 1"] {
                desk.app.activate_window(window);
                let bell = desk.app.node("taskbar.missed");
                assert_eq!(bell.value, Some(count.to_string()));
                assert!(!bell.disabled);
                let bounds = bell.bounds;
                let pixels = desk.app.picture_of(window);
                let range = |x: f64, w: f64| {
                    (x * scale as f64).round() as u32..((x + w) * scale as f64).round() as u32
                };
                let mut seen_red = false;
                let mut seen_gold = false;
                let mut seen_silver = false;
                for y in range(bounds.y, bounds.height) {
                    for x in range(bounds.x, bounds.width) {
                        let pixel = pixels.pixel(x, y);
                        seen_red |= pixel == red;
                        seen_gold |= pixel[0] > 200 && pixel[1] > 120 && pixel[2] < 90;
                        seen_silver |= pixel == silver;
                    }
                }
                assert_eq!(
                    (seen_red, seen_gold, seen_silver),
                    (count > 0, count > 0, count == 0),
                    "{window}, {count}, {scale}"
                );
            }
            desk.app.activate_window("taskbar");
            desk.save(&format!("notification-count-{scale}-{count}"));
        }
    }
    desk.hear(News::Missed(vec![mail(1, "Message", "Read", false)]));
    desk.app.activate_window("taskbar@Dell 1");
    desk.app.click("taskbar.missed");
    assert!(desk.app.has("taskbar.missed.1"));
}

fn saved_pins(desk: &mut Desk) -> Vec<String> {
    let ticket = desk.sent.borrow().last().unwrap().ticket;
    let sent = desk.orders();
    let [Order::Apply(changes)] = &sent[..] else {
        panic!("{sent:?}")
    };
    let [
        Change::Set {
            key,
            value,
            computers: doma_profile::Computers::All,
        },
    ] = &changes[..]
    else {
        panic!("{changes:?}")
    };
    assert_eq!(key, "taskbar");
    let pins: Vec<String> = serde_json::from_value(value["pins"].clone()).unwrap();
    desk.hear(News::Pins(Some(pins.clone())));
    desk.hear(News::Answer(ticket, Ok(Reply::Done)));
    pins
}

#[test]
fn taskbar_pins_from_programs_and_windows_keep_windows_separate() {
    let mut desk = Desk::new();
    desk.hear(News::Pins(None));
    desk.app.click("taskbar.start");
    assert_eq!(desk.orders(), [Order::ReadApps]);
    desk.app.click("menu.apps");
    desk.app.right_click("menu.blender");
    desk.app.click("menu.blender.pin");
    assert_eq!(
        saved_pins(&mut desk),
        ["explorer", "firefox", "terminal", "blender"]
    );
    desk.app.click("taskbar.quick.blender");
    assert_eq!(desk.orders(), [opens("blender")]);
    desk.app.right_click("taskbar.quick.blender");
    desk.app.click("pin.blender.unpin");
    assert_eq!(saved_pins(&mut desk), ["explorer", "firefox", "terminal"]);

    desk.app.told_desktop.clear();
    desk.app.right_click("taskbar.window.2");
    assert_eq!(
        desk.app.told_desktop,
        [ToCompositor::WindowMenu {
            id: 3,
            pinned: Some(false),
            properties: true,
            explorer: true,
        }]
    );
    desk.says(ToProgram::PinApp {
        id: 3,
        pinned: true,
    });
    assert_eq!(
        saved_pins(&mut desk),
        ["explorer", "firefox", "terminal", "editor"]
    );
    let mut list = windows();
    list.push(window(5, "editor", "second.txt", (20., 20., 300., 240.)));
    desk.says(ToProgram::Windows { list });
    desk.says(ToProgram::PinApp {
        id: 5,
        pinned: true,
    });
    assert!(desk.orders().is_empty());
    desk.says(ToProgram::PinApp {
        id: 5,
        pinned: false,
    });
    assert_eq!(saved_pins(&mut desk), ["explorer", "firefox", "terminal"]);
    assert!(!desk.app.has("taskbar.quick.editor"));
    assert!(desk.app.has("taskbar.window.2") && desk.app.has("taskbar.window.4"));
}

#[test]
fn taskbar_pins_drag_and_move_past_an_app_only_another_computer_has() {
    let mut desk = Desk::new();
    desk.hear(News::Pins(Some(
        ["explorer", "elsewhere", "firefox", "terminal", "terminal"]
            .map(String::from)
            .to_vec(),
    )));
    desk.app.hover("taskbar.quick.terminal");
    desk.app.press_button(MouseButton::Left);
    desk.app.point_at("taskbar.quick.explorer", 0.2, 0.5);
    desk.save("moving-pin");
    desk.app.release_button(MouseButton::Left);
    assert_eq!(
        saved_pins(&mut desk),
        ["terminal", "explorer", "elsewhere", "firefox"]
    );
    desk.app.right_click("taskbar.quick.firefox");
    desk.app.click("pin.firefox.left");
    assert_eq!(
        saved_pins(&mut desk),
        ["terminal", "firefox", "explorer", "elsewhere"]
    );
    desk.app.right_click("taskbar.quick.terminal");
    desk.save("pin-menu");
    desk.app.click("pin.terminal.right");
    assert_eq!(
        saved_pins(&mut desk),
        ["firefox", "terminal", "explorer", "elsewhere"]
    );
    desk.app.hover("taskbar.quick.terminal");
    desk.app.press_button(MouseButton::Left);
    desk.app.hover("taskbar.show-desktop");
    desk.app.release_button(MouseButton::Left);
    assert!(desk.orders().is_empty());
}

#[test]
fn taskbar_pins_overflow_and_follow_display_changes() {
    let mut desk = with_displays(&LAPTOP, Some(Projection::Extend));
    let apps = [
        "explorer",
        "terminal",
        "notepad",
        "paint",
        "tasks",
        "calculator",
        "events",
        "settings",
        "firefox",
    ];
    desk.hear(News::Pins(Some(apps.map(String::from).to_vec())));
    for key in ["taskbar@Dell 1", "taskbar"] {
        desk.app.activate_window(key);
        assert!(desk.app.has("taskbar.quick.notepad"));
    }
    desk.says(displays(&LAPTOP, Some(Projection::Duplicate), None));
    desk.app.resize("taskbar", 720., 40.);
    let more = (0..apps.len())
        .map(|n| format!("taskbar.pins.{n}"))
        .find(|id| desk.app.has(id))
        .unwrap();
    desk.app.click(&more);
    desk.app.click("pin.firefox.open");
    assert_eq!(desk.orders(), [opens("firefox")]);
    desk.app.click(&more);
    desk.app.right_click("pin.firefox.open");
    desk.app.click("pin.firefox.unpin");
    assert_eq!(saved_pins(&mut desk), apps[..apps.len() - 1]);
    desk.hear(News::Pins(Some(vec![])));
    assert!(!desk.app.has("taskbar.quick.explorer"));
    assert!(desk.app.has("taskbar.show-desktop"));
}
