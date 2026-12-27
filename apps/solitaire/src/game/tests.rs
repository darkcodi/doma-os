use super::*;
use crate::cards::Suit::{self, Clubs, Diamonds, Hearts, Spades};
use std::collections::HashSet;

/// A game with the usual rules that is won, from the deal to the last king.
const WON: (u64, &str) = (
    62,
    "p4-p3 t4 p6-p2 t6 d d o-p7 d d o-p4 o-p5 d d o-p3 o-p6 o-s1 o-p6 p5-p6*2 t5 p5-p2 t5 p5-p4 t5 p3-p5*3 t3 p5-p4*4 t5 d \
     p5-p6 p7-p6*2 t7 p4-p7*7 t4 p2-p5*3 t2 p1-p2 o-p6 o-p1 p6-p1*9 t6 p4-s1 t4 o-p2 p7-p2*8 t7 d p4-s2 p7-s2 t7 o-p1 r d d \
     d d o-s2 o-s3 p2-s3 p1-s3 p6-s3 t6 p6-s4 t6 o-s4 p7-s3 t7 p2-s4 p1-s2 d p7-s2 t7 p7-s1 t7 p2-p7*9 p7-s1 p1-s1 p1-s2 \
     p3-s2 t3 o-s2 o-s2 o-s2 o-s4 p7-s4 o-s4 o-s3 p7-s1 p1-s1 p7-s4 p7-s1 p1-s4 p1-s1 p7-s4 p6-p1 t6 r d o-s3 o-p2 o-s1 \
     p6-s3 p1-s3 p7-s3 p7-s2 p3-p7 d p5-s3 p5-s2 p1-s4 p7-s4 p7-s3 p1-s1 p1-s4 p2-s4 p7-s2 p5-s3 o-s1 p1-s1",
);

fn card(suit: Suit, rank: u8) -> Card {
    Card { suit, rank }
}

fn row(closed: usize, cards: &[Card]) -> Row {
    Row {
        closed,
        cards: cards.to_vec(),
    }
}

fn game(rules: Rules, table: Table) -> Game {
    Game {
        table: Table { pass: 1, ..table },
        ..Game::deal(1, rules)
    }
}

fn rules(draw: Draw, scoring: Scoring) -> Rules {
    Rules {
        draw,
        scoring,
        timed: false,
    }
}

fn take(from: Pile, count: usize, to: Pile) -> Move {
    Move::Take { from, count, to }
}

#[test]
fn a_deal_has_every_card_once_and_belongs_to_its_number() {
    for seed in 0..50 {
        let table = Table::new(seed);
        let rows = table.rows.iter().enumerate();
        for (at, row) in rows {
            assert_eq!((row.cards.len(), row.closed), (at + 1, at));
        }
        assert_eq!(table.pack.len(), 24);
        let in_rows = table.rows.iter().flat_map(|row| &row.cards);
        let all: HashSet<Card> = table.pack.iter().chain(in_rows).copied().collect();
        assert_eq!(all.len(), 52);
        assert_eq!(table, Table::new(seed));
        assert_ne!(table, Table::new(seed + 1));
    }
    // Files and cases have such numbers. They have to mean the same deal in every version.
    let tops = Table::new(1)
        .rows
        .map(|row| row.cards[row.closed].to_string());
    assert_eq!(
        tops,
        [
            "4 of hearts",
            "Jack of diamonds",
            "8 of diamonds",
            "8 of spades",
            "2 of diamonds",
            "2 of clubs",
            "5 of diamonds"
        ]
    );
}

#[test]
fn in_a_pile_each_card_goes_on_the_next_one_of_the_other_color() {
    for below in Card::all() {
        for above in Card::all().filter(|above| *above != below) {
            let mut table = Table::default();
            table.rows[0] = row(0, &[above]);
            table.rows[1] = row(0, &[below]);
            table.open = vec![above];
            table.suits[2] = vec![above];
            let fits = below.rank == above.rank + 1 && below.suit.is_red() != above.suit.is_red();
            for from in [Pile::Row(0), Pile::Open, Pile::Suit(2)] {
                let can = table.can_take(from, 1, Pile::Row(1));
                assert_eq!(can, fits, "{above} on {below} from {from:?}");
                // An empty pile only takes a king.
                let can = table.can_take(from, 1, Pile::Row(6));
                assert_eq!(can, above.rank == KING, "{above} from {from:?}");
            }
        }
    }
}

