//! The windows of the notifications without a compositor: real clicks, and pictures.

use doma_notifications::app::{APP, Msg, Notifications};
use doma_notifications::desk::{Act, Picture as Desk};
use doma_notifications::model::{Asked, Notices, Urgency};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::tray::Picture as Drawing;
use doma_toolkit::{Harness, Sender};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

struct Screen {
    app: Harness<Notifications>,
    acts: Rc<RefCell<Vec<(Act, String)>>>,
    outside: Rc<RefCell<Option<Sender<Msg>>>>,
    notices: Notices,
}

fn asked(title: &str, text: &str, icon: &str, actions: &[&str]) -> Asked {
    Asked {
        sender: ":1.5".into(),
        app: "Thunderbird".into(),
        title: title.into(),
        text: text.into(),
        actions: actions
            .iter()
            .map(|name| (name.to_lowercase(), (*name).into()))
            .collect(),
        picture: Some(Drawing::Icon(Icon::look(icon))),
        timeout: -1,
        ..Asked::default()
    }
}

impl Screen {
    fn new() -> Screen {
        let acts: Rc<RefCell<Vec<(Act, String)>>> = Rc::default();
        let outside: Rc<RefCell<Option<Sender<Msg>>>> = Rc::default();
        let app = {
            let (acts, outside) = (acts.clone(), outside.clone());
            Harness::new(APP, move |start, cx| {
                let (acts, outside) = (acts.clone(), outside.clone());
                Notifications::new(&start, cx, move |_, cx| {
                    *outside.borrow_mut() = Some(cx.sender());
                    Box::new(move |act, token| acts.borrow_mut().push((act, token)))
                })
            })
        };
        Screen {
            app,
            acts,
            outside,
            notices: Notices::default(),
        }
    }

    fn notify(&mut self, asked: Asked) -> u32 {
        let time = "2026-12-24T14:05:00+01:00".to_owned();
        let (id, _) = self.notices.notify(asked, Instant::now(), time);
        self.show();
        id
    }

    fn show(&mut self) {
        self.notices.go_on(Instant::now());
        let desk = Desk {
            shown: self.notices.shown().cloned(),
            saved: self.notices.save(),
        };
        let message = Msg::Desk(Box::new(desk));
        self.outside.borrow().as_ref().unwrap().send(message);
        self.app.settle();
    }

    fn save(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("TASKBAR_PICTURES") {
            let folder = std::path::PathBuf::from(folder);
            std::fs::create_dir_all(&folder).unwrap();
            for (number, window) in self
                .app
                .windows()
                .iter()
                .map(|w| w.key.clone())
                .enumerate()
                .collect::<Vec<_>>()
            {
                let picture = self.app.picture_of(&window);
                doma_toolkit::write_png(&picture, folder.join(format!("{name}-{number}.png")))
                    .unwrap();
            }
        }
    }
}

#[test]
fn one_shows_at_a_time_and_the_next_one_follows() {
    let mut screen = Screen::new();
    assert!(screen.app.windows().is_empty());
    let first = screen.notify(asked(
        "Ben Okafor",
        "The boats are in. Are you coming down to the <b>harbor</b> before it gets dark?",
        "thunderbird",
        &["Default", "Reply", "Later"],
    ));
    let second = screen.notify(asked("Download finished", "", "firefox", &[]));
    let third = screen.notify(Asked {
        urgency: Urgency::Critical,
        app: "Doma".into(),
        ..asked(
            "The battery is almost empty",
            "Plug the computer in, or it sleeps in 5 minutes.",
            "warn",
            &[],
        )
    });
    for (number, id) in [first, second, third].into_iter().enumerate() {
        screen.save(&format!("notice-{number}"));
        let windows: Vec<_> = screen.app.windows().iter().map(|w| w.key.clone()).collect();
        assert_eq!(windows, [format!("notifications.{id}")]);
        screen.notices.dismiss(id);
        screen.show();
    }
    assert!(screen.app.windows().is_empty());
    assert!(!screen.app.has_quit(), "it goes on without any window, too");
}

