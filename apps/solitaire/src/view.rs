//! What the windows show: the table with its cards and the status bar below it, and the three dialogs.

use crate::app::{Dialog, Options, Party, Solitaire};
use crate::cards::{Card, KING};
use crate::faces::Back;
use crate::felt::{BackChoice, Felt, Lifted, Lying, Won};
use crate::game::{Draw, Move, Pile, ROWS, SUITS, Scoring, Table};
use crate::places::{Places, Spot, What as Lies};
use doma_toolkit::*;

/// The window, and the dialogs over it.
pub const MAIN: &str = "solitaire";
pub const DECK: &str = "solitaire.deck";
pub const OPTIONS: &str = "solitaire.options";
pub const AGAIN: &str = "solitaire.again";

pub const TABLE: &str = "solitaire.table";

/// What is in the menus, in the status bar and in the dialogs.
pub mod ids {
    pub const DEAL: &str = "solitaire.deal";
    pub const UNDO: &str = "solitaire.undo";
    pub const DECK: &str = "solitaire.show-deck";
    pub const OPTIONS: &str = "solitaire.show-options";
    pub const CLOSE: &str = "solitaire.close";
    pub const ABOUT: &str = "solitaire.about";
    pub const PASS: &str = "solitaire.pass";
    pub const SCORE: &str = "solitaire.score";
    pub const TIME: &str = "solitaire.time";
    pub const DECK_OK: &str = "deck.ok";
    pub const DECK_CANCEL: &str = "deck.cancel";
    pub const DRAW_ONE: &str = "options.draw-one";
    pub const DRAW_THREE: &str = "options.draw-three";
    pub const STANDARD: &str = "options.standard";
    pub const VEGAS: &str = "options.vegas";
    pub const NO_SCORE: &str = "options.no-score";
    pub const TIMED: &str = "options.timed";
    pub const STATUS_BAR: &str = "options.status-bar";
    pub const OPTIONS_OK: &str = "options.ok";
    pub const OPTIONS_CANCEL: &str = "options.cancel";
    pub const AGAIN_DEAL: &str = "again.deal";
    pub const AGAIN_NO: &str = "again.no";
}

/// The ID of an open card, wherever it lies.
pub fn card_id(card: Card) -> String {
    format!("solitaire.card.{}", card.id())
}

/// The ID of a closed card. Piles and cards are counted from 1.
pub fn closed_id(pile: usize, number: usize) -> String {
    format!("solitaire.closed.{pile}.{number}")
}

/// The ID of a place, whether or not cards are on it.
pub fn pile_id(pile: Pile) -> String {
    match pile {
        Pile::Pack => "solitaire.pack".into(),
        Pile::Open => "solitaire.open".into(),
        Pile::Suit(at) => format!("solitaire.suit.{}", at + 1),
        Pile::Row(at) => format!("solitaire.pile.{}", at + 1),
    }
}

pub fn back_id(back: Back) -> String {
    format!("deck.{}", back.name().to_lowercase().replace(' ', "-"))
}

pub fn windows(app: &Solitaire, look: &Look) -> Vec<WindowSpec> {
    let ([wide, high], sizes) = (look.size.open.solitaire, &look.size.solitaire);
    let [least_wide, least_high] = sizes.least;
    let main = WindowSpec::new(MAIN, crate::APP.name, wide, high).min_size(least_wide, least_high);
    let dialog = app.dialog.as_ref().map(|dialog| match dialog {
        Dialog::Deck(_) => WindowSpec {
            size: Extent::Fit,
            ..WindowSpec::dialog(DECK, "Deck", MAIN, 0.0)
        },
        Dialog::Options(_) => WindowSpec::dialog(OPTIONS, "Options", MAIN, sizes.options),
        Dialog::Again => WindowSpec::alert(AGAIN, crate::APP.name, MAIN),
    });
    [main].into_iter().chain(dialog).collect()
}

fn menus(app: &Solitaire) -> View {
    menu_bar([
        Menu::new(
            "solitaire.menu.game",
            "Game",
            [
                MenuItem::new(ids::DEAL, "Deal").keys("F2"),
                MenuItem::line(),
                MenuItem::new(ids::UNDO, "Undo")
                    .keys("Ctrl+Z")
                    .enabled(app.game.can_undo()),
                MenuItem::new(ids::DECK, "Deck…"),
                MenuItem::new(ids::OPTIONS, "Options…"),
                MenuItem::line(),
                MenuItem::new(ids::CLOSE, "Close").keys("Alt+W"),
            ],
        ),
        Menu::help("solitaire"),
    ])
}

