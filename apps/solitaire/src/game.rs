//! The rules, without a window: what may be moved, what it is worth, and the way back to the deal.
//!
//! Points and time are those of the original. What each step is worth is in its help. The one of Windows 95 can still be read:
//! <https://discmaster.textfiles.com/file/16744/Soft19.iso/win95-rc/win95_07.cab/sol.hlp/sol.pdf>. 10 for a card on its suit, 5
//! for one from the pack on a pile, 5 for turning one over, 15 less for taking one back from its suit. With one card at a time,
//! every pass through the pack after the first one costs 100, and with three every one after the third 20. In Vegas a deal
//! costs 52 dollars, and each card on its suit brings 5, which are gone again if it is taken back. A timed game costs 2 points
//! every 10 seconds, and a fast win brings some.
//!
//! The help doesn't say how many that are, nor when Vegas ends. <https://www.dummies.com/article/game-cheats-for-solitaire-in-windows-7-195330>
//! does: 700,000 divided by the seconds, but none below 30 seconds, and one pass with one card at a time or three with three.
//!
//! Undo is kinder than it was: it goes back to the deal, and not a single step.

use crate::cards::{ACE, Card, KING, shuffled};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Draw {
    One,
    #[default]
    Three,
}

impl Draw {
    fn cards(self) -> usize {
        match self {
            Draw::One => 1,
            Draw::Three => 3,
        }
    }

    /// How often one can go through the pack before it costs something, and at all in Vegas.
    fn free_passes(self) -> u32 {
        self.cards() as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scoring {
    #[default]
    Standard,
    Vegas,
    None,
}

/// What is chosen for a whole game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Rules {
    pub draw: Draw,
    pub scoring: Scoring,
    pub timed: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            draw: Draw::default(),
            scoring: Scoring::default(),
            timed: true,
        }
    }
}

/// A place on the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pile {
    /// The closed cards that are left.
    Pack,
    /// The open ones beside it.
    Open,
    /// One of the four places for the suits.
    Suit(usize),
    /// One of the seven piles.
    Row(usize),
}

pub const SUITS: usize = 4;
pub const ROWS: usize = 7;

/// One step of a game. As text it is short, so that a whole game fits into a line: `d` turns cards over from the pack, `r` takes
/// them back, `t3` turns over the closed card of the third pile, `o-s1` brings the open card to the first suit, and `p2-p5*3`
/// three cards from the second pile to the fifth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Draw,
    /// Goes through the pack once more.
    Again,
    Turn(usize),
    Take {
        from: Pile,
        count: usize,
        to: Pile,
    },
}

impl Move {
    pub fn one(from: Pile, to: Pile) -> Move {
        Move::Take { from, count: 1, to }
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |pile: Pile| match pile {
            Pile::Pack => "d".to_owned(),
            Pile::Open => "o".to_owned(),
            Pile::Suit(at) => format!("s{}", at + 1),
            Pile::Row(at) => format!("p{}", at + 1),
        };
        match *self {
            Move::Draw => f.write_str("d"),
            Move::Again => f.write_str("r"),
            Move::Turn(row) => write!(f, "t{}", row + 1),
            Move::Take { from, count, to } => {
                write!(f, "{}-{}", name(from), name(to))?;
                match count {
                    1 => Ok(()),
                    _ => write!(f, "*{count}"),
                }
            }
        }
    }
}

impl FromStr for Move {
    type Err = String;

    fn from_str(text: &str) -> Result<Move, String> {
        let wrong = || format!("{text:?} is no move");
        let number = |text: &str| {
            let number = text.parse::<usize>().ok();
            number.and_then(|n| n.checked_sub(1)).ok_or_else(wrong)
        };
        let pile = |text: &str| match text.split_at_checked(1) {
            Some(("o", "")) => Ok(Pile::Open),
            Some(("s", at)) => number(at).map(Pile::Suit),
            Some(("p", at)) => number(at).map(Pile::Row),
            _ => Err(wrong()),
        };
        match text {
            "d" => Ok(Move::Draw),
            "r" => Ok(Move::Again),
            _ => match text.split_once('-') {
                Some((from, to)) => {
                    let (to, count) = to.split_once('*').unwrap_or((to, "1"));
                    Ok(Move::Take {
                        from: pile(from)?,
                        count: count.parse().map_err(|_| wrong())?,
                        to: pile(to)?,
                    })
                }
                None => {
                    let row = text.strip_prefix('t').ok_or_else(wrong)?;
                    number(row).map(Move::Turn)
                }
            },
        }
    }
}

/// One of the seven piles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    /// So many of them are still closed, from the first on.
    pub closed: usize,
    pub cards: Vec<Card>,
}

impl Row {
    pub fn open(&self) -> usize {
        self.cards.len() - self.closed
    }
}

/// Where all cards lie. The last one of each pile is on top.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub pack: Vec<Card>,
    pub open: Vec<Card>,
    /// So many of the open ones lie side by side.
    pub fan: usize,
    pub suits: [Vec<Card>; SUITS],
    pub rows: [Row; ROWS],
    /// How often somebody has gone through the pack, with the time that goes on now.
    pub pass: u32,
}

