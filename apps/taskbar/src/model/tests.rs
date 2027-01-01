//! What the taskbar does, with nobody on the other side but the test: answers come late, twice, wrong or not at all.

use super::apps::{App, Icon};
use super::menu::Kind;
use super::programs::Group;
use super::project::Together;
use super::tray::{
    Device, Exit, Internet, ItemEntry, Link, Output, Peer, Picture, Use, Wifi, Wireless,
};
use super::*;
use doma_bus::types::{MissedButton, Reach, StaysAwake, Version};

fn now() -> ZonedDateTime {
    "2026-12-24T14:05:00+01:00[Europe/Berlin]".parse().unwrap()
}

/// The computer in the mock.
fn bar() -> Taskbar {
    let mut bar = Taskbar::new(now());
    let app = |id: &str, name: &str| App {
        id: id.into(),
        name: name.into(),
        icon: Icon::look(id),
        class: None,
        hidden: false,
        kind: None,
        group: None,
    };
    let network = |name: &str, used, ready| Wireless {
        id: format!("net/{name}"),
        name: name.into(),
        used,
        ready,
        secured: name != "Harbor Cafe",
        gone: false,
        waves: 3,
    };
    let device = |name: &str, used| Device {
        id: format!("dev/{name}"),
        name: name.into(),
        used,
        battery: Some(82),
    };
    for news in [
        News::Apps(Catalog::new(vec![
            app("firefox", "Firefox"),
            app("editor", "Text Editor"),
        ])),
        News::Windows(vec![
            window(1, "firefox", "The Harbor Museum"),
            Window {
                active: true,
                ..window(2, "explorer", "Home")
            },
        ]),
        News::Status(Box::default()),
        News::Night(Night::Warm),
        News::Network(Some(Network {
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
        })),
        News::Bluetooth(Some(Bluetooth {
            on: true,
            devices: vec![
                device("Studio speaker", Use::Yes),
                device("Gamepad", Use::No),
            ],
        })),
        News::Sound(Some(Sound {
            volume: 62,
            muted: false,
            outputs: vec![
                Output {
                    id: "1".into(),
                    name: "Studio speaker".into(),
                    chosen: true,
                },
                Output {
                    id: "2".into(),
                    name: "Built-in sound".into(),
                    chosen: false,
                },
            ],
            inputs: vec![
                Output {
                    id: "3".into(),
                    name: "Built-in microphone".into(),
                    chosen: true,
                },
                Output {
                    id: "4".into(),
                    name: "Headset".into(),
                    chosen: false,
                },
            ],
        })),
    ] {
        assert!(bar.hear(news).is_empty());
    }
    bar
}

fn window(id: u64, app: &str, title: &str) -> Window {
    Window {
        id,
        app: app.into(),
        title: title.into(),
        ..Window::default()
    }
}

fn no(text: &str) -> Result<Reply, Refusal> {
    Err(Refusal {
        busy: false,
        text: text.into(),
    })
}

/// The one order that this led to.
#[track_caller]
fn one(sent: Vec<Sent>) -> (Ticket, Order) {
    assert_eq!(sent.len(), 1, "{sent:?}");
    let sent = sent.into_iter().next().unwrap();
    (sent.ticket, sent.order)
}

fn lines(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match &entry.kind {
            Kind::Separator => "-".into(),
            Kind::Check(true) | Kind::Radio(true) | Kind::Layout(true) => {
                format!("[x] {}", entry.text)
            }
            Kind::Slider(value, _) => format!("{} {value}", entry.text),
            Kind::Note | Kind::Heading => format!("({})", entry.text),
            _ if entry.enabled => entry.text.clone(),
            _ => format!("{} (off)", entry.text),
        })
        .collect()
}

/// What is in Programs.
fn programs(start: &[Entry]) -> &[Entry] {
    &Entry::find(start, "menu.apps").unwrap().children
}

#[test]
fn the_menu_is_that_of_the_mock() {
    let entries = bar().menu(&Menu::Start);
    assert_eq!(
        lines(&entries),
        [
            "Software",
            "Doma Update",
            "-",
            "Programs",
            "Documents",
            "Control Panel",
            "Search",
            "System Properties",
            "-",
            "Lock",
            "Shut down…",
        ]
    );
    let programs = programs(&entries);
    assert_eq!(
        lines(programs),
        ["Games", "System apps", "Firefox", "Text Editor"]
    );
    assert_eq!(
        lines(&programs[1].children),
        [
            "Build Monitor",
            "Calculator",
            "Control Panel",
            "Device Manager",
            "Doma Explorer",
            "Doma Keys",
            "Doma Update",
            "Event Viewer",
            "History",
            "Mail",
            "Notepad",
            "Paint",
            "Picture Viewer",
            "Printers",
            "Search",
            "Services",
            "Snipping Tool",
            "Software",
            "System Properties",
            "Task Manager",
            "Terminal",
            "Your changes",
        ]
    );
    assert_eq!(
        lines(&Entry::find(&entries, "menu.recent").unwrap().children),
        ["(No files yet)"]
    );
    for id in [
        "menu.software",
        "menu.firefox",
        "menu.system.builds",
        "menu.system.mail",
        "menu.system.explorer",
        "menu.about",
        "menu.lock",
    ] {
        assert!(Entry::find(&entries, id).is_some(), "{id}");
    }
}

#[test]
fn without_installed_apps_the_menu_has_those_of_doma() {
    let entries = Taskbar::new(now()).menu(&Menu::Start);
    assert_eq!(lines(programs(&entries)), ["Games", "System apps"]);
}

#[test]
fn an_app_opens_and_a_refusal_is_told() {
    let mut bar = bar();
    let (ticket, order) = one(bar.choose(&Menu::Start, "menu.firefox"));
    assert_eq!(
        order,
        Order::Open {
            app: "firefox".into(),
            files: vec![]
        }
    );
    let (_, order) = one(bar.hear(News::Answer(ticket, no("Its program is missing."))));
    assert_eq!(
        order,
        Order::Tell {
            title: "Firefox didn't open".into(),
            text: "Its program is missing.".into()
        }
    );
    assert!(
        bar.hear(News::Answer(ticket, no("again"))).is_empty(),
        "an answer counts once"
    );
}

#[test]
fn if_nobody_can_be_told_that_is_the_end_of_it() {
    let mut bar = bar();
    let (ticket, _) = one(bar.act(Act::Lock));
    let (ticket, _) = one(bar.hear(News::Answer(ticket, no("No lock screen."))));
    assert!(
        bar.hear(News::Answer(ticket, no("No notifications.")))
            .is_empty()
    );
}

#[test]
fn a_click_on_a_button_shows_the_window_and_another_one_hides_it() {
    let mut bar = bar();
    assert_eq!(
        one(bar.act(Act::Line(1))).1,
        Order::Window(1, WindowUse::Show)
    );
    assert_eq!(
        one(bar.act(Act::Line(2))).1,
        Order::Window(2, WindowUse::Minimize)
    );
    let mut home = window(2, "explorer", "Home");
    home.minimized = true;
    home.active = true;
    bar.hear(News::Window(home));
    assert_eq!(
        one(bar.act(Act::Line(2))).1,
        Order::Window(2, WindowUse::Show),
        "a hidden window is shown, whatever else it says"
    );
    bar.hear(News::WindowClosed(2));
    assert!(
        bar.act(Act::Line(2)).is_empty(),
        "it closed under the pointer"
    );
}

#[test]
fn the_clock_leads_to_its_page_in_settings() {
    let mut bar = bar();
    let menu = bar.menu_of("taskbar.clock").unwrap();
    assert_eq!(lines(&bar.menu(&menu)), ["Adjust date and time"]);
    // The same line is below the month, which a click opens.
    let clock = Menu::Clock(Default::default());
    let month = bar.menu(&clock);
    assert!(matches!(month[0].kind, Kind::Month(_)));
    assert_eq!(lines(&month[1..]), ["-", "Adjust date and time"]);
    for menu in [menu, clock] {
        let (_, order) = one(bar.choose(&menu, "taskbar.clock.adjust"));
        assert_eq!(
            order,
            Order::Open {
                app: "settings".into(),
                files: vec!["doma:settings/time".into()]
            }
        );
    }
}

#[test]
fn a_button_has_the_menu_of_its_window() {
    let mut bar = bar();
    assert_eq!(bar.window_of("taskbar.window.1"), Some(2));
    assert_eq!(bar.window_of("taskbar.window.9"), None);
    assert_eq!(bar.window_of("taskbar.window.x"), None);
    assert_eq!(
        one(bar.act(Act::WindowMenu(2))).1,
        Order::WindowMenu {
            id: 2,
            pinned: Some(true),
            explorer: true,
            process: None
        }
    );
}

/// Every app has them, also Doma's own.
#[test]
fn where_an_app_is_and_its_properties_are_in_every_menu_about_it() {
    let mut bar = bar();
    let every: Vec<String> = Catalog::own_apps()
        .chain(bar.apps.installed().cloned())
        .map(|app| app.id)
        .collect();
    assert!(every.len() > 20);
    for id in &every {
        bar.pins = Some(vec![id.clone()]);
        let mut menus = vec![(Menu::Pin(id.clone()), format!("pin.{id}"))];
        let start = bar.menu(&Menu::Start);
        for line in [format!("menu.{id}"), format!("menu.system.{id}")] {
            if Entry::find(&start, &line).is_some() {
                menus.push((Menu::Start, line));
            }
        }
        assert!(menus.len() > 1, "{id} is in the Start menu");
        for (menu, line) in menus {
            let shows = one(bar.choose(&menu, &format!("{line}.show"))).1;
            let app = id.clone();
            assert_eq!(shows, Order::ShowProgram { app, process: None });
            let opens = one(bar.choose(&menu, &format!("{line}.properties"))).1;
            assert_eq!(opens, properties(id));
        }
    }
}

fn properties(place: &str) -> Order {
    Order::Open {
        app: "settings".into(),
        files: vec![format!("doma:settings/app/{place}")],
    }
}

#[test]
fn a_window_brings_its_process_because_it_can_lie_about_its_app() {
    let mut bar = bar();
    let mut chosen = |id, app: &str, process, explorer| {
        bar.hear(News::Window(window(id, app, "Doma")));
        one(bar.hear(News::AppProperties {
            id,
            process,
            explorer,
        }))
        .1
    };
    // An app in a room can't, so the compositor names none.
    assert_eq!(chosen(7, "firefox", None, false), properties("firefox"));
    let with = |app: &str| properties(&format!("{app}?process=4711"));
    assert_eq!(chosen(8, "explorer", Some(4711), false), with("explorer"));
    // Nobody has heard of these.
    assert_eq!(chosen(9, "a\n?b", Some(4711), false), with("a%0A%3Fb"));
    assert_eq!(chosen(10, "", Some(4711), false), with(""));
    let shows = Order::ShowProgram {
        app: "unknown".into(),
        process: Some(4711),
    };
    assert_eq!(chosen(11, "unknown", Some(4711), true), shows);
    let gone = News::AppProperties {
        id: 99,
        process: None,
        explorer: false,
    };
    assert!(bar.hear(gone).is_empty());
}