#[test]
fn a_suit_goes_from_the_ace_to_the_king() {
    for below in Card::all() {
        for above in Card::all().filter(|above| *above != below) {
            let mut table = Table::default();
            table.rows[0] = row(0, &[above]);
            table.open = vec![above];
            table.suits[0] = vec![below];
            let fits = below.suit == above.suit && above.rank == below.rank + 1;
            for from in [Pile::Row(0), Pile::Open] {
                let can = table.can_take(from, 1, Pile::Suit(0));
                assert_eq!(can, fits, "{above} on {below} from {from:?}");
                let can = table.can_take(from, 1, Pile::Suit(3));
                assert_eq!(can, above.rank == ACE, "{above} from {from:?}");
            }
        }
    }
}

#[test]
fn several_cards_go_together_and_only_open_ones() {
    let run = [
        card(Clubs, 9),
        card(Hearts, 8),
        card(Spades, 7),
        card(Diamonds, 6),
    ];
    let mut table = Table::default();
    table.rows[0] = row(1, &run);
    table.rows[1] = row(0, &[card(Diamonds, 10)]);
    table.rows[2] = row(0, &[card(Clubs, 9)]);
    table.rows[3] = row(1, &[card(Spades, 9)]);
    table.rows[4] = row(0, &[card(Clubs, 7)]);
    table.suits[0] = vec![card(Diamonds, 1)];
    let mut game = game(rules(Draw::Three, Scoring::Standard), table);
    let from = Pile::Row(0);
    for (one, can) in [
        // The six on a black seven, and the eight with all below it on a black nine.
        (take(from, 1, Pile::Row(4)), true),
        (take(from, 3, Pile::Row(2)), true),
        // The seven doesn't go on a black nine, and the closed nine can't be taken.
        (take(from, 2, Pile::Row(2)), false),
        (take(from, 4, Pile::Row(1)), false),
        // Nothing goes on a closed card, on itself, on the pack or on the open cards.
        (take(from, 3, Pile::Row(3)), false),
        (take(from, 1, from), false),
        (take(from, 1, Pile::Pack), false),
        (take(from, 1, Pile::Open), false),
        (take(Pile::Pack, 1, Pile::Row(2)), false),
        (take(Pile::Open, 1, Pile::Row(2)), false),
        (take(from, 0, Pile::Row(2)), false),
        (take(from, 9, Pile::Row(2)), false),
        // Only one at a time goes to a suit, and none from suit to suit.
        (take(from, 3, Pile::Suit(1)), false),
        (take(Pile::Suit(0), 1, Pile::Suit(1)), false),
        // There are seven piles and four suits.
        (take(from, 1, Pile::Row(7)), false),
        (take(from, 1, Pile::Suit(4)), false),
        (take(Pile::Row(9), 1, Pile::Row(4)), false),
        (take(Pile::Suit(4), 1, Pile::Row(4)), false),
        // Only the closed card on top is turned over.
        (Move::Turn(3), true),
        (Move::Turn(0), false),
        (Move::Turn(5), false),
        (Move::Turn(7), false),
        // There is neither a pack nor an open card.
        (Move::Draw, false),
        (Move::Again, false),
    ] {
        assert_eq!(game.can(one), can, "{one}");
        let before = game.table.clone();
        assert_eq!(game.play(one), can, "{one}");
        assert_eq!(game.table != before, can, "{one}");
        if can {
            assert!(game.undo());
        }
        assert_eq!(game.table, before);
    }
    assert!(game.play(take(from, 3, Pile::Row(2))));
    assert_eq!(game.table.rows[2].cards[1..], run[1..]);
    assert!(game.play(Move::Turn(0)));
    assert_eq!(game.table.rows[0], row(0, &run[..1]));
}