impl Table {
    fn new(seed: u64) -> Table {
        let mut pack = shuffled(seed);
        let mut rows: [Row; ROWS] = std::array::from_fn(|at| Row {
            closed: at,
            cards: Vec::new(),
        });
        // As one deals: from left to right, and each time the first pile is full already.
        for round in 0..ROWS {
            for row in &mut rows[round..] {
                row.cards.extend(pack.pop());
            }
        }
        Table {
            pack,
            rows,
            pass: 1,
            ..Table::default()
        }
    }

    /// The cards that can be taken from a pile, the lowest one first.
    pub fn free(&self, from: Pile) -> &[Card] {
        let last = |cards: &'_ Vec<Card>| cards.len().saturating_sub(1);
        match from {
            Pile::Pack => &[],
            Pile::Open => &self.open[last(&self.open)..],
            Pile::Suit(at) => self.suits.get(at).map_or(&[], |suit| &suit[last(suit)..]),
            Pile::Row(at) => self
                .rows
                .get(at)
                .map_or(&[], |row| &row.cards[row.closed..]),
        }
    }

    fn cards_mut(&mut self, pile: Pile) -> &mut Vec<Card> {
        match pile {
            Pile::Pack => &mut self.pack,
            Pile::Open => &mut self.open,
            Pile::Suit(at) => &mut self.suits[at],
            Pile::Row(at) => &mut self.rows[at].cards,
        }
    }

