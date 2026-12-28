use doma_desktop::several::Several;
use doma_profile::{Change, Computers, Display, NightLight, Projection};

use super::Mood;
use crate::pages::devices::arrange::Towards;
use crate::pages::devices::displays::{
    Ask, Displays, HOURS, Mode, Night, PROJECTION, RATE, RESOLUTION, ROTATION, SCALE, SECONDS,
    Saved, Screen, Seen, together,
};
use crate::pages::devices::{Failure, Ticket};

/// The compositor and the profile service, without either of them. Time passes when the test says so.
struct System {
    screens: Vec<Screen>,
    /// What comes back when the time is up, and how much is left.
    trial: Option<(Vec<Screen>, u32)>,
    saved: Vec<Display>,
    can_save: bool,
    ticks: Vec<u64>,
    mood: Mood,
    waiting: Vec<Ask>,
    changes: Vec<Change>,
}

fn screen(name: &str, title: &str, x: i32, y: i32, width: u32, height: u32, rate: u32) -> Screen {
    let modes = [
        (2560, 1440, 144_000),
        (2560, 1440, 59_951),
        (1920, 1200, 59_950),
        (1920, 1080, 60_000),
        (1920, 1080, 59_940),
        (1280, 720, 60_000),
    ];
    let mode = |&(width, height, refresh): &(u32, u32, u32)| Mode {
        width,
        height,
        refresh,
    };
    Screen {
        display: Display {
            main: false,
            name: name.into(),
            on: true,
            x,
            y,
            width,
            height,
            refresh: rate,
            scale: 1.0,
            rotation: 0,
        },
        title: title.into(),
        copy: false,
        modes: modes
            .iter()
            .filter(|(w, h, _)| *w <= width && *h <= height)
            .map(mode)
            .collect(),
    }
}

impl System {
    /// The desk of the mock.
    fn new() -> Self {
        System {
            screens: vec![
                screen(
                    "Maker Studio 27 001",
                    "Studio 27",
                    0,
                    0,
                    2560,
                    1440,
                    144_000,
                ),
                screen(
                    "Maker Side 24 002",
                    "Side 24",
                    2560,
                    140,
                    1920,
                    1200,
                    59_950,
                ),
            ],
            trial: None,
            saved: Vec::new(),
            can_save: true,
            ticks: Vec::new(),
            mood: Mood::Prompt,
            waiting: Vec::new(),
            changes: Vec::new(),
        }
    }

    fn seen(&self) -> Seen {
        Seen {
            screens: self.screens.clone(),
            trial: self.trial.as_ref().map(|(_, left)| *left),
            several: Several::default(),
        }
    }

    fn show(&mut self, page: &mut Displays) {
        let asks = page.seen(self.seen());
        self.hear(page, asks);
    }

    fn hear(&mut self, page: &mut Displays, asks: Vec<Ask>) {
        for ask in asks {
            if let Ask::Tick(round) = ask {
                self.ticks.push(round);
                continue;
            }
            match self.mood {
                Mood::Late => self.waiting.push(ask),
                Mood::Silent => {}
                Mood::Refusing(why) => {
                    if let Some(ticket) = ticket(&ask) {
                        let asks = page.done(ticket, Err(Failure::said(why)));
                        self.hear(page, asks);
                    }
                }
                Mood::Prompt => self.answer(page, ask),
            }
        }
    }

    fn catch_up(&mut self, page: &mut Displays) {
        self.mood = Mood::Prompt;
        for ask in std::mem::take(&mut self.waiting) {
            self.answer(page, ask);
        }
    }

    fn answer(&mut self, page: &mut Displays, ask: Ask) {
        let number = ticket(&ask);
        let mut result = Ok(());
        match ask {
            Ask::Try { displays, .. } => {
                let before = match self.trial.take() {
                    Some((before, _)) => before,
                    None => self.screens.clone(),
                };
                for (screen, display) in self.screens.iter_mut().zip(displays) {
                    assert_eq!(screen.display.name, display.name);
                    screen.display = display;
                }
                self.trial = Some((before, SECONDS));
            }
            Ask::Keep(_) => {
                if self.trial.take().is_none() {
                    result = Err(Failure::said(
                        "The time was up, so the previous layout is back.",
                    ));
                }
            }
            Ask::GoBack(_) => self.expire(),
            Ask::Save { displays, .. } => {
                if self.can_save {
                    self.saved = together(&self.saved, &displays);
                } else {
                    result = Err(Failure::said("The profile service isn't running."));
                }
            }
            Ask::Change(changes) => self.changes.extend(changes),
            Ask::Tick(_) | Ask::Project(..) => {}
        }
        // The new layout is announced before the request is answered.
        self.show(page);
        if let Some(ticket) = number {
            let asks = page.done(ticket, result);
            self.hear(page, asks);
        }
    }