#[test]
fn the_pack_gives_one_card_or_three_and_comes_back_in_the_same_order() {
    for (draw, cards) in [(Draw::One, 1), (Draw::Three, 3)] {
        let mut game = Game::deal(3, rules(draw, Scoring::None));
        let pack = game.table.pack.clone();
        assert!(!game.can(Move::Again), "there is still a pack");
        for drawn in 1..=24 / cards {
            assert!(game.play(Move::Draw));
            assert_eq!(game.table.open.len(), drawn * cards);
            assert_eq!(game.table.fan, cards);
            assert_eq!(game.table.open.last(), pack.get(24 - drawn * cards));
        }
        assert!(!game.play(Move::Draw));
        assert!(game.play(Move::Again));
        assert_eq!((&game.table.pack, game.table.open.len()), (&pack, 0));
    }
    // The last ones are fewer than three.
    let mut game = Game::deal(3, rules(Draw::Three, Scoring::None));
    game.table.pack.truncate(2);
    assert!(game.play(Move::Draw));
    assert_eq!((game.table.open.len(), game.table.fan), (2, 2));
}

/// Two of a suit, a pile for each and a closed card, so that every step that is worth something can be done.
fn for_points(rules: Rules) -> Game {
    let mut table = Table {
        open: vec![card(Hearts, 5), card(Hearts, 3), card(Hearts, 2)],
        fan: 3,
        ..Table::default()
    };
    table.suits[0] = vec![card(Hearts, 1)];
    table.rows[0] = row(0, &[card(Clubs, 4)]);
    table.rows[1] = row(1, &[card(Clubs, 9)]);
    table.rows[2] = row(0, &[card(Spades, 1)]);
    game(rules, table)
}

#[test]
fn every_step_is_worth_what_the_help_of_the_original_says() {
    let steps = [
        ("o-s1", 10, 5),
        ("o-p1", 5, 0),
        ("p3-s2", 10, 5),
        ("p1-s1", 10, 5),
        ("s1-p1", -15, -5),
        ("t2", 5, 0),
        ("p1-s1", 10, 5),
    ];
    let mut standard = for_points(rules(Draw::Three, Scoring::Standard));
    let mut vegas = for_points(rules(Draw::Three, Scoring::Vegas));
    let mut nobody = for_points(rules(Draw::Three, Scoring::None));
    let (mut points, mut dollars) = (0, -52);
    assert_eq!(vegas.score(), Some(-52));
    for (text, more, money) in steps {
        let one: Move = text.parse().unwrap();
        for game in [&mut standard, &mut vegas, &mut nobody] {
            assert!(game.play(one), "{text}");
        }
        (points, dollars) = (points + more, dollars + money);
        assert_eq!(standard.score(), Some(points), "{text}");
        assert_eq!(vegas.score(), Some(dollars), "{text}");
        assert_eq!(nobody.score(), None);
    }
    // All of it comes back.
    while standard.undo() && vegas.undo() {}
    assert_eq!((standard.score(), vegas.score()), (Some(0), Some(-52)));
}

/// Goes through the pack so many times, and says what each time costs. `None` if that isn't allowed any more.
fn passes(draw: Draw, scoring: Scoring) -> Vec<Option<i64>> {
    let mut game = Game::deal(3, rules(draw, scoring));
    game.points = 1000;
    let mut costs = Vec::new();
    for _ in 0..5 {
        while game.play(Move::Draw) {}
        let before = game.points;
        costs.push(game.play(Move::Again).then(|| before - game.points));
    }
    costs
}

#[test]
fn going_through_the_pack_too_often_costs_points_or_isnt_possible() {
    let some = |costs: [i64; 5]| costs.map(Some).to_vec();
    let standard = Scoring::Standard;
    assert_eq!(passes(Draw::One, standard), some([100; 5]));
    assert_eq!(passes(Draw::Three, standard), some([0, 0, 20, 20, 20]));
    assert_eq!(passes(Draw::One, Scoring::None), some([0; 5]));
    assert_eq!(passes(Draw::One, Scoring::Vegas), [None; 5]);
    let three = [Some(0), Some(0), None, None, None];
    assert_eq!(passes(Draw::Three, Scoring::Vegas), three);
}