#[test]
fn without_a_program_there_is_nothing_to_show() {
    let mut bar = bar();
    let apps = bar.apps.clone().without_program(["firefox".to_owned()]);
    bar.hear(News::Apps(apps));
    let menu = bar.menu(&Menu::Pin("firefox".into()));
    assert!(Entry::find(&menu, "pin.firefox.show").is_none());
    assert!(Entry::find(&menu, "pin.firefox.properties").is_some());
    bar.hear(News::Window(window(7, "firefox", "Doma")));
    let order = one(bar.act(Act::WindowMenu(7))).1;
    assert!(matches!(
        order,
        Order::WindowMenu {
            explorer: false,
            ..
        }
    ));
    // It went a moment ago.
    let order = Order::ShowProgram {
        app: "firefox".into(),
        process: None,
    };
    let said = bar.complaint(&order).unwrap();
    assert_eq!(said, "Firefox can't be shown in Explorer");
}

#[test]
fn wifi_is_off_at_once_and_comes_back_if_it_is_refused() {
    let mut bar = bar();
    let on = |bar: &Taskbar| sign(bar, "tray.wifi").unwrap().on;
    let (ticket, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.on"));
    assert_eq!(order, Order::System(Wish::Wifi(false)));
    assert!(!on(&bar), "before anyone has answered");
    // Something else about the network changes meanwhile.
    let news = bar.system.network.clone();
    bar.hear(News::Network(news));
    assert!(!on(&bar));
    let (_, order) = one(bar.hear(News::Answer(
        ticket,
        no("A switch on the computer turns it off."),
    )));
    assert!(on(&bar));
    assert_eq!(
        order,
        Order::Tell {
            title: "Wi-Fi couldn't be turned off".into(),
            text: "A switch on the computer turns it off.".into()
        }
    );
}

#[test]
fn a_change_stays_when_its_answer_comes_before_the_news() {
    let mut bar = bar();
    let (ticket, _) = one(bar.act(Act::Wish(Wish::Wifi(false))));
    bar.hear(News::Answer(ticket, Ok(Reply::Done)));
    assert!(
        !sign(&bar, "tray.wifi").unwrap().on,
        "nothing flickers back"
    );
}

#[test]
fn a_network_is_joined_or_asks_for_its_password_in_settings() {
    let mut bar = bar();
    assert_eq!(
        lines(&bar.menu(&Menu::Wifi)),
        [
            "[x] Wi-Fi",
            "-",
            "[x] Atelier",
            "Atelier Guests",
            "Harbor Cafe",
            "-",
            "Wi-Fi settings…",
        ]
    );
    let (_, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.network.Atelier Guests"));
    assert_eq!(
        order,
        Order::Open {
            app: "settings".into(),
            files: vec!["doma:settings/wifi/network/Atelier%20Guests".into()]
        },
        "Control Panel shows the one that was chosen"
    );
    let (_, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.settings"));
    assert!(
        matches!(order, Order::Open { files, .. } if files == ["doma:settings/wifi"]),
        "or the page as it is"
    );
    let (ticket, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.network.Harbor Cafe"));
    assert_eq!(order, Order::System(Wish::Join("net/Harbor Cafe".into())));
    let wifi = |bar: &Taskbar| sign(bar, "tray.wifi").unwrap().value;
    assert_eq!(wifi(&bar), "Connecting to Harbor Cafe");
    assert_eq!(lines(&bar.menu(&Menu::Wifi))[2], "Harbor Cafe (connecting)");
    let (_, order) = one(bar.hear(News::Answer(ticket, no("Wrong password."))));
    assert_eq!(wifi(&bar), "Atelier");
    assert_eq!(
        order,
        Order::Tell {
            title: "No connection to Harbor Cafe".into(),
            text: "Wrong password.".into()
        }
    );
}

/// News about networks: name, how it is used, and its waves.
fn air(networks: &[(&str, Use, u8)]) -> News {
    let network = |(name, used, waves): &(&str, Use, u8)| Wireless {
        id: format!("net/{name}"),
        name: (*name).into(),
        used: *used,
        ready: true,
        secured: true,
        gone: false,
        waves: *waves,
    };
    News::Network(Some(Network {
        wifi: Some(Wifi {
            on: true,
            networks: networks.iter().map(network).collect(),
        }),
        ..Network::default()
    }))
}

/// The lines about networks in the menu, with what their signs say.
fn networks(bar: &Taskbar) -> Vec<String> {
    let lines = bar.menu(&Menu::Wifi).into_iter();
    let lines = lines.filter(|line| line.id.starts_with("tray.wifi.network."));
    lines
        .map(|line| format!("{}: {}", line.text, line.value.unwrap()))
        .collect()
}

#[test]
fn nothing_changes_its_place_while_the_menu_with_the_networks_is_open() {
    let mut bar = bar();
    bar.hear(air(&[
        ("Atelier", Use::Yes, 1),
        ("Boat", Use::No, 3),
        ("Harbor Cafe", Use::No, 2),
        ("Lindqvist", Use::No, 1),
    ]));
    bar.opened(&Menu::Wifi);
    // Boat is gone, Lindqvist is the strongest by now, and a phone has just begun to share its connection.
    bar.hear(air(&[
        ("Atelier", Use::Yes, 1),
        ("Lindqvist", Use::No, 3),
        ("Phone", Use::No, 3),
        ("Harbor Cafe", Use::No, 2),
    ]));
    // The menu grows upwards, so everything below the new line is where it was.
    let open = [
        "Atelier: Weak, secured",
        "Phone: Strong, secured",
        "Boat: Out of range, secured",
        "Harbor Cafe: Good, secured",
        "Lindqvist: Strong, secured",
    ];
    assert_eq!(networks(&bar), open);
    let gone = "tray.wifi.network.Boat";
    let menu = bar.menu(&Menu::Wifi);
    let line = Entry::find(&menu, gone).unwrap();
    assert!(!line.enabled);
    assert_eq!(line.signs, [Some("secured".into()), None]);
    assert!(bar.choose(&Menu::Wifi, gone).is_empty());

    bar.closed(&Menu::Wifi);
    bar.opened(&Menu::Wifi);
    assert_eq!(
        networks(&bar),
        [
            "Atelier: Weak, secured",
            "Lindqvist: Strong, secured",
            "Phone: Strong, secured",
            "Harbor Cafe: Good, secured",
        ]
    );
}

#[test]
fn an_empty_menu_fills_with_the_strongest_first() {
    let mut bar = bar();
    bar.hear(air(&[]));
    let (looks, order) = one(bar.opened(&Menu::Wifi));
    assert_eq!(order, Order::LookForNetworks);
    // They are found one after the other.
    bar.hear(air(&[("Weak", Use::No, 0)]));
    bar.hear(air(&[("Strong", Use::No, 3), ("Weak", Use::No, 0)]));
    let found = ["Strong: Strong, secured", "Weak: Very weak, secured"];
    assert_eq!(networks(&bar), found);
    // That was all, and from now on nothing moves.
    bar.hear(News::Answer(looks, Ok(Reply::Done)));
    bar.hear(air(&[("Weak", Use::No, 3), ("Strong", Use::No, 0)]));
    let still = ["Strong: Very weak, secured", "Weak: Strong, secured"];
    assert_eq!(networks(&bar), still);
}

#[test]
fn the_network_that_was_chosen_comes_first_before_anybody_has_answered() {
    let mut bar = bar();
    bar.act(Act::Wish(Wish::Join("net/Harbor Cafe".into())));
    let first = &networks(&bar)[0];
    assert_eq!(first, "Harbor Cafe (connecting): Strong, open");
}

#[test]
fn a_network_that_borrows_a_name_has_a_line_of_its_own() {
    let mut bar = bar();
    let News::Network(Some(mut network)) = air(&[("Home", Use::No, 3), ("Home", Use::No, 1)])
    else {
        unreachable!()
    };
    network.wifi.as_mut().unwrap().networks[0].id = "open:Home".into();
    bar.hear(News::Network(Some(network)));
    let (_, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.network.Home"));
    assert_eq!(order, Order::System(Wish::Join("net/Home".into())));
    let (_, order) = one(bar.choose(&Menu::Wifi, "tray.wifi.network.Home.2"));
    assert_eq!(order, Order::System(Wish::Join("open:Home".into())));
}

#[test]
fn the_network_in_use_and_wifi_that_is_off_cannot_be_joined() {
    let mut bar = bar();
    assert!(
        bar.choose(&Menu::Wifi, "tray.wifi.network.Atelier")
            .is_empty()
    );
    bar.act(Act::Wish(Wish::Wifi(false)));
    assert!(
        bar.choose(&Menu::Wifi, "tray.wifi.network.Harbor Cafe")
            .is_empty()
    );
}

#[test]
fn menus_of_things_that_are_gone_say_so() {
    let mut bar = bar();
    for news in [
        News::Network(None),
        News::Bluetooth(None),
        News::Sound(None),
        News::ProfileGone,
    ] {
        bar.hear(news);
    }
    let signs: Vec<&str> = bar.signs().iter().map(|sign| sign.id).collect();
    // The cup is always there, and the page says that nothing is known.
    assert_eq!(signs, ["taskbar.changes", "tray.awake", "taskbar.missed"]);
    assert_eq!(bar.changes(), Changes::Unavailable);
    assert_eq!(lines(&bar.menu(&Menu::Volume)), ["(Sound isn't running.)"]);
    assert_eq!(
        lines(&bar.menu(&Menu::Wifi))[0],
        "(The network isn't running.)"
    );
    assert_eq!(
        lines(&bar.menu(&Menu::Bluetooth))[0],
        "(Bluetooth isn't running.)"
    );
    assert_eq!(lines(&bar.menu(&Menu::Night))[1], "Off (off)");
    assert!(bar.act(Act::Wish(Wish::Night(Night::Warm))).len() == 1);
}

#[test]
fn a_slider_asks_once_at_a_time_and_ends_where_the_hand_did() {
    let mut bar = bar();
    let volume = |bar: &Taskbar| bar.system().sound.unwrap().volume;
    let (first, order) = one(bar.act(Act::Wish(Wish::Volume(50))));
    assert_eq!(order, Order::System(Wish::Volume(50)));
    for value in [45, 40, 30] {
        assert!(bar.act(Act::Wish(Wish::Volume(value))).is_empty());
        assert_eq!(volume(&bar), value, "the slider follows the hand");
    }
    // The sound server reports the first one.
    let mut sound = bar.system.sound.clone().unwrap();
    sound.volume = 50;
    bar.hear(News::Sound(Some(sound)));
    assert_eq!(volume(&bar), 30);
    let (second, order) = one(bar.hear(News::Answer(first, Ok(Reply::Done))));
    assert_eq!(order, Order::System(Wish::Volume(30)));
    assert_eq!(volume(&bar), 30);
    assert!(bar.hear(News::Answer(second, Ok(Reply::Done))).is_empty());
    assert_eq!(volume(&bar), 30);

    let (third, _) = one(bar.act(Act::Wish(Wish::Volume(90))));
    bar.act(Act::Wish(Wish::Volume(100)));
    bar.hear(News::Answer(third, no("gone")));
    assert_eq!(volume(&bar), 30, "a refused volume isn't shown");
}

#[test]
fn keys_change_the_sound_and_the_light() {
    let mut bar = bar();
    let (_, order) = one(bar.hear(News::Key(Key::Louder)));
    assert_eq!(order, Order::System(Wish::Volume(67)));
    // A key that is held is faster than the sound server.
    assert!(bar.hear(News::Key(Key::Louder)).is_empty());
    assert_eq!(bar.system().sound.unwrap().volume, 72);
    let (_, order) = one(bar.hear(News::Key(Key::Mute)));
    assert_eq!(order, Order::System(Wish::Mute(true)));

    assert!(
        bar.hear(News::Key(Key::Brighter)).is_empty(),
        "no screen can be changed"
    );
    bar.hear(News::Brightness(Some(80)));
    let (ticket, order) = one(bar.hear(News::Key(Key::Brighter)));
    assert_eq!(order, Order::System(Wish::Brightness(90)));
    assert!(bar.hear(News::Key(Key::Brighter)).is_empty());
    assert_eq!(bar.system().brightness, Some(100));
    let (ticket, order) = one(bar.hear(News::Answer(ticket, Ok(Reply::Done))));
    assert_eq!(order, Order::System(Wish::Brightness(100)));
    assert!(
        bar.hear(News::Answer(ticket, Ok(Reply::Done))).is_empty(),
        "it can't be brighter"
    );
    assert!(bar.hear(News::Key(Key::Brighter)).is_empty());

    bar.hear(News::Sound(None));
    assert!(bar.hear(News::Key(Key::Louder)).is_empty());
    assert_eq!(Key::named("brightness-up"), Some(Key::Brighter));

    // The kernel turns the radios, and Doma only says so. Twice would be as good as never.
    for key in ["show-wifi", "show-bluetooth", "show-radios", "touchpad-on"] {
        let key = Key::named(key).unwrap();
        assert!(bar.hear(News::Key(key)).is_empty());
    }
    // The power button asks. However often it is pressed, there is one question, and only an answer counts.
    let (_, order) = one(bar.hear(News::Key(Key::named("power-button").unwrap())));
    assert_eq!(order, Order::AtRisk);
    bar.act(Act::LeaveBy(How::Restart));
    assert!(bar.hear(News::Key(Key::Power)).is_empty());
    assert_eq!(bar.leaving().unwrap().how, How::Restart);
    bar.act(Act::Dismiss);
    bar.hear(News::Brightness(Some(40)));
    for (key, percent) in [(Key::Brightest, 100), (Key::Darkest, 5)] {
        let (ticket, order) = one(bar.hear(News::Key(key)));
        assert_eq!(order, Order::System(Wish::Brightness(percent)));
        bar.hear(News::Answer(ticket, Ok(Reply::Done)));
    }
}

#[test]
fn keys_for_the_brightness_go_all_the_way_in_steps() {
    let way = |from: u8, up: bool| -> Vec<u8> {
        std::iter::successors(Some(from), |now| next_brightness(*now, up)).collect()
    };
    assert_eq!(way(62, false), [62, 60, 50, 40, 30, 20, 10, 5]);
    // Where the kernel left it, too dark.
    assert_eq!(
        way(1, true),
        [1, 5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]
    );
}

#[test]
fn night_light_keeps_its_color_without_a_backlight() {
    let mut bar = bar();
    for (night, icon) in [
        (Night::Off, "tray-sun-2"),
        (Night::Warm, "tray-moon-2"),
        (Night::Warmer, "tray-moon-2"),
    ] {
        bar.hear(News::Night(night));
        let light = sign(&bar, "tray.night-light").unwrap();
        assert!(light.on);
        assert_eq!(light.icon, icon);
        assert_eq!(light.value, night.name());
    }
}

#[test]
fn a_laptop_has_the_brightness_above_the_night_light() {
    let mut bar = bar();
    let sign = |bar: &Taskbar| {
        let signs = bar.signs();
        let sign = signs.iter().find(|sign| sign.id == "tray.night-light");
        sign.map(|sign| format!("{} {} {}", sign.icon, sign.name, sign.value))
    };
    bar.hear(News::Night(Night::Off));
    assert_eq!(sign(&bar).unwrap(), "tray-sun-2 Night light Off");
    bar.hear(News::Brightness(Some(80)));
    assert_eq!(sign(&bar).unwrap(), "tray-sun-3 Brightness 80%");
    assert_eq!(
        lines(&bar.menu(&Menu::Night)),
        [
            "Brightness 80",
            "-",
            "(Night light)",
            "[x] Off",
            "Warm",
            "Warmer",
            "-",
            "Display settings…"
        ]
    );
    bar.hear(News::Night(Night::Warm));
    assert_eq!(
        sign(&bar).unwrap(),
        "tray-moon-3 Brightness 80%, night light warm"
    );
    // Two sliders at once don't get in each other's way.
    let (light, _) = one(bar.act(Act::Wish(Wish::Brightness(50))));
    let (sound, _) = one(bar.act(Act::Wish(Wish::Volume(50))));
    assert!(bar.act(Act::Wish(Wish::Brightness(40))).is_empty());
    assert!(bar.act(Act::Wish(Wish::Volume(40))).is_empty());
    let (_, order) = one(bar.hear(News::Answer(sound, Ok(Reply::Done))));
    assert_eq!(order, Order::System(Wish::Volume(40)));
    let (_, order) = one(bar.hear(News::Answer(light, Ok(Reply::Done))));
    assert_eq!(order, Order::System(Wish::Brightness(40)));
}

#[test]
fn the_sound_menu_is_that_of_the_mock() {
    let mut bar = bar();
    assert_eq!(
        lines(&bar.menu(&Menu::Volume)),
        [
            "Volume 62",
            "Mute",
            "-",
            "[x] Studio speaker",
            "Built-in sound",
            "-",
            "(Microphone)",
            "[x] Built-in microphone",
            "Headset",
            "-",
            "Volume Control…",
            "Sounds and Multimedia…",
        ]
    );
    let (_, order) = one(bar.choose(&Menu::Volume, "tray.volume.output.Built-in sound"));
    assert_eq!(order, Order::System(Wish::Output("2".into())));
    assert_eq!(
        lines(&bar.menu(&Menu::Volume))[3..5],
        ["[x] Built-in sound", "Studio speaker"],
        "the one in use comes first"
    );
    let (_, order) = one(bar.choose(&Menu::Volume, "tray.volume.input.Headset"));
    assert_eq!(order, Order::System(Wish::Input("4".into())));
    assert_eq!(
        lines(&bar.menu(&Menu::Volume))[7..9],
        ["[x] Headset", "Built-in microphone"]
    );
    // Two of the same kind have the same name.
    let mut sound = bar.system.sound.clone().unwrap();
    let twin = Output {
        id: "5".into(),
        ..sound.inputs[1].clone()
    };
    sound.inputs.push(Output {
        chosen: false,
        ..twin
    });
    bar.hear(News::Sound(Some(sound.clone())));
    let (_, order) = one(bar.choose(&Menu::Volume, "tray.volume.input.Headset.2"));
    assert_eq!(order, Order::System(Wish::Input("5".into())));
    // Without a microphone, there is nothing about one.
    sound.inputs.clear();
    bar.hear(News::Sound(Some(sound)));
    let menu = lines(&bar.menu(&Menu::Volume)).join("\n");
    assert!(!menu.contains("icrophone"), "{menu}");
}

#[test]
fn a_shared_window_shows_until_the_owner_stops_it() {
    let mut bar = bar();
    assert_eq!(bar.sharing(), None);
    let shared = |id: &str, app: &str, sees: &[&str]| doma_bus::types::Shared {
        id: id.into(),
        app: app.into(),
        sees: sees.iter().map(|name| (*name).to_owned()).collect(),
    };
    bar.hear(News::Sharing(vec![
        shared("/a", "Firefox", &["Notes"]),
        shared("/b", "", &["DP-1", "Home"]),
    ]));
    assert_eq!(bar.sharing().unwrap().value, "2 apps see your screen");
    let menu = bar.menu_of("tray.sharing").unwrap();
    let texts: Vec<String> = bar
        .menu(&menu)
        .into_iter()
        .map(|entry| entry.text)
        .collect();
    assert_eq!(
        texts,
        [
            "Firefox sees Notes",
            "Stop sharing",
            "",
            "An app sees 2 windows and displays",
            "Stop sharing"
        ]
    );
    let (_, order) = one(bar.choose(&menu, "tray.sharing.stop.2"));
    assert_eq!(order, Order::StopSharing("/b".into()));
    bar.hear(News::Sharing(vec![shared("/a", "Firefox", &["Notes"])]));
    assert_eq!(bar.sharing().unwrap().value, "Firefox sees Notes");
}

#[test]
fn night_light_is_a_change_of_the_profile() {
    let mut bar = bar();
    assert_eq!(
        lines(&bar.menu(&Menu::Night)),
        [
            "(Night light)",
            "Off",
            "[x] Warm",
            "Warmer",
            "-",
            "Display settings…"
        ]
    );
    // Its hours are on that tab of Display Properties.
    let (_, order) = one(bar.choose(&Menu::Night, "tray.night-light.settings"));
    assert!(
        format!("{order:?}").contains("doma:settings/display/night-light"),
        "{order:?}"
    );
    let (ticket, order) = one(bar.choose(&Menu::Night, "tray.night-light.off"));
    let Order::Apply(changes) = order else {
        panic!("{order:?}");
    };
    assert_eq!(
        serde_json::to_value(&changes).unwrap(),
        json!([{"do": "set", "key": "night-light.on", "value": false, "computers": "all"}])
    );
    assert_eq!(lines(&bar.menu(&Menu::Night))[1], "[x] Off");
    bar.hear(News::Answer(ticket, no("doma.toml:7: …")));
    assert_eq!(lines(&bar.menu(&Menu::Night))[2], "[x] Warm");
    assert!(
        bar.choose(&Menu::Night, "tray.night-light.warm").is_empty(),
        "nothing would change"
    );
}

fn visit(bar: &mut Taskbar) {
    bar.hear(News::Status(Box::new(Status {
        visiting: Some(Version {
            id: "abc".into(),
            message: "Firefox and printing".into(),
            computer: "desktop".into(),
            time: String::new(),
            current: true,
            reach: Reach::RightAway,
            local: false,
        }),
        ..Status::default()
    })));
}

#[test]
fn on_a_visit_a_change_first_asks_to_keep_the_version() {
    let mut bar = bar();
    visit(&mut bar);
    assert!(bar.act(Act::Wish(Wish::Night(Night::Off))).is_empty());
    let question = bar.question().unwrap();
    assert_eq!(question.title, "Keep this version?");
    assert_eq!(
        question.text,
        "You are looking at an earlier version, “Firefox and printing”."
    );
    bar.act(Act::Dismiss);
    assert_eq!(bar.question(), None);
    assert!(bar.act(Act::KeepVersion).is_empty(), "the question is gone");

    bar.act(Act::Wish(Wish::Night(Night::Off)));
    let (ticket, order) = one(bar.act(Act::KeepVersion));
    assert_eq!(order, Order::KeepVersion);
    assert_eq!(bar.question(), None);
    let (_, order) = one(bar.hear(News::Answer(ticket, Ok(Reply::Done))));
    assert!(matches!(order, Order::Apply(_)), "{order:?}");
}

#[test]
fn a_version_that_cannot_be_kept_changes_nothing() {
    let mut bar = bar();
    visit(&mut bar);
    bar.act(Act::Wish(Wish::Night(Night::Off)));
    let (ticket, _) = one(bar.act(Act::KeepVersion));
    let (_, order) = one(bar.hear(News::Answer(ticket, no("The disk is full."))));
    assert!(matches!(order, Order::Tell { .. }));
    assert_eq!(bar.system().night, Some(Night::Warm));
}

fn at_risk(folders: &[&str]) -> Result<Reply, Refusal> {
    Ok(Reply::AtRisk(folders.iter().map(|f| (*f).into()).collect()))
}

/// The dialog before a restart, as soon as it is known what would be gone.
fn leaving(bar: &mut Taskbar, answer: Result<Reply, Refusal>) -> Leaving {
    let (ticket, order) = one(bar.choose(&Menu::Start, "menu.shut-down"));
    assert_eq!(order, Order::AtRisk);
    assert!(bar.hear(News::Answer(ticket, answer)).is_empty());
    bar.leaving().unwrap().clone()
}

fn leave(how: How, anyway: bool) -> Order {
    Order::Leave { how, anyway }
}

#[test]
fn a_restart_with_nothing_to_lose_says_nothing_more() {
    let mut bar = bar();
    let dialog = leaving(&mut bar, at_risk(&[]));
    assert_eq!(dialog.how, How::ShutDown);
    assert_eq!(dialog.risk.words(), None);
    assert!(bar.act(Act::LeaveBy(How::Restart)).is_empty());
    assert_eq!(one(bar.act(Act::Leave)).1, leave(How::Restart, false));
    assert_eq!(bar.leaving(), None);
    assert!(bar.act(Act::Leave).is_empty(), "once is enough");
}

#[test]
fn a_restart_shows_what_would_be_gone() {
    let mut bar = bar();
    let dialog = leaving(&mut bar, at_risk(&["~/Renders", "~/Scratch"]));
    let (title, more) = dialog.risk.words().unwrap();
    assert_eq!(title, "These will be gone after the next restart:");
    assert!(more.starts_with("Renders, Scratch\n"), "{more}");
    let (_, order) = one(bar.act(Act::ShowFiles));
    assert_eq!(
        order,
        Order::Open {
            app: "explorer".into(),
            files: vec![]
        }
    );
    assert_eq!(bar.leaving(), None);
}

#[test]
fn folders_with_the_same_name_are_told_apart_and_many_are_counted() {
    let of = |folders: &[&str]| {
        folder_names(&folders.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>())
    };
    assert_eq!(of(&["~/a/tmp", "~/b/tmp", "~/c"]), "~/a/tmp, ~/b/tmp, c");
    assert_eq!(
        of(&["~/.strange", "~/", "~/Scratch"]),
        "Scratch, files right in Home, .strange (of an app)"
    );
    let many: Vec<String> = (0..20).map(|n| format!("~/f{n}")).collect();
    assert!(folder_names(&many).ends_with("f7, and 12 more folders"));
}

#[test]
fn one_click_keeps_what_would_be_gone_or_stops_the_warning() {
    let mut bar = bar();
    let all = ["~/", "~/.strange", "~/Scratch"];
    let dialog = leaving(&mut bar, at_risk(&all));
    assert_eq!(dialog.risk.folders(), ["~/.strange", "~/Scratch"]);
    let (ticket, order) = one(bar.act(Act::KeepRisky));
    // An older service sends a marker here. Never add a rule for all of Home.
    assert_eq!(
        order,
        Order::Keep(vec!["~/.strange".into(), "~/Scratch".into()])
    );
    assert!(bar.act(Act::KeepRisky).is_empty(), "once is enough");
    let (ticket, order) = one(bar.hear(News::Answer(ticket, Ok(Reply::Done))));
    assert_eq!(order, Order::AtRisk);
    bar.hear(News::Answer(ticket, at_risk(&["~/"])));
    let (_, more) = bar.leaving().unwrap().risk.words().unwrap();
    assert!(more.ends_with("move it into a folder that is kept, such as Documents."));

    let (ticket, order) = one(bar.act(Act::LetGoRisky));
    assert_eq!(order, Order::LetGo(vec!["~/".into()]));
    let (ticket, _) = one(bar.hear(News::Answer(ticket, Ok(Reply::Done))));
    bar.hear(News::Answer(ticket, at_risk(&[])));
    assert_eq!(bar.leaving().unwrap().risk, Risk::Nothing);

    // What didn't work is said, and the dialog goes on.
    bar.act(Act::Dismiss);
    leaving(&mut bar, at_risk(&["~/Scratch"]));
    let (ticket, _) = one(bar.act(Act::KeepRisky));
    let sent = bar.hear(News::Answer(ticket, no("The disk is full.")));
    assert_eq!(sent[0].order, Order::AtRisk);
    assert!(matches!(sent[1].order, Order::Tell { .. }));
}

#[test]
fn a_late_answer_to_a_restart_is_shown_as_such() {
    let mut bar = bar();
    let (ticket, _) = one(bar.act(Act::AskToLeave));
    let words = |bar: &Taskbar| bar.leaving().unwrap().risk.words().unwrap().0;
    assert_eq!(words(&bar), "Looking for new files that would be gone…");
    // The owner has changed their mind, and then the answer comes. It doesn't count for the next time either.
    bar.act(Act::Dismiss);
    assert!(bar.hear(News::Answer(ticket, at_risk(&[]))).is_empty());
    assert_eq!(bar.leaving(), None);
    let (first, _) = one(bar.act(Act::AskToLeave));
    bar.act(Act::Dismiss);
    bar.act(Act::AskToLeave);
    bar.hear(News::Answer(first, at_risk(&[])));
    assert_eq!(words(&bar), "Looking for new files that would be gone…");
}

#[test]
fn without_the_profile_service_the_owner_can_still_restart() {
    let mut bar = bar();
    let dialog = leaving(&mut bar, no("It isn't running."));
    assert_eq!(
        dialog.risk.words().unwrap().0,
        "Doma can't say which folders have new files."
    );
    assert_eq!(
        one(bar.act(Act::Leave)).1,
        leave(How::ShutDown, false),
        "a program that asks to wait is still heard"
    );
}

#[test]
fn a_program_that_asks_to_wait_is_named_and_can_be_overruled() {
    let mut bar = bar();
    leaving(&mut bar, at_risk(&[]));
    bar.act(Act::LeaveBy(How::Restart));
    let (ticket, _) = one(bar.act(Act::Leave));
    let busy = Refusal {
        busy: true,
        text: "Blender asks to wait: rendering.".into(),
    };
    bar.hear(News::Answer(ticket, Err(busy)));
    let question = bar.question().unwrap();
    assert_eq!(question.text, "Blender asks to wait: rendering.");
    assert_eq!(question.buttons[0].text, "Restart anyway");
    let (ticket, order) = one(bar.act(question.buttons[0].act.clone()));
    assert_eq!(order, leave(How::Restart, true));
    bar.hear(News::Answer(
        ticket,
        no("Your account isn't allowed to restart this computer."),
    ));
    let question = bar.question().unwrap();
    assert_eq!(question.buttons.len(), 1);
    assert_eq!(question.buttons[0].id, "alert.ok");
}

fn item(key: &str, id: &str, status: ItemStatus) -> Item {
    Item {
        key: key.into(),
        id: id.into(),
        preference: format!("app.{id}"),
        name: id.into(),
        hint: String::new(),
        status,
        telegram_muted: false,
        picture: Picture::Icon(Icon::look("app")),
        only_menu: false,
        menu: vec![
            ItemEntry {
                id: 1,
                text: "Show".into(),
                enabled: true,
                ..ItemEntry::default()
            },
            ItemEntry {
                separator: true,
                ..ItemEntry::default()
            },
            ItemEntry {
                id: 2,
                text: "Status".into(),
                enabled: true,
                children: vec![ItemEntry {
                    id: 3,
                    text: "Away".into(),
                    enabled: true,
                    checked: Some(true),
                    radio: true,
                    ..ItemEntry::default()
                }],
                ..ItemEntry::default()
            },
        ],
    }
}

#[test]
fn only_a_known_telegram_tooltip_gives_a_count() {
    let mut icon = item("one", "telegramdesktop", ItemStatus::Active);
    for hint in [
        "",
        "New message",
        "Telegram Desktop (..3)",
        "Telegram Desktop (+3)",
        "Telegram Desktop (99999999999)",
    ] {
        icon.hint = hint.into();
        assert_eq!(icon.telegram_unread(), None, "{hint}");
    }
    icon.id = "other".into();
    icon.hint = "Telegram Desktop (128)".into();
    assert_eq!(icon.telegram_unread(), None);
}

#[test]
fn icons_of_other_apps_have_a_place_and_their_menu() {
    let mut bar = bar();
    bar.hear(News::Items(vec![
        item(":1.5/a", "signal", ItemStatus::Active),
        item(":1.6/a", "quiet", ItemStatus::Passive),
        item(":1.7/a", "signal", ItemStatus::NeedsAttention),
    ]));
    let ids: Vec<_> = bar.items().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["tray.item.signal", "tray.item.signal-2"]);
    let menu = bar.menu_of("tray.item.signal-2").unwrap();
    assert_eq!(menu, Menu::Item(":1.7/a".into()));
    let entries = bar.menu(&menu);
    assert_eq!(lines(&entries), ["Show", "-", "Status"]);
    assert_eq!(lines(&entries[2].children), ["[x] Away"]);
    assert_eq!(
        one(bar.choose(&menu, "tray.entry.3")).1,
        Order::Item(":1.7/a".into(), ItemUse::Choose(3))
    );
    assert!(
        bar.choose(&menu, "tray.entry.2").is_empty(),
        "it only leads to others"
    );

    // The app quits while its menu is open.
    bar.hear(News::Items(vec![]));
    assert!(bar.menu(&menu).is_empty());
    assert!(bar.choose(&menu, "tray.entry.1").is_empty());
}

/// What the sign for notifications says: its name, and how many are new.
fn missed_sign(bar: &Taskbar) -> Option<String> {
    let sign = bar
        .signs()
        .into_iter()
        .find(|sign| sign.id == "taskbar.missed")?;
    Some(format!("{}: {}", sign.name, sign.value))
}

fn missed(id: u32, title: &str, new: bool) -> Missed {
    Missed {
        id,
        app: "Thunderbird".into(),
        title: title.into(),
        text: "See you\nat eight".into(),
        time: "2026-12-24T12:40:00Z".into(),
        new,
        opens: true,
        ..Missed::default()
    }
}

#[test]
fn the_hammer_counts_every_job_and_stays_at_zero_until_turned_off() {
    let mut bar = bar();
    let hammer = |bar: &Taskbar| bar.signs().into_iter().find(|s| s.id == "tray.builds");
    assert!(hammer(&bar).is_none());
    for count in [0, 1, 2, 99, 100, 105, 0] {
        let jobs = (0..count)
            .map(|id| tray::Build {
                id: id.to_string(),
                project: "Project".into(),
                command: "cargo check".into(),
                stage: String::new(),
                progress: None,
                queued: id > 0,
            })
            .collect();
        bar.hear(News::Builds(Some(jobs)));
        let sign = hammer(&bar).unwrap();
        assert_eq!(sign.number, Some(count.to_string()));
        if count == 2 {
            assert_eq!(sign.value, "1 running, 1 queued");
        }
    }
    bar.hear(News::Builds(None));
    assert!(hammer(&bar).is_none());
}

#[test]
fn the_bell_shows_the_whole_unread_count_even_at_zero() {
    let mut bar = bar();
    for count in [0, 4, 27, 99, 100, 105] {
        let notices = (0..count)
            .map(|id| Missed {
                shown: id < 5,
                ..missed(id + 1, "Message", true)
            })
            .collect();
        bar.hear(News::Missed(notices));
        let bell = bar.missed_sign();
        assert_eq!(bell.number, Some(count.to_string()));
        assert_eq!(bell.value, count.to_string());
        assert_eq!(bell.hint, format!("Notification Center ({count} unread)"));
    }
    bar.choose(&Menu::Missed, "taskbar.missed.read");
    assert_eq!(bar.missed_sign().number.as_deref(), Some("0"));
    assert_eq!(bar.missed_sign().icon, "notifications-read");
    bar.hear(News::Missed(vec![
        missed(1, "Mail", true),
        missed(2, "Mail", true),
    ]));
    bar.choose(&Menu::Missed, "taskbar.missed.1");
    assert_eq!(bar.missed_sign().number.as_deref(), Some("1"));
    bar.choose(&Menu::Missed, "taskbar.missed.2.close");
    assert_eq!(bar.missed_sign().number.as_deref(), Some("0"));
    bar.hear(News::Missed(vec![missed(3, "Mail", true)]));
    bar.choose(&Menu::Missed, "taskbar.missed.clear");
    assert_eq!(bar.missed_sign().number.as_deref(), Some("0"));
}

#[test]
fn notification_center_only_marks_the_chosen_message() {
    let mut bar = bar();
    assert_eq!(missed_sign(&bar), Some("Notification Center: 0".into()));
    bar.hear(News::Missed(vec![
        missed(4, "Mail from Ben", true),
        missed(2, "", false),
    ]));
    assert_eq!(missed_sign(&bar), Some("1 unread: 1".into()));
    assert!(bar.opened(&Menu::Missed).is_empty());
    let entries = bar.menu(&Menu::Missed);
    assert_eq!(entries[0].text, "Mail from Ben");
    assert_eq!(
        entries[0].kind,
        Kind::Message {
            text: "See you at eight".into(),
            when: "13:40".into(),
            new: true,
            open: false,
        }
    );
    assert_eq!(
        entries[1].text, "Thunderbird",
        "one without a title has the app's name"
    );
    assert!(bar.closed(&Menu::Missed).is_empty());
    assert_eq!(missed_sign(&bar), Some("1 unread: 1".into()));
    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.4")).1,
        Order::MarkRead(vec![4])
    );
    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.4.open")).1,
        Order::AnswerMissed(4, String::new())
    );
    assert_eq!(missed_sign(&bar), Some("2 notifications: 0".into()));
    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.clear")).1,
        Order::ForgetMissed(vec![4, 2])
    );
    assert_eq!(missed_sign(&bar), Some("Notification Center: 0".into()));
}

#[test]
fn notification_center_shows_the_full_text_without_an_action() {
    let mut bar = bar();
    let text = format!(
        "{}\nThe code for the shed is 4711.",
        "Backup of Home. ".repeat(28)
    );
    let mut from_a_script = missed(7, "Backup", true);
    (from_a_script.text, from_a_script.opens) = (text.clone(), false);
    bar.hear(News::Missed(vec![from_a_script, missed(4, "Mail", false)]));
    let kind = |bar: &Taskbar| bar.menu(&Menu::Missed)[0].kind.clone();
    assert!(matches!(kind(&bar), Kind::Message { open: false, .. }));

    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.7")).1,
        Order::MarkRead(vec![7])
    );
    assert!(matches!(kind(&bar), Kind::Message { open: true, text: all, .. } if all == text));
    let names = |bar: &Taskbar| -> Vec<String> {
        let children = &bar.menu(&Menu::Missed)[0].children;
        children.iter().map(|entry| entry.text.clone()).collect()
    };
    assert_eq!(names(&bar), ["Dismiss"]);
    assert!(bar.choose(&Menu::Missed, "taskbar.missed.7").is_empty());
    bar.closed(&Menu::Missed);
    assert!(matches!(kind(&bar), Kind::Message { open: false, .. }));

    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.7.close")).1,
        Order::ForgetMissed(vec![7])
    );
    assert_eq!(missed_sign(&bar), Some("1 notification: 0".into()));
}

