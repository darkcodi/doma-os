//! What the windows show: the board with the counters above it, and the three dialogs.

use crate::app::{Dialog, Minesweeper};
use crate::board::{Board, Field};
use crate::game::{Phase, Shown};
use crate::levels::{FEWEST_MINES, HIGH, Level, Size, WIDE};
use crate::panel::{Counter, Face, Mood};
use doma_toolkit::*;

/// The window, and the dialogs over it.
pub const MAIN: &str = "minesweeper";
pub const CUSTOM: &str = "minesweeper.custom";
pub const BEST: &str = "minesweeper.best-times";
pub const NAME: &str = "minesweeper.fastest";

pub const BOARD: &str = "minesweeper.board";
pub const LEFT: &str = "minesweeper.mines-left";
pub const SECONDS: &str = "minesweeper.seconds";
/// The face. It also says how the game goes: `ready`, `running`, `won` or `lost`.
pub const FACE: &str = "minesweeper.face";

/// What is in the menus and in the dialogs.
pub mod ids {
    pub const NEW: &str = "minesweeper.new";
    pub const LEVELS: [&str; 3] = [
        "minesweeper.beginner",
        "minesweeper.intermediate",
        "minesweeper.expert",
    ];
    pub const OWN: &str = "minesweeper.custom-board";
    pub const QUESTIONS: &str = "minesweeper.question-marks";
    pub const TIMES: &str = "minesweeper.show-best-times";
    pub const CLOSE: &str = "minesweeper.close";
    pub const ABOUT: &str = "minesweeper.about";
    pub const HIGH: &str = "custom.height";
    pub const WIDE: &str = "custom.width";
    pub const MINES: &str = "custom.mines";
    pub const CUSTOM_OK: &str = "custom.ok";
    pub const CUSTOM_CANCEL: &str = "custom.cancel";
    pub const RESET: &str = "best-times.reset";
    pub const BEST_OK: &str = "best-times.ok";
    pub const NAME: &str = "fastest.name";
    pub const NAME_OK: &str = "fastest.ok";
}

/// The ID of the field in this row and column, counted from 0. People, and so its name and its ID, count from 1.
pub fn field_id(row: usize, column: usize) -> String {
    format!("minesweeper.field.{}.{}", row + 1, column + 1)
}

/// What is said of a field to somebody who doesn't see it.
fn words(shown: Shown) -> String {
    match shown {
        Shown::Closed => "Closed",
        Shown::Flag => "Flag",
        Shown::Question => "Question mark",
        Shown::Open(0) => "Empty",
        Shown::Open(mines) => return mines.to_string(),
        Shown::Mine => "Mine",
        Shown::Hit => "Mine that was hit",
        Shown::WrongFlag => "Wrong flag",
    }
    .to_owned()
}

fn place(at: usize, wide: usize) -> String {
    format!("Row {}, column {}", at / wide + 1, at % wide + 1)
}

pub fn windows(app: &Minesweeper, look: &Look) -> Vec<WindowSpec> {
    let main = WindowSpec {
        size: Extent::Fit,
        min_size: (0.0, 0.0),
        resizable: false,
        ..WindowSpec::new(MAIN, crate::APP.name, 0.0, 0.0)
    };
    let sizes = &look.size.minesweeper;
    let dialog = app.dialog.as_ref().map(|dialog| match dialog {
        Dialog::Custom(_) => WindowSpec::dialog(CUSTOM, "Custom board", MAIN, sizes.custom),
        Dialog::Best => WindowSpec::dialog(BEST, "Best times", MAIN, sizes.best),
        Dialog::Name(..) => WindowSpec::dialog(NAME, "Best time", MAIN, sizes.name),
    });
    [main].into_iter().chain(dialog).collect()
}

fn menus(app: &Minesweeper) -> View {
    let levels = Level::ALL.into_iter().zip(ids::LEVELS);
    let levels = levels.map(|(level, id)| {
        MenuItem::new(id, level.name()).chosen(app.choices.level() == Some(level))
    });
    let own = MenuItem::new(ids::OWN, "Custom…").chosen(app.choices.level().is_none());
    let game = [MenuItem::new(ids::NEW, "New").keys("F2"), MenuItem::line()]
        .into_iter()
        .chain(levels)
        .chain([
            own,
            MenuItem::line(),
            MenuItem::new(ids::QUESTIONS, "Marks (?)").checked(app.choices.questions),
            MenuItem::line(),
            MenuItem::new(ids::TIMES, "Best times…"),
            MenuItem::line(),
            MenuItem::new(ids::CLOSE, "Close").keys("Alt+W"),
        ]);
    menu_bar([
        Menu::new("minesweeper.menu.game", "Game", game),
        Menu::help("minesweeper"),
    ])
}