#[test]
fn nobody_has_less_than_nothing_and_undo_gives_back_what_was_lost() {
    let mut game = Game::deal(3, rules(Draw::One, Scoring::Standard));
    game.points = 30;
    while game.play(Move::Draw) {}
    assert!(game.play(Move::Again));
    assert_eq!(game.score(), Some(0));
    assert!(game.undo());
    assert_eq!(game.score(), Some(30));
    // In Vegas one can lose more than was paid.
    let mut vegas = for_points(rules(Draw::Three, Scoring::Vegas));
    vegas.table.rows[3] = row(0, &[card(Clubs, 2)]);
    assert!(vegas.play(take(Pile::Suit(0), 1, Pile::Row(3))));
    assert_eq!(vegas.score(), Some(-57));
}

#[test]
fn time_costs_two_points_every_ten_seconds() {
    let timed = |scoring| Rules {
        timed: true,
        ..rules(Draw::Three, scoring)
    };
    let mut slow = Game::deal(1, timed(Scoring::Standard));
    let mut asleep = Game::deal(1, timed(Scoring::Standard));
    (slow.points, asleep.points) = (100, 100);
    for second in 1..=95 {
        slow.set_seconds(second);
    }
    // Nobody saw the window meanwhile.
    asleep.set_seconds(95);
    for game in [&slow, &asleep] {
        assert_eq!((game.score(), game.seconds()), (Some(82), 95));
    }
    slow.set_seconds(5);
    assert_eq!(slow.seconds(), 95, "time doesn't go back");
    slow.set_seconds(5000);
    assert_eq!(slow.score(), Some(0));
    let mut vegas = Game::deal(1, timed(Scoring::Vegas));
    vegas.set_seconds(500);
    assert_eq!(vegas.score(), Some(-52));
    let mut calm = Game::deal(1, rules(Draw::Three, Scoring::Standard));
    calm.points = 100;
    calm.set_seconds(500);
    assert_eq!(calm.score(), Some(100));
}

/// The game that is won, up to its last move, and that move.
fn nearly_won(rules: Rules) -> (Game, Move) {
    let (seed, moves) = WON;
    let (moves, last) = moves.rsplit_once(' ').unwrap();
    let mut game = Game::deal(seed, rules);
    game.play_all(moves).unwrap();
    assert!(!game.is_won());
    (game, last.parse().unwrap())
}

#[test]
fn a_whole_game_is_won_and_then_nothing_goes_on() {
    let (mut game, last) = nearly_won(rules(Draw::Three, Scoring::Standard));
    let before = game.score().unwrap();
    assert!(game.play(last));
    assert!(game.is_won());
    assert_eq!(game.score(), Some(before + 10));
    assert_eq!(game.table.suits.each_ref().map(Vec::len), [13; 4]);
    for (at, suit) in game.table.suits.iter().enumerate() {
        assert!(suit.iter().zip(1..).all(|(card, rank)| card.rank == rank));
        assert!(!game.can(take(Pile::Suit(at), 1, Pile::Row(0))));
    }
    assert!(!game.can_undo() && !game.undo());
    game.set_seconds(1000);
    assert_eq!(game.seconds(), 0, "the clock has stopped");
}