#[test]
fn notification_center_shows_live_actions_only_on_the_selection() {
    let mut bar = bar();
    let mut mail = missed(4, "Mail", true);
    mail.buttons = vec![MissedButton {
        key: "reply".into(),
        text: "Reply".into(),
    }];
    bar.hear(News::Missed(vec![mail]));
    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.4")).1,
        Order::MarkRead(vec![4])
    );
    let names: Vec<String> = bar.menu(&Menu::Missed)[0]
        .children
        .iter()
        .map(|entry| entry.text.clone())
        .collect();
    assert_eq!(names, ["Open", "Reply", "Dismiss"]);
    assert_eq!(
        one(bar.choose(&Menu::Missed, "taskbar.missed.4.action.reply")).1,
        Order::AnswerMissed(4, "reply".into())
    );
    assert_eq!(missed_sign(&bar), Some("1 notification: 0".into()));
}

#[test]
fn what_is_on_the_screen_is_on_the_list_as_well() {
    let mut bar = bar();
    let mut shown = missed(9, "The disk is full", false);
    shown.shown = true;
    bar.hear(News::Missed(vec![shown]));
    assert_eq!(missed_sign(&bar), Some("1 notification: 0".into()));
    assert_eq!(bar.menu(&Menu::Missed)[0].text, "The disk is full");
}