#[test]
fn clicks_go_where_they_belong() {
    let mut screen = Screen::new();
    let id = screen.notify(asked("Ben", "Hello", "thunderbird", &["Default", "Reply"]));
    screen
        .app
        .click(&format!("notifications.action.{id}.reply"));
    screen.app.click(&format!("notifications.close.{id}"));
    screen.app.click(&format!("notifications.item.{id}"));
    let acts = screen.acts.take();
    assert_eq!(acts[0], (Act::Hover(true), String::new()));
    assert_eq!(
        acts[1..],
        [
            (Act::Button(id, "reply".into()), "a-token".into()),
            (Act::Close(id), String::new()),
            (Act::Click(id), "a-token".into()),
        ]
    );
    // It goes away under the pointer, so nothing holds the next one.
    screen.notices.dismiss(id);
    screen.show();
    assert_eq!(screen.acts.take(), [(Act::Hover(false), String::new())]);
}

#[test]
fn three_buttons_stand_beside_each_other() {
    let mut screen = Screen::new();
    let names = ["Show", "Copy for the agent", "Ignore this one"];
    let id = screen.notify(asked(
        "A package you use has a known hole",
        "zbus",
        "shield-warning",
        &names,
    ));
    screen.save("three-buttons");
    let high = names.map(|name| {
        let button = format!("notifications.action.{id}.{}", name.to_lowercase());
        screen.app.node(&button).bounds.y
    });
    assert_eq!(high, [high[0]; 3]);
}

#[test]
fn long_words_stay_inside() {
    let mut screen = Screen::new();
    let id = screen.notify(asked(
        &"Donaudampfschifffahrtsgesellschaft".repeat(8),
        &"All work and no play makes Jack a dull boy. ".repeat(60),
        "app",
        &[
            "A button with a long name",
            "Another button",
            "And one more",
            "The last",
        ],
    ));
    screen.save("long");
    let (width, height) = screen.app.size_of(&format!("notifications.{id}"));
    assert!((330.0..350.0).contains(&width), "{width}");
    assert!(height < 420.0, "{height}");
}

#[test]
fn a_long_text_can_be_read_to_its_end() {
    let mut screen = Screen::new();
    let long = "The backup of Home is done. ".repeat(16);
    let first = screen.notify(asked("Backup", &long, "app", &["Reply"]));
    let height = |screen: &Screen, id: u32| {
        let (_, height) = screen.app.size_of(&format!("notifications.{id}"));
        height
    };
    screen.save("cut");
    let cut = height(&screen, first);
    screen.app.click(&format!("notifications.more.{first}"));
    screen.save("whole");
    assert!(height(&screen, first) > cut + 40.0);
    assert!(!screen.app.has(&format!("notifications.more.{first}")));
    // Whoever reads it doesn't lose it to a click or to the clock.
    screen.app.click(&format!("notifications.item.{first}"));
    let acts: Vec<Act> = screen.acts.take().into_iter().map(|(act, _)| act).collect();
    assert_eq!(acts, [Act::Hover(true), Act::Read(first)]);
    screen.notices.dismiss(first);

    // One that leads nowhere unfolds wherever it is clicked. A short one closes.
    let long = screen.notify(asked(
        "Log",
        &"One more line of it.<br>".repeat(300),
        "app",
        &[],
    ));
    screen.app.click(&format!("notifications.item.{long}"));
    screen.save("very-long");
    assert!(height(&screen, long) < 700.0, "it scrolls");
    assert!(screen.app.has(&format!("notifications.text.{long}")));
    screen.notices.dismiss(long);
    let short = screen.notify(asked("Ben", "Hello", "thunderbird", &[]));
    screen.app.click(&format!("notifications.item.{short}"));
    let acts: Vec<Act> = screen.acts.take().into_iter().map(|(act, _)| act).collect();
    assert!(acts.contains(&Act::Read(long)) && !acts.contains(&Act::Click(long)));
    assert!(acts.contains(&Act::Click(short)));
}

#[test]
fn the_list_survives_a_restart_and_the_end_is_the_end() {
    let mut screen = Screen::new();
    screen.notify(asked("Ben", "Hello", "thunderbird", &[]));
    assert_eq!(screen.app.saved()["app"]["notices"][0]["title"], "Ben");
    screen.outside.borrow().as_ref().unwrap().send(Msg::End);
    screen.app.settle();
    assert!(screen.app.has_quit());
}