#[test]
fn a_fast_win_brings_more_points_the_faster_it_is() {
    let timed = Rules {
        timed: true,
        ..rules(Draw::Three, Scoring::Standard)
    };
    let bonus = |rules, seconds| {
        let (mut game, last) = nearly_won(rules);
        game.set_seconds(seconds);
        let before = game.score().unwrap();
        assert!(game.play(last));
        game.score().unwrap() - before
    };
    assert_eq!(bonus(timed, 100), 10 + 7000);
    assert_eq!(bonus(timed, 333), 10 + 2102);
    assert_eq!(bonus(timed, 30), 10 + 23_333);
    assert_eq!(bonus(timed, 29), 10, "nobody is that fast");
    let calm = rules(Draw::Three, Scoring::Standard);
    assert_eq!(bonus(calm, 100), 10);
    assert_eq!(
        bonus(
            Rules {
                scoring: Scoring::Vegas,
                ..timed
            },
            100
        ),
        5
    );
}

#[test]
fn undo_goes_back_step_by_step_to_the_deal() {
    let (mut game, _) = nearly_won(rules(Draw::Three, Scoring::Standard));
    let steps = game.steps.len();
    // Forward once more, to know how it was after each step.
    let mut again = Game::deal(WON.0, game.rules);
    let mut were = vec![(again.table.clone(), again.score())];
    for one in game.kept().moves.split(' ') {
        again.play_all(one).unwrap();
        were.push((again.table.clone(), again.score()));
    }
    assert_eq!(were.len(), steps + 1);
    while let Some(were) = were.pop() {
        assert_eq!((game.table.clone(), game.score()), were);
        let is_deal = game.steps.is_empty();
        assert_eq!(game.undo(), !is_deal);
    }
    assert_eq!(game.table, Table::new(WON.0));
    assert!(!game.can_undo());
}

#[test]
fn a_kept_game_goes_on_where_it_was() {
    let (mut game, last) = nearly_won(Rules::default());
    game.set_seconds(77);
    let kept = game.kept();
    let text = serde_json::to_string(&kept).unwrap();
    let mut back = Game::again(&serde_json::from_str(&text).unwrap()).unwrap();
    assert_eq!(back.table, game.table);
    assert_eq!((back.score(), back.seconds()), (game.score(), 77));
    assert!(back.undo() && back.can_undo());
    assert!(Game::again(&kept).unwrap().play(last));
    for moves in ["p1-p1", "x", "d-", "p0-p1", "t0", "r"] {
        let broken = Kept {
            moves: moves.into(),
            ..kept.clone()
        };
        assert!(Game::again(&broken).is_none(), "{moves}");
    }
}

#[test]
fn a_move_as_text_is_the_same_move() {
    let piles = [
        Pile::Open,
        Pile::Suit(0),
        Pile::Suit(3),
        Pile::Row(0),
        Pile::Row(6),
    ];
    let both = piles.iter().flat_map(|from| piles.map(|to| (*from, to)));
    let takes = both.flat_map(|(from, to)| [1, 2, 13].map(|count| take(from, count, to)));
    let others = [Move::Draw, Move::Again, Move::Turn(0), Move::Turn(6)];
    for one in takes.chain(others) {
        assert_eq!(one.to_string().parse(), Ok(one));
    }
    assert_eq!(take(Pile::Row(1), 3, Pile::Row(4)).to_string(), "p2-p5*3");
    assert_eq!(Move::one(Pile::Open, Pile::Suit(0)).to_string(), "o-s1");
}

#[test]
fn all_that_can_goes_to_its_suit() {
    let mut table = Table {
        open: vec![card(Spades, 1), card(Hearts, 3)],
        fan: 2,
        ..Table::default()
    };
    table.rows[0] = row(0, &[card(Diamonds, 4), card(Hearts, 2)]);
    table.rows[4] = row(0, &[card(Hearts, 1)]);
    table.rows[5] = row(1, &[card(Diamonds, 1)]);
    let mut game = game(rules(Draw::Three, Scoring::Standard), table);
    assert!(game.play_home());
    assert_eq!(game.table.suits.each_ref().map(Vec::len), [3, 1, 0, 0]);
    // A closed card stays closed, and what doesn't fit yet stays, too.
    assert_eq!(game.table.rows[5].closed, 1);
    assert_eq!(game.table.rows[0].cards, [card(Diamonds, 4)]);
    assert!(!game.play_home());
    assert_eq!(game.home_of(Pile::Row(0)), None);
}