#[test]
fn a_shortcut_gives_the_keyboard_and_takes_it_back() {
    let mut bar = bar();
    bar.hear(News::Called);
    assert!(bar.is_by_key());
    bar.hear(News::Called);
    assert!(!bar.is_by_key(), "the same key gives the keyboard back");

    // So does another window that comes to the front, but not one that was there.
    let window = |id: u64| Window {
        id,
        active: true,
        ..Window::default()
    };
    bar.hear(News::Windows(vec![window(1)]));
    bar.hear(News::Called);
    bar.hear(News::Windows(vec![window(1)]));
    assert!(bar.is_by_key());
    bar.hear(News::Windows(vec![window(2)]));
    assert!(!bar.is_by_key());
}

#[test]
fn a_new_system_may_have_new_apps() {
    let mut bar = bar();
    let job = |kind: &str, state| {
        News::Job(Box::new(Job {
            id: "job-1".into(),
            kind: kind.into(),
            about: None,
            state,
            text: String::new(),
            percent: None,
            error: None,
            code: None,
            result: None,
        }))
    };
    for kind in ["activate", "apps"] {
        assert!(bar.hear(job(kind, JobState::Running)).is_empty());
        assert_eq!(one(bar.hear(job(kind, JobState::Done))).1, Order::ReadApps);
    }
    assert!(bar.hear(job("push", JobState::Done)).is_empty());
}

