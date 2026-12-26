//! The windows of the notifications without a compositor: real clicks, and pictures.

use doma_notifications::app::{APP, Msg, Notifications};
use doma_notifications::desk::{Act, Picture as Desk};
use doma_notifications::model::{Asked, Notices, Urgency};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::tray::Picture as Drawing;
use doma_toolkit::{Harness, Kind, Len, Sender};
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
        let desk = Desk {
            shown: self.notices.shown().cloned().collect(),
            saved: self.notices.save(),
        };
        let message = Msg::Desk(Box::new(desk));
        self.outside.borrow().as_ref().unwrap().send(message);
        self.app.settle();
    }

    /// Where each one begins.
    fn tops(&self) -> Vec<f32> {
        let top = |kind: &Kind| match kind {
            Kind::Bar(bar) => match bar.margins[0] {
                Len::Px(top) => top,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        self.app
            .windows()
            .iter()
            .map(|window| top(&window.kind))
            .collect()
    }

    fn save(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("DESKBAR_PICTURES") {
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
fn they_stand_below_each_other_and_move_up() {
    let mut screen = Screen::new();
    assert!(screen.app.windows().is_empty());
    let first = screen.notify(asked(
        "Ben Okafor",
        "The boats are in. Are you coming down to the <b>harbor</b> before it gets dark?",
        "thunderbird",
        &["Default", "Reply", "Later"],
    ));
    screen.notify(asked("Download finished", "", "firefox", &[]));
    screen.notify(Asked {
        urgency: Urgency::Critical,
        app: "Doma".into(),
        ..asked(
            "The battery is almost empty",
            "Plug the computer in, or it sleeps in 5 minutes.",
            "warn",
            &[],
        )
    });
    screen.save("notice");
    let tops = screen.tops();
    let height = screen.app.size_of(&format!("notifications.{first}")).1;
    assert_eq!(tops[0], 8.0);
    assert_eq!(tops[1], 8.0 + height + 8.0);
    assert!(tops[2] > tops[1] + 40.0);

    screen.notices.dismiss(first);
    screen.show();
    assert_eq!(screen.tops()[0], 8.0);
    assert_eq!(screen.app.windows().len(), 2);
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
    assert_eq!(width, 300.0);
    assert!(height < 420.0, "{height}");
}

#[test]
fn a_long_text_can_be_read_to_its_end() {
    let mut screen = Screen::new();
    let long = "The backup of Home is done. ".repeat(16);
    let first = screen.notify(asked("Backup", &long, "app", &["Reply"]));
    let second = screen.notify(asked("Ben", "Hello", "thunderbird", &[]));
    let height = |screen: &Screen, id: u32| {
        let (_, height) = screen.app.size_of(&format!("notifications.{id}"));
        height
    };
    let on = |screen: &mut Screen, id: u32| {
        screen.app.activate_window(&format!("notifications.{id}"));
    };
    screen.save("cut");
    let (cut, below) = (height(&screen, first), screen.tops()[1]);
    assert!(!screen.app.has(&format!("notifications.more.{second}")));

    on(&mut screen, first);
    screen.app.click(&format!("notifications.more.{first}"));
    screen.save("whole");
    assert!(height(&screen, first) > cut + 40.0);
    assert!(screen.tops()[1] > below + 40.0, "the next one makes room");
    assert!(!screen.app.has(&format!("notifications.more.{first}")));
    // Whoever reads it doesn't lose it to a click or to the clock.
    screen.app.click(&format!("notifications.item.{first}"));
    let acts: Vec<Act> = screen.acts.take().into_iter().map(|(act, _)| act).collect();
    assert_eq!(acts, [Act::Hover(true), Act::Read(first)]);

    // One that leads nowhere unfolds wherever it is clicked. A short one closes.
    let third = screen.notify(asked(
        "Log",
        &"One more line of it.<br>".repeat(300),
        "app",
        &[],
    ));
    on(&mut screen, third);
    screen.app.click(&format!("notifications.item.{third}"));
    screen.save("very-long");
    assert!(height(&screen, third) < 700.0, "it scrolls");
    assert!(screen.app.has(&format!("notifications.text.{third}")));
    on(&mut screen, second);
    screen.app.click(&format!("notifications.item.{second}"));
    let acts: Vec<Act> = screen.acts.take().into_iter().map(|(act, _)| act).collect();
    assert!(acts.contains(&Act::Read(third)) && !acts.contains(&Act::Click(third)));
    assert_eq!(acts.last(), Some(&Act::Click(second)));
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
