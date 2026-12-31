//! What the window shows, and what each click answers.

use super::alone::{APP, Alone};
use super::*;
use doma_keys::firefox::Place;
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};

type Said = Rc<RefCell<Vec<Option<usize>>>>;

fn open_at(site: &'static str, choices: Vec<Choice>, scale: f32) -> (Harness<Alone>, Said) {
    let said = Said::default();
    let tell = said.clone();
    let app = Harness::with(APP, scale, Value::Null, Vec::new(), move |_, cx| {
        let offer = Offer::new(Place::Window, 4, site, choices.clone());
        let tell = tell.clone();
        Alone::new(offer, cx, move |answer| tell.borrow_mut().push(answer))
    });
    (app, said)
}

fn open(what: Row, names: &[&str]) -> (Harness<Alone>, Said) {
    open_at("shop.example", rows(what, names), 1.0)
}

fn rows(what: Row, names: &[&str]) -> Vec<Choice> {
    let mut choices: Vec<Choice> = names.iter().map(|name| Choice::of(what, name)).collect();
    choices.push(Choice::new(Row::AnotherWay));
    choices
}

fn words(app: &Harness<Alone>) -> String {
    serde_json::to_string(&app.tree()).unwrap()
}

/// Opens it, waits until it can be answered, and clicks.
fn answer(what: Row, names: &[&str], click: impl Fn(&mut Harness<Alone>)) -> Vec<Option<usize>> {
    let (mut app, said) = open(what, names);
    app.pass(LOOK_FIRST);
    click(&mut app);
    assert!(app.windows().is_empty(), "it closes");
    said.take()
}

#[test]
fn somebody_with_1password_on_the_phone_hears_that_it_stays_here() {
    for isnt_on_phone in [false, true] {
        let app = Harness::with(APP, 1.0, Value::Null, Vec::new(), move |_, cx| {
            let choices = rows(Row::NewPasskey, &["sam"]);
            let offer = Offer {
                isnt_on_phone,
                ..Offer::new(Place::Window, 4, "shop.example", choices)
            };
            Alone::new(offer, cx, |_| {})
        });
        assert_eq!(app.has("passkey.phone"), isnt_on_phone);
    }
}

#[test]
fn the_first_line_has_the_site() {
    for (what, names, head, yes) in [
        (
            Row::Passkey,
            &["sam"][..],
            "Sign in at shop.example?",
            "Sign in",
        ),
        (
            Row::Passkey,
            &["sam", "sam-bot"],
            "Which passkey for shop.example?",
            "Sign in",
        ),
        (
            Row::NewPasskey,
            &["sam"],
            "Make a passkey for shop.example?",
            "Make passkey",
        ),
        (
            Row::HasPasskey,
            &["sam"],
            "You already have a passkey for shop.example.",
            "OK",
        ),
        (
            Row::Unlock,
            &[""],
            "shop.example asks for a passkey.",
            "Unlock Doma Keys...",
        ),
    ] {
        let (app, _) = open(what, names);
        assert_eq!(app.node("ask.text").name, head);
        assert_eq!(app.node("passkey.yes").name, yes);
        assert_eq!(app.node("passkey.key").name, "Use a security key");
        assert_eq!(app.has("passkey.cancel"), what != Row::HasPasskey);
        for name in names {
            assert!(words(&app).contains(name));
        }
    }
}