#[test]
fn a_menu_that_opens_gets_fresh_news() {
    let mut bar = bar();
    assert_eq!(one(bar.opened(&Menu::Wifi)).1, Order::LookForNetworks);
    assert_eq!(one(bar.opened(&Menu::Start)).1, Order::ReadApps);
    bar.act(Act::Wish(Wish::Wifi(false)));
    assert!(
        bar.opened(&Menu::Wifi).is_empty(),
        "there is nothing to look for"
    );
}

#[test]
fn text_from_outside_is_one_line() {
    assert_eq!(plain("  a\tb\n\nc\u{0}\u{202e}d ", 10), "a b c d");
    assert_eq!(plain("abcdef", 3), "abc…");
    assert_eq!(plain("abc", 3), "abc");
    assert_eq!(plain("äöüß", 2), "äö…");
}

/// What a click in the menu of an app or a folder does to the profile: `blender = Work`, and nothing after the sign for
/// where Doma puts it.
#[track_caller]
fn places(sent: Vec<Sent>) -> Vec<String> {
    let (_, Order::Apply(changes)) = one(sent) else {
        panic!("the profile stays as it is");
    };
    let changes = changes.into_iter().map(|change| match change {
        Change::Set { key, value, .. } => format!("{key} = {}", value.as_str().unwrap()),
        Change::Unset { key, .. } => format!("{key} ="),
        other => panic!("{other:?}"),
    });
    changes.collect()
}

#[test]
fn an_app_goes_into_a_folder_that_its_owner_makes() {
    let mut bar = bar();
    let about = |bar: &Taskbar, id: &str| {
        let menu = bar.menu(&Menu::Start);
        lines(&Entry::find(&menu, id).unwrap().more)
    };
    let to = |bar: &Taskbar, app: &str| {
        let menu = bar.menu(&Menu::Start);
        lines(
            &Entry::find(&menu, &format!("menu.{app}.move"))
                .unwrap()
                .children,
        )
    };
    assert_eq!(
        about(&bar, "menu.firefox"),
        [
            "Open",
            "Unpin from taskbar",
            "-",
            "Move to",
            "-",
            "Open in Explorer",
            "Properties"
        ]
    );
    assert_eq!(
        to(&bar, "firefox"),
        ["[x] Programs", "Games", "System apps", "-", "New folder…"]
    );
    assert!(about(&bar, "menu.folder.System apps").is_empty());

    // The dialog asks for a name.
    assert!(
        bar.choose(&Menu::Start, "menu.firefox.new-folder")
            .is_empty()
    );
    assert!(bar.question().is_none());
    assert_eq!(bar.naming().unwrap().others, ["Games", "System apps"]);
    assert!(bar.act(Act::NameDone).is_empty(), "it has no name yet");
    bar.act(Act::Name("Work".into()));
    let sent = bar.act(Act::NameDone);
    assert_eq!(places(sent), ["start-menu.firefox = Work"]);
    assert!(bar.naming().is_none());

    let here = [("firefox", "Work"), ("terminal", "Work/Tools")];
    let here = here.map(|(app, path)| (app.to_owned(), path.to_owned()));
    bar.hear(News::Places(here.into()));
    let menu = bar.menu(&Menu::Start);
    assert_eq!(
        lines(programs(&menu)),
        ["Games", "System apps", "Work", "Text Editor"]
    );
    assert_eq!(
        to(&bar, "firefox"),
        [
            "Programs",
            "Games",
            "System apps",
            "[x] Work",
            "Work › Tools",
            "-",
            "New folder…",
            "Let Doma decide",
        ]
    );
    let sent = bar.choose(&Menu::Start, "menu.editor.to.Work/Tools");
    assert_eq!(places(sent), ["start-menu.editor = Work/Tools"]);
    let sent = bar.choose(&Menu::Start, "menu.firefox.to.");
    assert_eq!(places(sent), ["start-menu.firefox = "]);
    let sent = bar.choose(&Menu::Start, "menu.firefox.unset");
    assert_eq!(places(sent), ["start-menu.firefox ="]);
    let sent = bar.choose(&Menu::Start, "menu.folder.Work.remove");
    assert_eq!(
        places(sent),
        ["start-menu.firefox =", "start-menu.terminal ="]
    );

    // The power button comes before a name.
    bar.choose(&Menu::Start, "menu.folder.Work/Tools.rename");
    bar.hear(News::Key(Key::Power));
    assert!(bar.naming().is_none() && bar.leaving().is_some());
    bar.act(Act::Dismiss);
    bar.choose(&Menu::Start, "menu.folder.Work/Tools.rename");
    assert_eq!(bar.naming().unwrap().name, "Tools");
    bar.act(Act::Name("Gear".into()));
    let (ticket, order) = one(bar.act(Act::NameDone));
    assert!(matches!(order, Order::Apply(_)));
    let (_, order) = one(bar.hear(News::Answer(ticket, no("The disk is full."))));
    assert_eq!(
        order,
        Order::Tell {
            title: "The Start menu didn't change".into(),
            text: "The disk is full.".into()
        }
    );
}