fn count(cards: usize) -> String {
    match cards {
        0 => "Empty".into(),
        1 => "1 card".into(),
        _ => format!("{cards} cards"),
    }
}

/// One thing on the table, with what is said of it to somebody who doesn't see it.
fn lying(spot: &Spot, app: &Solitaire, scale: f32) -> View {
    let table = app.game.table();
    let (id, name, value) = match (spot.what, spot.pile) {
        (Lies::Open { card, .. }, _) => (card_id(card), card.to_string(), None),
        (Lies::Closed { number, .. }, Pile::Row(row)) => {
            (closed_id(row + 1, number), "Closed card".to_owned(), None)
        }
        (_, pile) => {
            let (name, value) = match pile {
                Pile::Pack => ("Pack".to_owned(), count(table.pack.len())),
                Pile::Open => ("Open cards".to_owned(), count(table.open.len())),
                Pile::Suit(at) => (format!("Suit {}", at + 1), count(table.suits[at].len())),
                Pile::Row(at) => (
                    format!("Pile {}", at + 1),
                    count(table.rows[at].cards.len()),
                ),
            };
            (pile_id(pile), name, Some(value))
        }
    };
    let own = Lying {
        what: spot.what,
        back: app.back,
        goes_on: app.game.can_pass(),
    };
    // The places are whole pixels already.
    let logical = |px: i32| px as f32 / scale;
    let view = View::of(id, Kit::Image, own)
        .name(name)
        .at(logical(spot.place.x), logical(spot.place.y))
        .size(logical(spot.place.width), logical(spot.shows))
        .rigid();
    match value {
        Some(value) => view.value(value),
        None => view,
    }
}

/// The table fills the window between the menu and the status bar.
fn table_size(app: &Solitaire, cx: &ViewCx) -> Size {
    let (wide, high) = cx.window_size();
    let sizes = &cx.look().size;
    let mut high = cx.px(high) - cx.px(sizes.menu.bar);
    if app.options.status_bar {
        high -= cx.px(sizes.list.status);
    }
    Size::new(cx.px(wide), high.max(0))
}

/// The cards in the order in which they jump: the kings, in turn over the suits, then the queens, down to the aces.
fn in_turn(table: &Table, places: &Places) -> Vec<(Card, Point)> {
    let mut cards = Vec::new();
    for below in 0..usize::from(KING) {
        for (at, suit) in table.suits.iter().enumerate() {
            if let Some(card) = suit.iter().rev().nth(below) {
                cards.push((*card, places.of(Pile::Suit(at)).origin()));
            }
        }
    }
    cards
}

fn felt(app: &Solitaire, cx: &ViewCx) -> View {
    let (table, scale) = (app.game.table(), cx.scale());
    let places = Places::new(table, table_size(app, cx), scale, cx.look());
    let spots = places.spots(app.lifted);
    let piles = || {
        let suits = (0..SUITS).map(Pile::Suit);
        suits.chain((0..ROWS).map(Pile::Row))
    };
    let lifted = app.lifted.map(|(from, count)| {
        let free = table.free(from);
        let goals = piles().filter(|to| {
            app.game.can(Move::Take {
                from,
                count,
                to: *to,
            })
        });
        Lifted {
            cards: free[free.len().saturating_sub(count)..].to_vec(),
            step: places.step(from),
            goals: goals.map(|to| places.goal(to)).collect(),
        }
    });
    // From the lowest card that it is about to the one on top.
    let around = |(pile, count): (Pile, usize)| {
        places
            .place_from_top(pile, count)
            .union(places.place_from_top(pile, 1))
    };
    let cursor = app.cursor;
    let won = app.party.map(|party| Won {
        // Another win looks different, and the same one always the same.
        seed: app.game.kept().seed,
        cards: in_turn(table, &places),
        goes_on: party == Party::GoesOn,
    });
    let children: Vec<View> = spots.iter().map(|spot| lying(spot, app, scale)).collect();
    let state = match won.as_ref().map(|won| won.goes_on) {
        Some(true) => "The cards jump",
        _ if app.game.is_won() => "Won",
        _ => "Running",
    };
    let felt = Felt {
        spots,
        lifted,
        cursor: app
            .shows_cursor
            .then(|| around((cursor.pile, cursor.count))),
        taken: cursor.taken.map(around),
        won,
    };
    View::of(TABLE, Kit::Canvas, felt)
        .name("Table")
        .value(state)
        .first_focus()
        .clip()
        .children(children)
        .grow()
}