    fn expire(&mut self) {
        if let Some((before, _)) = self.trial.take() {
            self.screens = before;
        }
    }

    fn second(&mut self, page: &mut Displays) {
        for round in std::mem::take(&mut self.ticks) {
            let asks = page.tick(round);
            self.hear(page, asks);
        }
        if let Some((_, left)) = &mut self.trial {
            *left -= 1;
            if *left == 0 {
                self.expire();
                self.show(page);
            }
        }
    }
}

fn ticket(ask: &Ask) -> Option<Ticket> {
    match ask {
        Ask::Try { ticket, .. }
        | Ask::Keep(ticket)
        | Ask::GoBack(ticket)
        | Ask::Save { ticket, .. } => Some(*ticket),
        Ask::Tick(_) | Ask::Change(_) | Ask::Project(..) => None,
    }
}

fn page(system: &mut System) -> Displays {
    let mut page = Displays::new(Saved::default());
    system.show(&mut page);
    page
}

/// Drags the first screen of the mock to the right of the second one.
fn drag(page: &mut Displays) -> Vec<Ask> {
    page.grab(0);
    page.drag_to(150.0, 0.0);
    page.drag_to(250.0, 0.0);
    page.drop_here()
}

fn text(page: &Displays) -> String {
    page.countdown().expect("a countdown").text
}

#[test]
fn shows_what_the_mock_shows() {
    let mut system = System::new();
    let page = page(&mut system);
    let pictures = page.pictures();
    assert_eq!(pictures[0].id, "settings.displays.screen.1");
    assert_eq!(pictures[1].title, "Side 24");
    assert_eq!((pictures[0].width, pictures[1].width), (160, 120));
    assert_eq!(pictures[0].left + pictures[0].width, pictures[1].left);
    let details = page.details().expect("a selected screen");
    assert_eq!(details.title, "1: Studio 27");
    assert_eq!(
        details.resolution.options,
        ["2560 × 1440", "1920 × 1200", "1920 × 1080", "1280 × 720"]
    );
    assert_eq!(details.rate.options, ["60 Hz", "144 Hz"]);
    assert_eq!(details.rate.at, 1);
    assert_eq!(details.scale.options, ["100%", "125%", "150%", "200%"]);
    assert_eq!(details.rotation.options[details.rotation.at], "Upright");
    assert_eq!(page.countdown(), None);
}

#[test]
fn opens_before_anybody_has_answered() {
    let page = Displays::new(Saved::default());
    assert_eq!(
        page.words(),
        Some(("Looking for your screens…".into(), false))
    );
    assert!(page.pictures().is_empty());
    assert_eq!(page.details(), None);
    assert_eq!(page.night(), None);
}

#[test]
fn a_dragged_screen_is_on_trial_and_then_stays() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.grab(0);
    page.drag_to(250.0, 20.0);
    assert!(page.pictures()[0].dragged);
    let asks = page.drop_here();
    assert!(!page.pictures()[0].dragged);
    system.hear(&mut page, asks);
    assert_eq!(system.screens[0].display.x, 1920);
    assert_eq!(system.screens[1].display.x, 0);
    assert!(system.saved.is_empty(), "nobody has said yes");
    assert_eq!(text(&page), "The previous one returns in 15 seconds.");
    system.second(&mut page);
    let countdown = page.countdown().expect("a countdown");
    assert_eq!(countdown.text, "The previous one returns in 14 seconds.");
    assert_eq!((countdown.left, countdown.of), (14, 15));

    let asks = page.keep();
    assert!(page.countdown().is_some_and(|c| c.busy));
    assert!(page.keep().is_empty(), "once is enough");
    system.hear(&mut page, asks);
    assert_eq!(page.countdown(), None);
    assert_eq!(system.saved.len(), 2);
    assert_eq!(system.saved[0].x, 1920);
    for _ in 0..20 {
        system.second(&mut page);
    }
    assert_eq!(system.screens[0].display.x, 1920);
}

#[test]
fn without_an_answer_the_previous_layout_returns() {
    let mut system = System::new();
    let before = system.screens.clone();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    for left in (1..15).rev() {
        system.second(&mut page);
        assert!(text(&page).contains(&format!("in {left} second")), "{left}");
    }
    system.second(&mut page);
    assert_eq!(page.countdown(), None);
    assert_eq!(system.screens, before);
    assert!(system.saved.is_empty());
    assert_eq!(page.trouble(), None, "that is what was announced");
}