#[test]
fn a_drive_to_install_from_offers_that_first() {
    let mut bar = bar();
    assert_eq!(bar.menu(&Menu::Start)[0].text, "Software");
    bar.hear(News::Apps(Catalog::new(vec![]).on_a_drive(true)));
    assert_eq!(bar.menu(&Menu::Start)[0].text, "Install Doma");
    let (_, order) = one(bar.choose(&Menu::Start, "menu.installer"));
    assert!(matches!(order, Order::Open { app, .. } if app == "installer"));
}

#[test]
fn more_apps_than_fit_are_in_menus_of_their_own() {
    let mut bar = bar();
    let app = |n: u32| App {
        id: format!("app{n}"),
        name: format!("{}pp {n}", char::from_u32('A' as u32 + n / 3).unwrap()),
        icon: Icon::look("app"),
        class: None,
        hidden: false,
        kind: None,
        group: None,
    };
    let count = |bar: &Taskbar| programs(&bar.menu(&Menu::Start)).len();
    // Above them are the two folders with Doma's own.
    bar.hear(News::Apps(Catalog::new((0..30).map(app).collect())));
    let shows = |height| News::Displays(Area::new(0.0, 0.0, 1440.0, height), Together::default());
    bar.hear(shows(900.0));
    assert_eq!(count(&bar), 2 + 30);
    bar.hear(shows(600.0));
    assert_eq!(count(&bar), 2 + 2);
    let parts = |folder: &Entry| -> Vec<(String, usize)> {
        let parts = folder.children.iter();
        let parts = parts.filter(|entry| entry.id.starts_with("menu.part."));
        parts
            .map(|entry| (entry.text.clone(), entry.children.len()))
            .collect()
    };
    let three = [("A – G", 20), ("G – N", 20), ("N – T", 20)].map(|(a, b)| (a.to_owned(), b));
    bar.hear(News::Apps(Catalog::new((0..60).map(app).collect())));
    assert_eq!(
        parts(Entry::find(&bar.menu(&Menu::Start), "menu.apps").unwrap()),
        three
    );
    // In a folder it is the same.
    let papers = (0..60).map(|n| App {
        group: Some(Group::Office),
        ..app(n)
    });
    bar.hear(News::Apps(Catalog::new(papers.collect())));
    let menu = bar.menu(&Menu::Start);
    let folder = Entry::find(&menu, "menu.folder.Office").unwrap();
    assert_eq!((programs(&menu).len(), parts(folder)), (3, three.into()));
    assert!(matches!(
        one(bar.choose(&Menu::Start, "menu.app59")).1,
        Order::Open { app, .. } if app == "app59"
    ));
}

#[test]
fn files_outside_of_folders_have_words_of_their_own() {
    let names = |all: &[&str]| folder_names(&all.iter().map(|f| (*f).into()).collect::<Vec<_>>());
    assert_eq!(names(&["~/", "~/Scratch"]), "Scratch, files right in Home");
    assert_eq!(names(&["~/"]), "files right in Home");
}

#[test]
fn a_missed_notification_has_the_icon_of_its_app() {
    let mut bar = bar();
    let from = |id: u32, app: &str| Missed {
        id,
        app: app.into(),
        title: "Hello".into(),
        time: "2026-12-24T11:20:00Z".into(),
        ..Missed::default()
    };
    bar.hear(News::Missed(vec![
        from(1, "Doma"),
        from(2, "Thunderbird"),
        from(3, "Nobody Knows"),
    ]));
    let icons: Vec<_> = bar
        .menu(&Menu::Missed)
        .into_iter()
        .filter_map(|entry| entry.icon)
        .collect();
    assert_eq!(
        icons,
        [
            Icon::look("doma"),
            Icon::look("thunderbird"),
            Icon::look("app")
        ]
    );
}

/// Connected, with a computer, a phone, and a server that offers itself as an exit node.
fn tailscale() -> Tailscale {
    let device = |name: &str, last: u8, ssh: bool| Peer {
        name: name.into(),
        full_name: format!("{name}.olive-heron.ts.net"),
        address: format!("100.92.14.{last}"),
        ssh: ssh.then(|| format!("{name}.olive-heron.ts.net")),
    };
    Tailscale {
        link: Link::On,
        devices: vec![
            device("desktop", 2, true),
            device("harbor", 5, true),
            device("pixel", 4, false),
        ],
        exits: vec![("n-harbor".into(), "harbor".into())],
        exit: None,
    }
}

fn with_tailscale() -> Taskbar {
    let mut bar = bar();
    bar.hear(News::Tailscale(Some(tailscale())));
    bar
}

fn sign(bar: &Taskbar, id: &str) -> Option<Sign> {
    bar.signs().into_iter().find(|sign| sign.id == id)
}

#[test]
fn tailscale_has_a_sign_with_the_devices_and_the_exit_node() {
    let mut bar = with_tailscale();
    assert_eq!(
        lines(&bar.menu(&Menu::Tailscale)),
        [
            "[x] Tailscale",
            "-",
            "(Online)",
            "desktop",
            "harbor",
            "pixel",
            "-",
            "(Exit node)",
            "[x] None",
            "harbor",
            "-",
            "Tailscale settings…",
        ]
    );
    let choose = |bar: &mut Taskbar, id: &str| one(bar.choose(&Menu::Tailscale, id));
    let (_, order) = choose(&mut bar, "tray.tailscale.device.desktop.copy-address");
    assert_eq!(order, Order::Copy("100.92.14.2".into()));
    let (_, order) = choose(&mut bar, "tray.tailscale.device.pixel.copy-name");
    assert_eq!(order, Order::Copy("pixel.olive-heron.ts.net".into()));
    let (_, order) = choose(&mut bar, "tray.tailscale.device.desktop.ssh");
    assert_eq!(order, Order::Ssh("desktop.olive-heron.ts.net".into()));
    let entries = bar.menu(&Menu::Tailscale);
    assert!(Entry::find(&entries, "tray.tailscale.device.pixel.ssh").is_none());

    let shown = |bar: &Taskbar| {
        let sign = sign(bar, "tray.tailscale").unwrap();
        (sign.value, sign.on, sign.badge)
    };
    assert_eq!(shown(&bar), ("Connected".into(), true, None));
    let (ticket, order) = choose(&mut bar, "tray.tailscale.exit.harbor");
    assert_eq!(order, Order::System(Wish::Exit(Some("n-harbor".into()))));
    let through = ("Internet through harbor".into(), true, Some("badge-exit"));
    assert_eq!(shown(&bar), through, "before anyone has answered");
    bar.hear(News::Answer(ticket, Ok(Reply::Done)));
    assert_eq!(shown(&bar), through);
    // It is switched off, and its device goes offline.
    bar.hear(News::Tailscale(Some(Tailscale {
        exits: vec![],
        exit: Some(Exit {
            id: "n-harbor".into(),
            name: "harbor".into(),
            works: false,
        }),
        ..tailscale()
    })));
    let (words, _, badge) = shown(&bar);
    assert_eq!(words, "No internet, because harbor can't be reached");
    assert_eq!(badge, Some("badge-problem"));
    let (_, order) = choose(&mut bar, "tray.tailscale.exit.none");
    assert_eq!(order, Order::System(Wish::Exit(None)));

    let (ticket, order) = choose(&mut bar, "tray.tailscale.on");
    assert_eq!(order, Order::System(Wish::Tailscale(false)));
    assert_eq!(shown(&bar), ("Not connected".into(), false, None));
    let (_, order) = one(bar.hear(News::Answer(ticket, no("It didn't answer."))));
    assert_eq!(
        order,
        Order::Tell {
            title: "Tailscale didn't disconnect".into(),
            text: "It didn't answer.".into()
        }
    );
    bar.hear(News::Tailscale(None));
    assert!(sign(&bar, "tray.tailscale").is_none());
}

#[test]
fn tailscale_says_what_is_missing_and_settings_does_it() {
    let mut bar = with_tailscale();
    for (link, expected) in [
        (Link::SignedOut, vec!["Sign in…"]),
        (Link::SigningIn, vec!["(Waiting for your browser)"]),
        (Link::Approval, vec!["(Waiting for approval)"]),
        (
            Link::Expired,
            vec!["(Your sign-in has run out)", "Sign in again…"],
        ),
        (Link::Off, vec!["Tailscale"]),
    ] {
        bar.hear(News::Tailscale(Some(Tailscale {
            link,
            ..Tailscale::default()
        })));
        let entries = lines(&bar.menu(&Menu::Tailscale));
        assert_eq!(entries[..expected.len()], expected, "{link:?}");
        assert_eq!(entries[expected.len()..], ["-", "Tailscale settings…"]);
        assert!(!sign(&bar, "tray.tailscale").unwrap().on);
    }
    let (_, order) = one(bar.choose(&Menu::Tailscale, "tray.tailscale.settings"));
    assert!(matches!(order, Order::Open { files, .. } if files == ["doma:settings/tailscale"]));
}

#[test]
fn an_app_that_doesnt_answer_is_ended_after_a_question() {
    let mut bar = bar();
    let stuck = |silent| Window {
        silent,
        pid: Some(4123),
        title: "Tram timetable".into(),
        app: "org.mozilla.firefox".into(),
        ..Window {
            id: 7,
            ..Window::default()
        }
    };
    bar.hear(News::Window(stuck(true)));
    let rows = bar.rows();
    let row = rows.iter().find(|row| row.id == 7).unwrap();
    assert_eq!(row.title, "Tram timetable (Not responding)");
    assert_eq!(bar.question(), None, "nobody wants to close it");

    bar.hear(News::WantsEnd(7));
    let question = bar.question().unwrap();
    assert_eq!(question.text, "Firefox isn't responding. End it now?");
    // It has come back, so there is nothing to ask any more.
    bar.hear(News::Window(stuck(false)));
    assert_eq!(bar.question(), None);

    bar.hear(News::Window(stuck(true)));
    bar.hear(News::WantsEnd(7));
    bar.act(Act::Dismiss);
    assert_eq!(bar.question(), None);
    bar.hear(News::WantsEnd(7));
    assert_eq!(one(bar.act(Act::EndSilent)).1, Order::End(4123));
    assert_eq!(bar.question(), None);
}

