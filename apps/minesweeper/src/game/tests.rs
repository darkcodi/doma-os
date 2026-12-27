use super::*;
use crate::levels::Level;

/// A board as a drawing: `*` is a mine, and anything else is none.
fn board(rows: &[&str]) -> Game {
    let mines: Vec<bool> = rows.concat().chars().map(|sign| sign == '*').collect();
    let size = Size {
        wide: rows[0].len(),
        high: rows.len(),
        mines: mines.iter().filter(|mine| **mine).count(),
    };
    let fields = mines.iter().map(|mine| Field {
        mine: *mine,
        ..Field::default()
    });
    Game {
        size,
        fields: fields.collect(),
        phase: Phase::Ready,
    }
}

/// What shows, a letter for each field: `#` closed, `P` a flag, `?`, `.` for no mine near, `*` a mine, `!` the one that was
/// hit, and `X` a wrong flag.
fn shows(game: &Game) -> Vec<String> {
    let sign = |at| match game.shown(at) {
        Shown::Closed => '#',
        Shown::Flag => 'P',
        Shown::Question => '?',
        Shown::Open(0) => '.',
        Shown::Open(mines) => char::from(b'0' + mines),
        Shown::Mine => '*',
        Shown::Hit => '!',
        Shown::WrongFlag => 'X',
    };
    let row = |row| {
        (0..game.size.wide)
            .map(|column| sign(row * game.size.wide + column))
            .collect()
    };
    (0..game.size.high).map(row).collect()
}

#[test]
fn every_level_has_its_mines_and_a_seed_its_board() {
    for level in Level::ALL {
        let size = level.size();
        for seed in 0..50 {
            let game = Game::new(size, seed);
            assert_eq!(game.mines().len(), size.mines);
            assert_eq!(game, Game::new(size, seed));
            assert_ne!(game.mines(), Game::new(size, seed + 1).mines());
        }
    }
    // Boards that somebody has already played stay what they are, and so does the one of the case.
    let first = Game::new(Level::Beginner.size(), 1).mines();
    assert_eq!(first, SEED_ONE);
}

/// Changing it changes the board that `tests/cases/minesweeper/win.toml` plays on.
const SEED_ONE: [usize; 10] = [0, 28, 37, 38, 45, 60, 62, 66, 71, 78];

#[test]
fn mines_are_everywhere_equally_often() {
    let size = Level::Beginner.size();
    let mut often = [0; 81];
    for seed in 0..8100 {
        for at in Game::new(size, seed).mines() {
            often[at] += 1;
        }
    }
    // A thousand times each. The deviation is about 30.
    assert!(often.iter().all(|n| (850..1150).contains(n)), "{often:?}");
}

#[test]
fn the_first_click_never_hits_a_mine() {
    let size = Level::Expert.size();
    for seed in 0..100 {
        for at in [0, 17, 479] {
            let mut game = Game::new(size, seed);
            game.open(at);
            assert_eq!(game.phase(), Phase::Running);
            assert_eq!(game.mines().len(), 99);
        }
    }
    let mut game = board(&["*#", "*#", "##"]);
    game.open(2);
    assert_eq!(game.mines(), [0, 1], "it went to the first free field");
    assert_eq!(shows(&game), ["##", "2#", "##"]);
    // The second one does.
    game.open(1);
    assert_eq!(game.phase(), Phase::Lost);
    assert_eq!(shows(&game), ["*!", "2#", "##"]);
}

#[test]
fn an_empty_field_opens_everything_around_it() {
    let mut game = board(&["......", "......", "....*.", "......", "*.....", "......"]);
    game.mark(5, true);
    game.mark(17, true);
    game.mark(17, true);
    game.open(0);
    let expected = [".....P", "...111", "...1#?", "11.111", "#1....", "#1...."];
    assert_eq!(shows(&game), expected, "a flag stays closed");
    game.mark(5, true);
    game.mark(5, true);
    game.open(5);
    game.open(17);
    game.open(30);
    assert_eq!(game.phase(), Phase::Won);
    let expected = ["......", "...111", "...1P1", "11.111", "P1....", "11...."];
    assert_eq!(shows(&game), expected, "the mines have flags now");
    assert_eq!(game.left(), 0);
}

#[test]
fn both_buttons_open_the_neighbours_once_the_flags_are_there() {
    let rows = ["*..", "...", "..*"];
    let mut game = board(&rows);
    game.open(4);
    game.open_around(4);
    assert_eq!(shows(&game), ["###", "#2#", "###"], "no flag yet");
    game.mark(0, true);
    game.open_around(4);
    assert_eq!(shows(&game), ["P##", "#2#", "###"], "one is too few");
    game.mark(8, true);
    game.mark(2, true);
    game.open_around(4);
    assert_eq!(shows(&game), ["P#P", "#2#", "##P"], "three are too many");
    game.mark(2, false);
    game.open_around(1);
    game.open_around(4);
    assert_eq!(game.phase(), Phase::Won);
    assert_eq!(shows(&game), ["P1.", "121", ".1P"]);

    // With wrong flags, every mine that this opens was hit.
    let mut game = board(&rows);
    game.open(4);
    game.mark(1, true);
    game.mark(2, true);
    game.open_around(4);
    assert_eq!(game.phase(), Phase::Lost);
    assert_eq!(shows(&game), ["!XX", "121", ".1!"]);
    let after = game.clone();
    game.open(1);
    game.mark(1, true);
    game.open_around(4);
    assert_eq!(game, after, "nothing happens after the end");
}

#[test]
fn marks_go_round_and_the_counter_goes_below_zero() {
    let mut game = board(&["*...", "...."]);
    let mut seen = Vec::new();
    for questions in [true, true, true, false, false] {
        game.mark(0, questions);
        seen.push((game.shown(0), game.left()));
    }
    let expected = [
        (Shown::Flag, 0),
        (Shown::Question, 1),
        (Shown::Closed, 1),
        (Shown::Flag, 0),
        (Shown::Closed, 1),
    ];
    assert_eq!(seen, expected);
    for at in 1..4 {
        game.mark(at, true);
    }
    assert_eq!(game.left(), -2);
    assert_eq!(game.phase(), Phase::Ready, "marks don't start the game");
    game.open(1);
    assert_eq!(game.phase(), Phase::Ready, "a flag protects its field");
}

#[test]
fn a_question_mark_protects_nothing() {
    let mut game = board(&["*...", "...."]);
    game.open(1);
    game.mark(0, true);
    game.mark(0, true);
    game.open(0);
    assert_eq!(shows(&game), ["!1##", "####"]);
}

#[test]
fn the_smallest_and_the_fullest_boards() {
    let one = |mines| {
        Game::new(
            Size {
                wide: 1,
                high: 1,
                mines,
            },
            3,
        )
    };
    let mut game = one(0);
    game.open(0);
    assert_eq!((game.phase(), game.shown(0)), (Phase::Won, Shown::Open(0)));
    // The mine can't go anywhere.
    let mut game = one(1);
    game.open(0);
    assert_eq!((game.phase(), game.shown(0)), (Phase::Lost, Shown::Hit));

    let full = |mines| {
        Game::new(
            Size {
                wide: 9,
                high: 9,
                mines,
            },
            3,
        )
    };
    let mut game = full(81);
    game.open(40);
    assert_eq!(game.phase(), Phase::Lost);
    assert_eq!(full(1000).mines().len(), 81);
    let mut game = full(80);
    game.open(40);
    assert_eq!(game.phase(), Phase::Won, "there was only one to open");
    assert_eq!(game.shown(40), Shown::Open(8));
}