#[test]
fn go_back_returns_at_once() {
    let mut system = System::new();
    let before = system.screens.clone();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    let asks = page.go_back();
    system.hear(&mut page, asks);
    assert_eq!(page.countdown(), None);
    assert_eq!(system.screens, before);
}

#[test]
fn a_yes_that_comes_too_late_says_so() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    system.mood = Mood::Late;
    let asks = page.keep();
    system.hear(&mut page, asks);
    for _ in 0..15 {
        system.second(&mut page);
    }
    assert_eq!(text(&page), "The previous one returns now.");
    system.catch_up(&mut page);
    assert_eq!(page.countdown(), None);
    assert_eq!(
        page.trouble().expect("trouble").text,
        "The time was up, so the previous layout is back."
    );
    assert!(system.saved.is_empty());
    assert_eq!(system.screens[0].display.x, 0);
}

#[test]
fn a_second_change_starts_the_time_anew_and_goes_back_to_the_first() {
    let mut system = System::new();
    let before = system.screens.clone();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    for _ in 0..5 {
        system.second(&mut page);
    }
    let asks = page.choose(SCALE, 1);
    system.hear(&mut page, asks);
    assert_eq!(text(&page), "The previous one returns in 15 seconds.");
    system.second(&mut page);
    assert_eq!(text(&page), "The previous one returns in 14 seconds.");
    let asks = page.go_back();
    system.hear(&mut page, asks);
    assert_eq!(system.screens, before);
}

#[test]
fn a_layout_the_compositor_refuses_changes_nothing() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let shown = page.pictures();
    system.mood = Mood::Refusing("Studio 27 can't show that.");
    let asks = page.choose(RESOLUTION, 3);
    system.hear(&mut page, asks);
    assert_eq!(page.countdown(), None);
    assert_eq!(page.pictures(), shown);
    let trouble = page.trouble().expect("trouble");
    assert_eq!(trouble.text, "Studio 27 can't show that.");
    assert!(!trouble.save);
}

#[test]
fn a_confirmed_layout_that_cant_be_saved_can_be_saved_later() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    system.can_save = false;
    let asks = page.keep();
    system.hear(&mut page, asks);
    let trouble = page.trouble().expect("trouble");
    assert_eq!(
        trouble.text,
        "The new layout is in place, but it isn't saved. The profile service isn't running."
    );
    assert!(trouble.save);
    page.leave();
    assert!(page.trouble().is_some(), "still true");
    system.can_save = true;
    let asks = page.save_again();
    system.hear(&mut page, asks);
    assert_eq!(page.trouble(), None);
    assert_eq!(system.saved[0].x, 1920);
}

#[test]
fn a_countdown_goes_on_when_settings_starts_again() {
    let mut system = System::new();
    let mut first = page(&mut system);
    let asks = drag(&mut first);
    system.hear(&mut first, asks);
    for _ in 0..6 {
        system.second(&mut first);
    }
    let mut second = Displays::new(first.save());
    system.show(&mut second);
    assert_eq!(text(&second), "The previous one returns in 9 seconds.");
    let countdown = second.countdown().expect("a countdown");
    assert_eq!((countdown.left, countdown.of), (9, 15));
}

#[test]
fn the_compositor_can_vanish_and_come_back() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = drag(&mut page);
    system.hear(&mut page, asks);
    page.gone("The desktop doesn't answer.".into());
    assert_eq!(page.countdown(), None);
    assert_eq!(
        page.words(),
        Some(("The desktop doesn't answer.".into(), true))
    );
    page.again();
    system.expire();
    system.show(&mut page);
    assert_eq!(page.pictures().len(), 2);
}

#[test]
fn unplugging_while_dragging_drops_nothing() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.grab(1);
    page.drag_to(-100.0, 0.0);
    system.screens.pop();
    system.show(&mut page);
    assert!(page.drop_here().is_empty());
    assert_eq!(page.pictures().len(), 1);
    assert_eq!(page.details().expect("one is left").title, "1: Studio 27");
}

#[test]
fn a_click_is_no_drag() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.grab(1);
    page.drag_to(1.0, 1.0);
    assert!(page.drop_here().is_empty());
    assert_eq!(page.details().expect("details").title, "2: Side 24");
    page.grab(1);
    page.drag_to(90.0, 50.0);
    page.let_go();
    assert!(page.drop_here().is_empty());
}