#[test]
fn ctrl_alt_del_opens_a_box_and_signing_out_asks_first() {
    let mut bar = bar();
    assert!(
        bar.hear(News::Key(Key::named("ctrl-alt-del").unwrap()))
            .is_empty()
    );
    assert!(bar.has_box());
    // Shutting down has the question of the Start menu.
    let (_, order) = one(bar.act(Act::AskToLeave));
    assert_eq!(order, Order::AtRisk);
    assert!(!bar.has_box() && bar.leaving().is_some());
    // The box comes instead of any other question. The person can take that back.
    bar.hear(News::Key(Key::Box));
    assert!(bar.has_box());

    bar.act(Act::AskToSignOut);
    assert_eq!(bar.question().unwrap().text, "Sign out now?");
    let (_, order) = one(bar.act(Act::LeaveAnyway(How::SignOut)));
    assert_eq!(
        order,
        Order::Leave {
            how: How::SignOut,
            anyway: false
        }
    );
    // From here on, nothing helps any more.
    bar.hear(News::Key(Key::Box));
    assert!(!bar.has_box());
}

#[test]
fn the_empty_taskbar_has_a_menu() {
    let mut bar = bar();
    let menu = bar.menu_of("taskbar").unwrap();
    let ids: Vec<String> = bar.menu(&menu).into_iter().map(|entry| entry.id).collect();
    let ids: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty())
        .collect();
    assert_eq!(
        ids,
        [
            "menu.tasks",
            "menu.show-desktop",
            "menu.tray-icons",
            "taskbar.clock.adjust"
        ]
    );
    assert_eq!(
        one(bar.choose(&menu, "menu.tray-icons")).1,
        Order::Open {
            app: "settings".into(),
            files: vec!["doma:settings/tray-icons".into()],
        }
    );
}

#[test]
fn the_cup_keeps_the_computer_awake_for_a_time_or_until_somebody_turns_it_off() {
    let mut bar = bar();
    let hint = |bar: &Taskbar| sign(bar, "tray.awake").unwrap().hint;
    let menu = bar.menu_of("tray.awake").unwrap();
    let marked = |bar: &Taskbar| {
        let lines = lines(&bar.menu(&menu)).into_iter();
        Vec::from_iter(lines.filter(|line| line.starts_with("[x]")))
    };
    assert!(!sign(&bar, "tray.awake").unwrap().on);
    assert_eq!(hint(&bar), "Stay awake");
    assert_eq!(
        lines(&bar.menu(&menu)),
        [
            "(Stay awake)",
            "Until I turn it off",
            "15 minutes",
            "1 hour",
            "4 hours",
            "1 day",
            "-",
            "Allow sleep (off)",
            "-",
            "Power Options…"
        ]
    );
    // From one to the next, each from now on.
    let mut last = None;
    for (minutes, name, end) in [
        (15, "15 minutes", Some("until 14:20")),
        (60, "1 hour", Some("until 15:05")),
        (4 * 60, "4 hours", Some("until 18:05")),
        (24 * 60, "1 day", Some("until tomorrow, 14:05")),
        (0, "Until I turn it off", None),
    ] {
        let (ticket, order) = one(bar.choose(&menu, &format!("tray.awake.{minutes}")));
        let awake = StaysAwake::since(now().timestamp().as_second(), minutes);
        assert_eq!(order, Order::System(Wish::StayAwake(Some(awake))));
        assert_eq!(marked(&bar), [format!("[x] {name}")]);
        let (says, sleep) = match end {
            Some(end) => (
                format!("Staying awake {end}"),
                format!("Allow sleep (awake {end})"),
            ),
            None => ("Staying awake".into(), "Allow sleep".into()),
        };
        assert_eq!(hint(&bar), says);
        assert!(lines(&bar.menu(&menu)).contains(&sleep), "{sleep}");
        last = Some((ticket, awake));
    }
    // This one has no lid.
    assert!(Entry::find(&bar.menu(&menu), "tray.awake.closed-lid").is_none());
    // It was refused, so what the session manager says counts again.
    let (ticket, awake) = last.unwrap();
    bar.hear(News::Answer(ticket, no("Nobody answers.")));
    assert_ne!(hint(&bar), "Staying awake");
    bar.hear(News::Power(PowerNow {
        awake: Some(awake),
        ..PowerNow::default()
    }));
    assert_eq!(hint(&bar), "Staying awake");
    let (_, order) = one(bar.choose(&menu, "tray.awake.off"));
    assert_eq!(order, Order::System(Wish::StayAwake(None)));
    assert_eq!(hint(&bar), "Stay awake");
}

#[test]
fn a_time_awake_that_was_chosen_again_begins_anew_and_midnight_changes_its_words() {
    let mut bar = bar();
    let at = |text: &str| text.parse::<ZonedDateTime>().unwrap();
    let hint = |bar: &Taskbar| sign(bar, "tray.awake").unwrap().hint;
    bar.hear(News::Time(at("2026-12-24T23:30:00+01:00[Europe/Berlin]")));
    bar.choose(&Menu::Awake, "tray.awake.60");
    assert_eq!(hint(&bar), "Staying awake until tomorrow, 00:30");
    bar.hear(News::Time(at("2026-12-25T00:00:00+01:00[Europe/Berlin]")));
    assert_eq!(hint(&bar), "Staying awake until 00:30");
    bar.choose(&Menu::Awake, "tray.awake.60");
    assert_eq!(hint(&bar), "Staying awake until 01:00");
}

#[test]
fn a_laptop_stays_awake_even_with_the_lid_closed_if_somebody_wants_that() {
    let mut bar = bar();
    bar.hear(News::PowerSupply {
        has_lid: true,
        mains: false,
    });
    let hint = |bar: &Taskbar| sign(bar, "tray.awake").unwrap().hint;
    let after = |bar: &Taskbar| lines(&bar.menu(&Menu::Awake))[6..9].to_vec();
    assert_eq!(after(&bar), ["-", "Even with the lid closed", "-"]);

    // Alone, it is the way in, and the time comes after it.
    let tick = |bar: &mut Taskbar| one(bar.choose(&Menu::Awake, "tray.awake.closed-lid"));
    let (ticket, order) = tick(&mut bar);
    assert_eq!(order, Order::System(Wish::ClosedLid(true)));
    assert_eq!(hint(&bar), "Staying awake, even with the lid closed");
    assert_eq!(after(&bar), ["-", "[x] Even with the lid closed", "-"]);
    let (_, order) = one(bar.hear(News::Answer(ticket, no("Nobody answers."))));
    let Order::Tell { title, .. } = order else {
        panic!("{order:?}");
    };
    assert_eq!(title, "Stay awake couldn't be changed");
    assert_eq!(hint(&bar), "Stay awake");

    tick(&mut bar);
    bar.choose(&Menu::Awake, "tray.awake.60");
    let says = "Staying awake until 15:05, even with the lid closed";
    assert_eq!(hint(&bar), says);
    let menu = lines(&bar.menu(&Menu::Awake));
    assert!(menu.contains(&"[x] 1 hour".into()), "{menu:?}");
    assert!(menu.contains(&"Allow sleep (awake until 15:05)".into()));
    let (_, order) = tick(&mut bar);
    assert_eq!(order, Order::System(Wish::ClosedLid(false)));
    assert_eq!(hint(&bar), "Staying awake until 15:05");

    // The end takes it away.
    tick(&mut bar);
    bar.choose(&Menu::Awake, "tray.awake.off");
    bar.choose(&Menu::Awake, "tray.awake.0");
    assert_eq!(hint(&bar), "Staying awake");
}

#[test]
fn a_printer_has_a_sign_only_while_something_waits_for_it() {
    use doma_printing::Act as Do;
    let mut bar = bar();
    assert_eq!(sign(&bar, "tray.printer"), None);
    let printing = Printing {
        id: "hp".into(),
        name: "HP LaserJet Pro M404".into(),
        document: 7,
        line: "“Shot list.pdf”, page 2 of 5".into(),
        does: "Printing page 2 of 5".into(),
        needs_somebody: false,
        paused: false,
    };
    bar.hear(News::Printing(Some(printing.clone())));
    let shown = sign(&bar, "tray.printer").unwrap();
    assert_eq!(shown.hint, "HP LaserJet Pro M404: printing page 2 of 5");
    assert_eq!(shown.badge, None);
    assert_eq!(
        lines(&bar.menu(&Menu::Printer)),
        [
            "HP LaserJet Pro M404",
            "“Shot list.pdf”, page 2 of 5",
            "-",
            "Cancel this document",
            "Pause printing",
            "-",
            "Open Printers",
        ]
    );
    let choose = |bar: &mut Taskbar, id: &str| one(bar.choose(&Menu::Printer, id)).1;
    assert_eq!(
        choose(&mut bar, "tray.printer.cancel"),
        Order::System(Wish::Print(Do::Cancel(7)))
    );
    assert_eq!(
        choose(&mut bar, "tray.printer.queue"),
        Order::Open {
            app: "printers".into(),
            files: vec!["doma:printers/queue/hp".into()],
        }
    );
    bar.hear(News::Printing(Some(Printing {
        does: "Has no paper".into(),
        needs_somebody: true,
        ..printing
    })));
    let shown = sign(&bar, "tray.printer").unwrap();
    assert_eq!(shown.badge, Some("badge-warning"));
    assert_eq!(shown.value, "has no paper");
    bar.hear(News::Printing(None));
    assert_eq!(sign(&bar, "tray.printer"), None);
}

#[test]
fn the_keyboard_layout_shows_if_there_is_more_than_one() {
    let mut bar = bar();
    let sign = |bar: &Taskbar| {
        let signs = bar.signs();
        let sign = signs.iter().find(|sign| sign.id == "tray.layout");
        sign.map(|sign| sign.hint.clone())
    };
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    bar.hear(News::Layouts(names(&["English (US)"]), 0));
    assert_eq!(sign(&bar), None);
    let all = ["English (US)", "German", "Greek"];
    bar.hear(News::Layouts(names(&all), 1));
    assert_eq!(sign(&bar).as_deref(), Some("Keyboard layout: German"));
    assert_eq!(
        bar.signs()[0].id,
        "tray.layout",
        "the first one, where nothing moves it"
    );
    let mut now = vec!["English (US)", "[x] German", "Greek", "-"];
    let more = ["(Super+Space changes over)", "-", "Keyboard…"];
    assert_eq!(
        lines(&bar.menu(&Menu::Layout)),
        [now.as_slice(), &more].concat()
    );
    let (_, order) = one(bar.choose(&Menu::Layout, "tray.layout.3"));
    assert_eq!(order, Order::Layout(2));
    // Without keys for it, nothing is said about them.
    let mut keys = doma_profile::Keyboard::default();
    let own: doma_profile::Shortcut =
        serde_json::from_value(json!({"keys": "Super+space", "open": "blender"})).unwrap();
    bar.hear(News::LayoutKeys(Keys::of(&keys, &[own])));
    now.push("Keyboard…");
    assert_eq!(lines(&bar.menu(&Menu::Layout)), now);
    keys.next_layout = doma_profile::NextLayout::CapsLock;
    keys.show_layout = false;
    let keys = Keys::of(&keys, &[]);
    assert_eq!(keys.next, Some("Caps Lock"));
    bar.hear(News::LayoutKeys(keys));
    assert_eq!(sign(&bar), None);
}