fn status(app: &Solitaire, look: &Look) -> View {
    let game = &app.game;
    let pass = game.passes();
    let pass = pass.map(|(pass, last)| format!("Pass {pass} of {last} through the pack"));
    let score = game.score().map(|score| match game.rules().scoring {
        Scoring::Vegas if score < 0 => format!("Score: -${}", -score),
        Scoring::Vegas => format!("Score: ${score}"),
        _ => format!("Score: {score}"),
    });
    let time = game.rules().timed;
    let time = time.then(|| format!("Time: {}", game.seconds()));
    let sizes = &look.size.solitaire;
    let panel = |id: &str, words: Option<String>, wide: f32| {
        words.map(|words| label(id, words).width(wide))
    };
    let parts = [
        Some(label(ids::PASS, pass.unwrap_or_default())),
        panel(ids::SCORE, score, sizes.score),
        panel(ids::TIME, time, sizes.time),
    ];
    status_bar(parts.into_iter().flatten())
}

pub fn main_view(app: &Solitaire, cx: &ViewCx) -> View {
    let bar = app.options.status_bar.then(|| status(app, cx.look()));
    column([menus(app), felt(app, cx)].into_iter().chain(bar))
}

/// All backs in two rows, and the chosen one with a line around it.
pub fn deck(chosen: Back, look: &Look) -> View {
    let sizes = &look.size.solitaire;
    let [wide, high] = sizes.card.map(|side| side + 4.0 * sizes.mark);
    let choice = |back: &Back| {
        let choice = View::of(back_id(*back), Kit::RadioButton, BackChoice(*back))
            .name(back.name())
            .checked(*back == chosen)
            .size(wide, high)
            .rigid();
        match *back == chosen {
            true => choice.first_focus(),
            false => choice,
        }
    };
    let rows = Back::ALL.chunks(Back::ALL.len() / 2);
    let rows = rows.map(|backs| row(backs.iter().map(choice)).gap(sizes.decks));
    let backs = column(rows)
        .gap(sizes.decks)
        .id("deck.backs")
        .name("Backs")
        .role(Kit::RadioGroup);
    column([
        backs,
        buttons([
            button(ids::DECK_OK, "OK").on_return(),
            button(ids::DECK_CANCEL, "Cancel").on_escape(),
        ]),
    ])
    .gap(sizes.decks)
    .padding(sizes.decks)
}

pub(crate) fn options(options: &Options) -> View {
    let rules = options.rules;
    let draw = |id, words, own| radio(id, words, rules.draw == own);
    let score = |id, words, own| radio(id, words, rules.scoring == own);
    let gap = Look::built_in().size.unit * 2.0;
    column([
        row([
            group(
                "options.draw.box",
                "Draw",
                [radios(
                    "options.draw",
                    "Draw",
                    [
                        draw(ids::DRAW_ONE, "One card", Draw::One),
                        draw(ids::DRAW_THREE, "Three cards", Draw::Three),
                    ],
                )],
            )
            .share(1.0),
            group(
                "options.scoring.box",
                "Scoring",
                [radios(
                    "options.scoring",
                    "Scoring",
                    [
                        score(ids::STANDARD, "Standard", Scoring::Standard),
                        score(ids::VEGAS, "Vegas", Scoring::Vegas),
                        score(ids::NO_SCORE, "None", Scoring::None),
                    ],
                )],
            )
            .share(1.0),
        ])
        .align(Align::Stretch)
        .gap(gap),
        column([
            check_box(ids::TIMED, "Timed game", rules.timed),
            check_box(ids::STATUS_BAR, "Status bar", options.status_bar),
        ]),
        note("If you change how to draw, score or time, new cards are dealt.").id("options.note"),
        buttons([
            button(ids::OPTIONS_OK, "OK").on_return(),
            button(ids::OPTIONS_CANCEL, "Cancel").on_escape(),
        ]),
    ])
    .gap(gap)
    .padding(gap)
}

pub fn again() -> View {
    alert(
        "again",
        "question",
        "Do you want to deal again?",
        "",
        [
            button(ids::AGAIN_DEAL, "Yes").on_return(),
            button(ids::AGAIN_NO, "No").on_escape(),
        ],
    )
}