#[test]
fn dropped_where_it_was_nothing_happens() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.grab(1);
    page.drag_to(60.0, 0.0);
    page.drag_to(0.0, 0.0);
    assert_eq!(page.drop_here(), []);
}

#[test]
fn a_new_resolution_keeps_the_rate_and_closes_the_gap() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.choose(RESOLUTION, 2);
    let Some(Ask::Try { displays, .. }) = asks.first() else {
        panic!("{asks:?}")
    };
    let first = &displays[0];
    assert_eq!(
        (first.width, first.height, first.refresh),
        (1920, 1080, 60_000)
    );
    assert_eq!(displays[1].x, 1920);
}

#[test]
fn rates_that_look_the_same_are_there_once() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.choose(RESOLUTION, 2);
    system.hear(&mut page, asks);
    assert_eq!(
        page.details().expect("details").rate.options,
        ["59.94 Hz", "60 Hz"]
    );
    let asks = page.choose(RATE, 0);
    system.hear(&mut page, asks);
    assert_eq!(system.screens[0].display.refresh, 59_940);
}

#[test]
fn scale_and_rotation_change_the_room_a_screen_takes() {
    let mut system = System::new();
    let mut page = page(&mut system);
    let asks = page.choose(SCALE, 3);
    system.hear(&mut page, asks);
    assert_eq!(system.screens[1].display.x, 1280);
    let asks = page.choose(ROTATION, 1);
    system.hear(&mut page, asks);
    assert_eq!(system.screens[0].display.rotation, 90);
    assert_eq!(system.screens[1].display.x, 720);
    let picture = &page.pictures()[0];
    assert!(picture.height > picture.width, "{picture:?}");
}

#[test]
fn arrow_keys_move_the_selected_screen() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.select(1);
    let asks = page.nudge(Towards::Left);
    system.hear(&mut page, asks);
    assert_eq!(system.screens[1].display.x, 0);
    assert_eq!(system.screens[0].display.x, 1920);
}

#[test]
fn one_screen_always_stays_on() {
    let mut system = System::new();
    let mut page = page(&mut system);
    assert!(page.details().expect("details").can_turn_off);
    let asks = page.turn(false);
    system.hear(&mut page, asks);
    assert!(!system.screens[0].display.on);
    assert_eq!(
        system.screens[1].display.x, 0,
        "the other one is the desktop"
    );
    assert!(!page.pictures()[0].on);
    page.select(1);
    assert!(!page.details().expect("details").can_turn_off);
    assert!(page.turn(false).is_empty());
    page.select(0);
    let asks = page.turn(true);
    system.hear(&mut page, asks);
    assert!(system.screens[0].display.on);
    assert_eq!(system.screens[0].display.x, 1920);
}

#[test]
fn screens_that_arent_here_keep_their_settings() {
    let system = System::new();
    let mut work = system.screens[0].display.clone();
    work.name = "At work".into();
    let shown: Vec<Display> = system.screens.iter().map(|s| s.display.clone()).collect();
    let mut old = shown[0].clone();
    old.x = 77;
    let all = together(&[work.clone(), old], &shown);
    assert_eq!(all, [shown[0].clone(), shown[1].clone(), work]);
}

#[test]
fn night_light_is_one_of_three() {
    let mut page = Displays::new(Saved::default());
    let set = |key: &str, value: serde_json::Value| Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    };
    page.profile(NightLight::default(), Computers::All);
    assert_eq!(page.night(), Some(Night::Off));
    let hours = page.night_hours().expect("hours");
    assert_eq!(hours.options[hours.at], "From 20:00 to 07:00");
    let night = |key: &str, value: &str| Change::Set {
        key: key.into(),
        value: value.into(),
        computers: Computers::All,
    };
    assert_eq!(
        page.choose(HOURS, 0),
        [Ask::Change(vec![
            night("night-light.from", "18:00"),
            night("night-light.to", "08:00")
        ])]
    );
    assert_eq!(page.choose(HOURS, hours.at), []);
    assert_eq!(
        page.set_night(Night::Warm),
        [Ask::Change(vec![set("night-light.on", true.into())])]
    );
    assert_eq!(
        page.set_night(Night::Warmer),
        [Ask::Change(vec![
            set("night-light.on", true.into()),
            set("night-light.warmth", 2700.into())
        ])]
    );
    // As in the example profile.
    let amber = NightLight {
        on: true,
        warmth: 3600,
        ..NightLight::default()
    };
    page.profile(amber, Computers::All);
    assert_eq!(page.night(), Some(Night::Warm));
    assert_eq!(page.set_night(Night::Warm), [], "3600 stays 3600");
    assert_eq!(
        page.set_night(Night::Off),
        [Ask::Change(vec![set("night-light.on", false.into())])]
    );
}