/// These displays are plugged in, and a computer without a panel has numbers in place of the laptop.
fn plugged(bar: &mut Taskbar, names: &[&str], show: Projection, trial: Option<u32>) -> Vec<Order> {
    let screens: Vec<doma_desktop::Screen> = names
        .iter()
        .map(|name| doma_desktop::Screen {
            name: (*name).into(),
            built_in: name.starts_with("eDP"),
            ..Default::default()
        })
        .collect();
    let together = Together {
        several: doma_desktop::several::Several::of(&screens, Some(show)),
        trial,
        ..Together::default()
    };
    orders(bar.hear(News::Displays(Area::new(0.0, 0.0, 1280.0, 720.0), together)))
}

fn orders(sent: Vec<Sent>) -> Vec<Order> {
    sent.into_iter().map(|sent| sent.order).collect()
}

/// What the profile gets.
fn written(displays: &[&str], show: Projection) -> Order {
    Order::Apply(vec![Change::SetProjection {
        computer: "desktop".into(),
        displays: displays.iter().map(|name| (*name).into()).collect(),
        show,
    }])
}

fn projecting() -> Taskbar {
    let mut bar = bar();
    bar.hear(News::Status(Box::new(Status {
        computer: Some("desktop".into()),
        ..Status::default()
    })));
    bar
}

const PRESS: News = News::Key(Key::Project(true));

#[test]
fn letting_go_takes_what_the_key_has_come_to() {
    let mut bar = projecting();
    let both = ["eDP-1", "Beam"];
    plugged(&mut bar, &both, Projection::Extend, None);
    let chosen = |bar: &Taskbar| bar.choosing().map(|choosing| choosing.chosen);
    // Let go at once: nothing changes, and the list stays.
    assert!(bar.hear(PRESS).is_empty());
    assert!(bar.project_held(false).is_empty());
    assert_eq!(chosen(&bar), Some(Projection::Extend));
    // The key of a laptop that sends the same goes on with each press, and takes nothing.
    for next in [Projection::OnlySecond, Projection::OnlyFirst] {
        bar.project_held(true);
        bar.hear(PRESS);
        assert!(bar.project_held(false).is_empty());
        assert_eq!(chosen(&bar), Some(next));
    }
    // While `Super` stays down, more presses go around to Duplicate, which nobody has to confirm.
    bar.project_held(true);
    for _ in 0..5 {
        assert!(bar.hear(PRESS).is_empty());
    }
    let sent = orders(bar.project_held(false));
    let wanted = [
        Order::Project(Projection::Duplicate, None),
        written(&both, Projection::Duplicate),
    ];
    assert_eq!((sent, chosen(&bar)), (wanted.into(), None));
    // The key with the projector can't be held, so nothing is taken by itself, also if it comes before the list has heard that
    // `Super` was let go.
    let projector = || News::Key(Key::named("project-stays").unwrap());
    for first in [PRESS, projector()] {
        bar.hear(first);
        bar.hear(projector());
        assert!(bar.project_held(false).is_empty() && bar.choosing().is_some());
        bar.project_nothing();
        assert_eq!(bar.choosing(), None);
    }
}

#[test]
fn what_shows_is_written_as_soon_as_the_computer_has_a_name() {
    let mut bar = bar();
    let both = ["eDP-1", "Beam"];
    plugged(&mut bar, &both, Projection::Extend, None);
    let sent = orders(bar.project(Projection::Duplicate));
    assert_eq!(sent, [Order::Project(Projection::Duplicate, None)]);
    let status = || {
        News::Status(Box::new(Status {
            computer: Some("desktop".into()),
            ..Status::default()
        }))
    };
    let wanted = [written(&both, Projection::Duplicate)];
    assert_eq!(orders(bar.hear(status())), wanted);
    assert!(bar.hear(status()).is_empty(), "once");
}

#[test]
fn a_display_that_goes_away_changes_what_can_be_chosen() {
    let mut bar = projecting();
    let (three, two) = (["One", "Two", "Three"], ["One", "Two"]);
    plugged(&mut bar, &three, Projection::Extend, None);
    bar.hear(PRESS);
    bar.hear(PRESS);
    assert_eq!(bar.choosing().unwrap().chosen, Projection::OnlySecond);
    // It was meant for three.
    plugged(&mut bar, &two, Projection::Duplicate, None);
    assert_eq!(bar.choosing().unwrap().chosen, Projection::Duplicate);
    bar.hear(PRESS);
    plugged(&mut bar, &two[..1], Projection::Extend, None);
    bar.hear(PRESS);
    assert_eq!(bar.choosing().unwrap().chosen, Projection::OnlyFirst);
    assert!(bar.project(Projection::Extend).is_empty());
    assert!(bar.project_held(false).is_empty());
}

#[test]
fn a_display_that_comes_or_goes_ends_the_question() {
    let mut bar = projecting();
    let (three, two) = (["One", "Two", "Three"], ["One", "Two"]);
    let dark = Projection::OnlySecond;
    for answered in [false, true] {
        plugged(&mut bar, &three, Projection::Extend, None);
        bar.project(dark);
        plugged(&mut bar, &three, dark, Some(15));
        if answered {
            bar.stays(true);
        }
        let sent = plugged(&mut bar, &two, dark, Some(9));
        assert_eq!(sent, [Order::DropDisplays]);
        assert_eq!(bar.staying(), None);
        assert!(plugged(&mut bar, &two, Projection::Extend, None).is_empty());
    }
}

#[test]
fn what_makes_a_display_dark_is_written_after_a_yes_in_time() {
    let mut bar = projecting();
    let both = ["One", "Two"];
    let dark = Projection::OnlySecond;
    let go = |bar: &mut Taskbar| {
        plugged(bar, &both, Projection::Extend, None);
        assert_eq!(orders(bar.project(dark)), [Order::Project(dark, Some(15))]);
        assert!(plugged(bar, &both, dark, Some(15)).is_empty());
        let staying = bar.staying().unwrap();
        assert_eq!(staying.text, "The previous one returns in 15 seconds.");
    };
    go(&mut bar);
    assert_eq!(orders(bar.stays(true)), [Order::KeepDisplays]);
    assert!(bar.staying().unwrap().busy && bar.stays(true).is_empty());
    assert_eq!(plugged(&mut bar, &both, dark, None), [written(&both, dark)]);
    assert_eq!(bar.staying(), None);
    // The yes came too late, or nobody said anything.
    go(&mut bar);
    bar.stays(true);
    assert!(plugged(&mut bar, &both, Projection::Extend, None).is_empty());
    go(&mut bar);
    assert!((1..15).all(|_| bar.staying_counts()) && !bar.staying_counts());
    assert_eq!(bar.staying().unwrap().text, "The previous one returns now.");
    assert!(plugged(&mut bar, &both, Projection::Extend, None).is_empty());
    assert_eq!(bar.staying(), None);
    // No.
    go(&mut bar);
    assert_eq!(orders(bar.stays(false)), [Order::DropDisplays]);
}

#[test]
fn taskbar_pins_only_known_launchers_and_remembers_the_desktop_file_id() {
    let mut bar = bar();
    bar.hear(News::Pins(None));
    let mut app = bar.apps.find("editor").unwrap();
    app.class = Some("Wordsmith".into());
    app.id = "org.example.Wordsmith".into();
    let mut hidden = app.clone();
    hidden.id = "helper".into();
    hidden.class = None;
    hidden.hidden = true;
    bar.hear(News::Apps(Catalog::new(vec![app, hidden])));
    for app in ["helper", "unknown", "welcome"] {
        bar.hear(News::Window(window(3, app, "Notepad")));
        assert_eq!(
            one(bar.act(Act::WindowMenu(3))).1,
            Order::WindowMenu {
                id: 3,
                pinned: None,
                // Nobody has heard of the other one.
                explorer: app != "unknown",
                process: None
            }
        );
        assert!(bar.hear(News::PinWindow(3, true)).is_empty());
    }
    bar.hear(News::Window(window(3, "Wordsmith", "Notes")));
    assert_eq!(
        one(bar.act(Act::WindowMenu(3))).1,
        Order::WindowMenu {
            id: 3,
            pinned: Some(false),
            explorer: true,
            process: None
        }
    );
    let (ticket, order) = one(bar.hear(News::PinWindow(3, true)));
    let Order::Apply(changes) = order else {
        panic!("no pins")
    };
    let Change::Set { value, .. } = &changes[0] else {
        panic!("no pins")
    };
    assert_eq!(
        value["pins"],
        json!(["explorer", "terminal", "org.example.Wordsmith"])
    );
    let (_, Order::Tell { title, .. }) = one(bar.hear(News::Answer(ticket, no("Read only"))))
    else {
        panic!("no reason")
    };
    assert!(title.contains("taskbar"));
    assert!(!bar.is_pinned("org.example.Wordsmith"));
}

#[test]
fn taskbar_pins_wait_for_setup_and_each_previous_write() {
    let mut bar = bar();
    let written = |sent| {
        let (ticket, Order::Apply(changes)) = one(sent) else {
            panic!("no write")
        };
        let Change::Set { value, .. } = &changes[0] else {
            panic!("no pins")
        };
        (ticket, value["pins"].clone())
    };
    assert!(bar.act(Act::Pin("paint".into(), true)).is_empty());
    let (first, pins) = written(bar.hear(News::Pins(Some(vec!["notepad".into()]))));
    assert_eq!(pins, json!(["notepad", "paint"]));
    assert!(bar.act(Act::Pin("calculator".into(), true)).is_empty());
    assert!(bar.act(Act::Pin("notepad".into(), false)).is_empty());
    let (second, pins) = written(bar.hear(News::Answer(first, Ok(Reply::Done))));
    assert_eq!(pins, json!(["notepad", "paint", "calculator"]));
    assert!(
        bar.hear(News::Pins(Some(vec!["notepad".into(), "paint".into()])))
            .is_empty()
    );
    let (third, pins) = written(bar.hear(News::Answer(second, Ok(Reply::Done))));
    assert_eq!(pins, json!(["paint", "calculator"]));
    assert!(bar.hear(News::Answer(third, Ok(Reply::Done))).is_empty());
    assert_eq!(
        bar.quick()
            .iter()
            .map(|app| app.id.as_str())
            .collect::<Vec<_>>(),
        ["paint", "calculator"]
    );
}