/// The counters, and the face between them.
fn above(app: &Minesweeper, look: &Look) -> View {
    let sizes = &look.size.minesweeper;
    let [wide, high] = sizes.digit;
    let counter = |id, role, name, number: i32| {
        View::of(id, role, Counter(number))
            .name(name)
            .value(number.to_string())
            .surface(Part::MinesCounter)
            .size(wide * 3.0 + 2.0, high + 2.0)
            .rigid()
    };
    let (mood, value) = match app.game.phase() {
        Phase::Won => (Mood::Won, "won"),
        Phase::Lost => (Mood::Lost, "lost"),
        phase => {
            let mood = if app.held.is_some() {
                Mood::HoldsBreath
            } else {
                Mood::Smiles
            };
            (
                mood,
                if phase == Phase::Ready {
                    "ready"
                } else {
                    "running"
                },
            )
        }
    };
    let face = View::of(FACE, Kit::Button, Face(mood))
        .name("New game")
        .value(value)
        .size(sizes.face, sizes.face)
        .rigid();
    let [above, beside] = sizes.above;
    row([
        counter(LEFT, Kit::Status, "Mines left", app.game.left()),
        face,
        counter(SECONDS, Kit::Timer, "Seconds", app.seconds as i32),
    ])
    .justify(Justify::Between)
    .surface(Part::MinesHollow)
    .paddings(above, beside, above, beside)
}

fn board(app: &Minesweeper, look: &Look) -> View {
    let game = &app.game;
    let Size { wide, high, .. } = game.size();
    let side = look.size.minesweeper.field;
    let held = |at| {
        app.held.is_some_and(|(held, around)| {
            game.can_open(at)
                && (held == at || around && game.around(held).any(|other| other == at))
        })
    };
    let field = |at: usize| {
        let shown = game.shown(at);
        let field = Field {
            shown,
            held: held(at),
        };
        View::of(field_id(at / wide, at % wide), Kit::Cell, field)
            .name(place(at, wide))
            .value(words(shown))
            .size(side, side)
            .rigid()
    };
    let rows = (0..high).map(|row| fields((0..wide).map(|column| field(row * wide + column))));
    let cursor = app.cursor;
    let board = Board {
        wide,
        high,
        is_on: game.is_on(),
        numbers: (0..wide * high).map(|at| game.is_number(at)).collect(),
        cursor,
        shows_cursor: app.shows_cursor,
    };
    let board = View::of(BOARD, Kit::Grid, board)
        .name("Board")
        .value(format!(
            "{}: {}",
            place(cursor, wide),
            words(game.shown(cursor))
        ))
        .first_focus()
        .children(rows)
        .rigid();
    column([board]).surface(Part::MinesHollow).rigid()
}

fn fields(fields: impl Iterator<Item = View>) -> View {
    row(fields).rigid()
}

pub fn main_view(app: &Minesweeper, look: &Look) -> View {
    let around = look.size.minesweeper.around;
    // At some scales the window is a pixel wider than this. That pixel stays free, and no field grows by it.
    let all = column([above(app, look), board(app, look)]).gap(around);
    column([
        menus(app),
        row([all.rigid()]).align(Align::Start).padding(around),
    ])
}

/// The size of a board of your own, and what it can be.
pub fn custom(size: Size, look: &Look) -> View {
    let number = |id, name, value: usize, (least, most): (usize, usize)| {
        let field = number_field(id, value as f64, least as f64..=most as f64)
            .width(look.size.minesweeper.number)
            .rigid();
        line(
            name,
            row([field, text(format!("{least} to {most}")).soft()]).gap(8.0),
        )
    };
    let mut lines = [
        number(ids::HIGH, "Height:", size.high, HIGH),
        number(ids::WIDE, "Width:", size.wide, WIDE),
        number(
            ids::MINES,
            "Mines:",
            size.mines,
            (FEWEST_MINES, size.most_mines()),
        ),
    ];
    if let Some(field) = lines[0][1].children.first_mut() {
        field.first_focus = true;
    }
    dialog(
        "minesweeper",
        [form(lines).label_width(Track::Fit)],
        [
            button(ids::CUSTOM_OK, "OK").on_return(),
            button(ids::CUSTOM_CANCEL, "Cancel").on_escape(),
        ],
    )
}

pub fn best(app: &Minesweeper, look: &Look) -> View {
    let [level_wide, time_wide] = look.size.minesweeper.time;
    let lines = Level::ALL.map(|level| {
        let best = app.best.of(level);
        let id = level.name().to_lowercase();
        row([
            text(format!("{}:", level.name())).width(level_wide).rigid(),
            label(format!("best-times.{id}"), seconds(best.seconds))
                .width(time_wide)
                .rigid(),
            label(format!("best-times.{id}.name"), best.name.as_str())
                .cut_end()
                .grow(),
        ])
    });
    dialog(
        "minesweeper",
        [column(lines).gap(6.0)],
        [
            button(ids::RESET, "Reset scores"),
            button(ids::BEST_OK, "OK")
                .on_return()
                .on_escape()
                .first_focus(),
        ],
    )
}

fn seconds(seconds: u32) -> String {
    match seconds {
        1 => "1 second".into(),
        _ => format!("{seconds} seconds"),
    }
}

pub fn name(level: Level, name: &str) -> View {
    let level = level.name().to_lowercase();
    let field = text_field(ids::NAME, name).name("Your name").first_focus();
    dialog(
        "minesweeper",
        [
            paragraph(format!(
                "You have the fastest time for {level} level. Please enter your name."
            ))
            .id("fastest.words"),
            field.margins(8.0, 0.0, 0.0, 0.0),
        ],
        [button(ids::NAME_OK, "OK").on_return()],
    )
}