    /// Whether so many cards from the top of a pile can go there.
    fn can_take(&self, from: Pile, count: usize, to: Pile) -> bool {
        let free = self.free(from);
        let Some(first) = free.len().checked_sub(count).and_then(|at| free.get(at)) else {
            return false;
        };
        match to {
            // Between the suits there is nothing to gain.
            _ if from == to => false,
            Pile::Suit(at) if count == 1 && !matches!(from, Pile::Suit(_)) => {
                match self.suits.get(at).map(|suit| suit.last()) {
                    Some(None) => first.rank == ACE,
                    Some(Some(top)) => first.suit == top.suit && first.rank == top.rank + 1,
                    None => false,
                }
            }
            Pile::Row(at) => match self.rows.get(at) {
                Some(row) if row.cards.is_empty() => first.rank == KING,
                Some(row) if row.open() > 0 => {
                    row.cards.last().is_some_and(|top| first.goes_on(*top))
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub fn is_won(&self) -> bool {
        self.suits.iter().all(|suit| suit.len() == KING as usize)
    }
}

struct Step {
    done: Move,
    before: Table,
    /// What it was worth, which is less than what the rules say if there was nothing left to lose.
    points: i64,
}

pub struct Game {
    seed: u64,
    rules: Rules,
    table: Table,
    steps: Vec<Step>,
    points: i64,
    seconds: u32,
}

/// A game in a file. The moves are played again to get the table back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Kept {
    pub seed: u64,
    #[serde(flatten)]
    pub rules: Rules,
    pub moves: String,
    pub points: i64,
    pub seconds: u32,
}

impl Game {
    pub fn deal(seed: u64, rules: Rules) -> Game {
        Game {
            seed,
            rules,
            table: Table::new(seed),
            steps: Vec::new(),
            points: match rules.scoring {
                Scoring::Vegas => -52,
                _ => 0,
            },
            seconds: 0,
        }
    }

    /// Plays these moves, with spaces between them.
    pub fn play_all(&mut self, moves: &str) -> Result<(), String> {
        for text in moves.split_whitespace() {
            let one: Move = text.parse()?;
            if !self.play(one) {
                return Err(format!(
                    "{text} can't be played after {} moves",
                    self.steps.len()
                ));
            }
        }
        Ok(())
    }

    /// The game as it was kept, or `None` if this can't have been one.
    pub fn again(kept: &Kept) -> Option<Game> {
        let mut game = Game::deal(kept.seed, kept.rules);
        game.play_all(&kept.moves).ok()?;
        (game.points, game.seconds) = (kept.points, kept.seconds);
        Some(game)
    }

    pub fn kept(&self) -> Kept {
        let moves: Vec<String> = self
            .steps
            .iter()
            .map(|step| step.done.to_string())
            .collect();
        Kept {
            seed: self.seed,
            rules: self.rules,
            moves: moves.join(" "),
            points: self.points,
            seconds: self.seconds,
        }
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    pub fn rules(&self) -> Rules {
        self.rules
    }

    /// Points, or dollars in Vegas. `None` if nobody counts.
    pub fn score(&self) -> Option<i64> {
        (self.rules.scoring != Scoring::None).then_some(self.points)
    }

    pub fn seconds(&self) -> u32 {
        self.seconds
    }

    pub fn is_won(&self) -> bool {
        self.table.is_won()
    }

    /// How many passes there are in all, and which one this is. Only Vegas has a last one.
    pub fn passes(&self) -> Option<(u32, u32)> {
        let is_vegas = self.rules.scoring == Scoring::Vegas;
        is_vegas.then(|| (self.table.pass, self.rules.draw.free_passes()))
    }

    /// Whether the open cards may become the pack again, once it is empty.
    pub fn can_pass(&self) -> bool {
        self.passes().is_none_or(|(pass, last)| pass < last)
    }

    pub fn can(&self, one: Move) -> bool {
        let table = &self.table;
        match one {
            _ if self.is_won() => false,
            Move::Draw => !table.pack.is_empty(),
            Move::Again => table.pack.is_empty() && !table.open.is_empty() && self.can_pass(),
            Move::Turn(at) => table
                .rows
                .get(at)
                .is_some_and(|row| row.open() == 0 && row.closed > 0),
            Move::Take { from, count, to } => count > 0 && table.can_take(from, count, to),
        }
    }

    fn worth(&self, one: Move) -> i64 {
        let standard = match one {
            Move::Take { from, to, .. } => match (from, to) {
                (_, Pile::Suit(_)) => 10,
                (Pile::Suit(_), _) => -15,
                (Pile::Open, _) => 5,
                _ => 0,
            },
            Move::Turn(_) => 5,
            Move::Again if self.table.pass < self.rules.draw.free_passes() => 0,
            Move::Again => match self.rules.draw {
                Draw::One => -100,
                Draw::Three => -20,
            },
            Move::Draw => 0,
        };
        match (self.rules.scoring, one) {
            // Nobody has less than nothing.
            (Scoring::Standard, _) => standard.max(-self.points),
            (
                Scoring::Vegas,
                Move::Take {
                    to: Pile::Suit(_), ..
                },
            ) => 5,
            (
                Scoring::Vegas,
                Move::Take {
                    from: Pile::Suit(_),
                    ..
                },
            ) => -5,
            _ => 0,
        }
    }

    /// Does one step. False if the rules don't allow it, and then nothing has happened.
    pub fn play(&mut self, one: Move) -> bool {
        if !self.can(one) {
            return false;
        }
        let points = self.worth(one);
        let before = self.table.clone();
        let table = &mut self.table;
        match one {
            Move::Draw => {
                let rest = table.pack.len().saturating_sub(self.rules.draw.cards());
                let drawn = table.pack.split_off(rest);
                table.fan = drawn.len();
                table.open.extend(drawn.into_iter().rev());
            }
            Move::Again => {
                table.pack = std::mem::take(&mut table.open);
                table.pack.reverse();
                table.fan = 0;
                table.pass += 1;
            }
            Move::Turn(at) => table.rows[at].closed -= 1,
            Move::Take { from, count, to } => {
                let cards = table.cards_mut(from);
                let taken = cards.split_off(cards.len() - count);
                table.cards_mut(to).extend(taken);
                if from == Pile::Open {
                    // Below those that were drawn together, only one shows.
                    table.fan = (table.fan - 1).max(1).min(table.open.len());
                }
            }
        }
        self.points += points;
        self.steps.push(Step {
            done: one,
            before,
            points,
        });
        let is_fast = self.rules.timed && self.seconds >= SHORTEST;
        if self.is_won() && self.rules.scoring == Scoring::Standard && is_fast {
            self.points += i64::from(FOR_A_WIN / self.seconds);
        }
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty() && !self.is_won()
    }

    /// Takes the last step back, with its points. The time goes on.
    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        let Some(step) = self.steps.pop() else {
            return false;
        };
        self.table = step.before;
        self.points -= step.points;
        if self.rules.scoring == Scoring::Standard {
            self.points = self.points.max(0);
        }
        true
    }

    /// So many seconds have passed since the first move. Several at once cost as much as one after the other.
    pub fn set_seconds(&mut self, seconds: u32) {
        if self.is_won() || seconds <= self.seconds {
            return;
        }
        let tens = i64::from(seconds / 10 - self.seconds / 10);
        self.seconds = seconds;
        if self.rules.timed && self.rules.scoring == Scoring::Standard {
            self.points = (self.points - 2 * tens).max(0);
        }
    }

    /// The place among the suits where the top card of a pile can go.
    pub fn home_of(&self, from: Pile) -> Option<Move> {
        let to = (0..SUITS).map(|at| Move::one(from, Pile::Suit(at)));
        to.into_iter().find(|one| self.can(*one))
    }

    /// Brings everything to its suit that can go there, one after the other. True if there was something.
    pub fn play_home(&mut self) -> bool {
        let before = self.steps.len();
        let from = || std::iter::once(Pile::Open).chain((0..ROWS).map(Pile::Row));
        while let Some(one) = from().find_map(|from| self.home_of(from)) {
            self.play(one);
        }
        self.steps.len() > before
    }
}

const FOR_A_WIN: u32 = 700_000;
const SHORTEST: u32 = 30;

#[cfg(test)]
mod tests;