#[test]
fn each_click_has_its_answer() {
    let one = &["sam"];
    let click = |id: &'static str| move |app: &mut Harness<Alone>| app.click(id);
    assert_eq!(answer(Row::Passkey, one, click("passkey.yes")), [Some(0)]);
    assert_eq!(answer(Row::Passkey, one, click("passkey.key")), [Some(1)]);
    assert_eq!(answer(Row::Passkey, one, click("passkey.cancel")), [None]);
    assert_eq!(
        answer(Row::NewPasskey, one, |app| app.press("Return")),
        [Some(0)]
    );
    assert_eq!(
        answer(Row::NewPasskey, one, |app| app.press("Escape")),
        [None]
    );
    assert_eq!(
        answer(Row::HasPasskey, one, |app| app.close(WINDOW)),
        [None]
    );
    assert_eq!(answer(Row::Unlock, one, click("passkey.yes")), [Some(0)]);
    // One of several: a click and the button, the arrows, and a double-click.
    let two = &["sam", "sam-bot"];
    assert_eq!(answer(Row::Passkey, two, click("passkey.yes")), [Some(0)]);
    let second = |app: &mut Harness<Alone>| {
        app.click("passkey.list.1");
        app.click("passkey.yes");
    };
    assert_eq!(answer(Row::Passkey, two, second), [Some(1)]);
    assert_eq!(
        answer(Row::Passkey, two, |app| app.double_click("passkey.list.1")),
        [Some(1)]
    );
    assert_eq!(answer(Row::Passkey, two, click("passkey.key")), [Some(2)]);
}

#[test]
fn whoever_types_when_it_comes_has_answered_nothing() {
    let (mut app, said) = open(Row::NewPasskey, &["sam"]);
    app.press("Return");
    app.click("passkey.yes");
    app.pass(LOOK_FIRST);
    // It heard somebody, so it waits until they have stopped.
    app.press("Return");
    assert!(said.borrow().is_empty());
    app.pass(AFTER_KEYS);
    app.pass(AFTER_KEYS);
    app.press("Return");
    assert_eq!(said.take(), [Some(0)]);
    // Escape and the x work at once, because they give nothing away.
    let (mut app, said) = open(Row::NewPasskey, &["sam"]);
    app.press("Escape");
    assert_eq!(said.take(), [None]);
    // Somebody was in another window for a while.
    let (mut app, said) = open(Row::NewPasskey, &["sam"]);
    app.pass(LOOK_FIRST);
    app.leave_window(WINDOW);
    app.activate_window(WINDOW);
    app.press("Return");
    assert!(said.borrow().is_empty());
}

#[test]
fn what_a_newer_doma_offers_isnt_shown_and_keeps_its_number() {
    let choices = vec![
        Choice::of(Row::Other, "hologram"),
        Choice::of(Row::Passkey, "sam"),
        Choice::of(Row::Login, "sam"),
        Choice::of(Row::Passkey, "sam-bot"),
        Choice::new(Row::Other),
    ];
    let (mut app, said) = open_at("shop.example", choices, 1.0);
    assert!(!words(&app).contains("hologram") && !app.has("passkey.key"));
    app.pass(LOOK_FIRST);
    app.click("passkey.list.1");
    app.click("passkey.yes");
    assert_eq!(said.take(), [Some(3)]);
    // Nothing that it knows: there is only a way out.
    let (mut app, said) = open_at("shop.example", vec![Choice::new(Row::Other)], 1.0);
    app.pass(LOOK_FIRST);
    app.click("passkey.yes");
    assert!(said.borrow().is_empty());
    app.click("passkey.cancel");
    assert_eq!(said.take(), [None]);
}

#[test]
fn it_fits_at_every_size_and_with_every_name() {
    let long = "sam.with.a.very.long.name.that.goes.on.and.on@mail.department.example.org";
    let odd = "sam\n\u{202e}For bank.example";
    let many: Vec<String> = (0..12)
        .map(|at| format!("account {at}, from 12 November 2026"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for (what, names) in [
            (Row::Passkey, &[long][..]),
            (Row::Passkey, &[long, odd]),
            (Row::Passkey, &many),
            (Row::NewPasskey, &[long]),
            (Row::HasPasskey, &[odd]),
            (Row::Unlock, &[""]),
        ] {
            let site = "a-very-long-name-of-a-website.with-more-of-it.shop.example";
            // The harness fails for a mistake in the layout.
            let (mut app, _) = open_at(site, rows(what, names), scale);
            app.pass(LOOK_FIRST);
            let words = words(&app);
            assert!(
                !words.contains('\u{202e}') && !words.contains("\\n"),
                "{words}"
            );
            let (width, height) = app.size_of(WINDOW);
            assert!(
                (width - WIDTH).abs() < 2.0 && height < 330.0,
                "{width} x {height}"
            );
        }
    }
}