/// `Super+P` has made the second screen show the same as the first one. That isn't off, and its place isn't forgotten.
#[test]
fn a_screen_that_shows_a_copy_keeps_its_place_in_the_profile() {
    let mut system = System::new();
    let copy = &mut system.screens[1];
    (copy.copy, copy.display.on) = (true, false);
    let mut page = page(&mut system);
    let shown: Vec<Display> = system.screens.iter().map(|s| s.display.clone()).collect();
    let asks = page.write(shown.clone());
    assert!(
        matches!(&asks[..], [Ask::Save { displays, .. }] if *displays == shown[..1]),
        "{asks:?}"
    );
}

/// A laptop with a projector.
fn two(show: Projection) -> Seen {
    let mut panel = screen("eDP-1", "Laptop", 0, 0, 1920, 1080, 60_000);
    let mut beam = screen("Beam 1", "Beam", 1920, 0, 1280, 720, 60_000);
    panel.display.on = show != Projection::OnlySecond;
    beam.display.on = matches!(show, Projection::Extend | Projection::OnlySecond);
    beam.copy = show == Projection::Duplicate;
    let plugged = [&panel, &beam].map(|screen| doma_desktop::Screen {
        name: screen.display.name.clone(),
        title: screen.title.clone(),
        built_in: screen.title == "Laptop",
        ..Default::default()
    });
    Seen {
        several: Several::of(&plugged, Some(show)),
        screens: vec![panel, beam],
        trial: None,
    }
}

#[test]
fn what_several_screens_show_is_chosen_from_a_list() {
    let mut page = Displays::new(Saved::default());
    page.seen(two(Projection::Extend));
    let choice = page.several().unwrap();
    assert_eq!((choice.name, choice.at), ("With two screens", 2));
    assert_eq!(
        choice.options,
        [
            "Laptop only",
            "Duplicate: the same picture",
            "Extend: one large desktop",
            "Second screen only"
        ]
    );
    // What is set already is no change. What makes a screen dark is on trial.
    assert_eq!(page.choose(PROJECTION, 2), []);
    let only = [Ask::Project(Projection::OnlyFirst, Some(SECONDS))];
    assert_eq!(page.choose(PROJECTION, 0), only);
    assert!(page.countdown().is_none(), "the taskbar asks");
    let both = [Ask::Project(Projection::Duplicate, None)];
    assert_eq!(page.choose(PROJECTION, 1), both);

    // Whoever has changed it, the page follows.
    page.select(1);
    page.seen(two(Projection::Duplicate));
    assert_eq!(page.several().unwrap().at, 1);
    let pictures = page.pictures();
    assert_eq!(
        (&*pictures[0].number, &*pictures[0].title),
        ("1 | 2", "The same picture")
    );
    assert!(pictures[0].selected && !pictures[0].behind && pictures[1].behind);
    assert_eq!(pictures[0].width, pictures[1].width);
    let details = page.details().unwrap();
    assert_eq!(details.title, "1 and 2: the same picture");
    assert_eq!(details.resolution.options[0], "1920 × 1080");
    // The size of both is the one of the first.
    let asks = page.choose(RESOLUTION, 1);
    let [Ask::Try { displays, .. }] = &*asks else {
        panic!("{asks:?}")
    };
    assert_eq!((displays[0].width, displays[0].on), (1280, true));

    let mut page = Displays::new(Saved::default());
    page.seen(two(Projection::OnlySecond));
    assert_eq!(page.several().unwrap().at, 3);
    let on: Vec<bool> = page.pictures().iter().map(|picture| picture.on).collect();
    assert_eq!(on, [false, true]);

    // With a single one, the page is as it always was.
    let mut alone = two(Projection::Extend);
    alone.screens.truncate(1);
    alone.several = Several::default();
    page.seen(alone);
    assert_eq!(page.several(), None);
}

#[test]
fn main_screen_keeps_its_place_when_unplugged_until_another_is_chosen() {
    let mut system = System::new();
    let mut page = page(&mut system);
    page.select(1);
    let asks = page.make_main();
    system.hear(&mut page, asks);
    assert!(system.trial.is_none());
    assert!(system.saved[1].main && !system.saved[0].main);
    let mut shown = vec![system.saved[0].clone()];
    assert!(together(&system.saved, &shown)[1].main);
    shown[0].main = true;
    let saved = together(&system.saved, &shown);
    assert!(saved[0].main && !saved[1].main);
}
