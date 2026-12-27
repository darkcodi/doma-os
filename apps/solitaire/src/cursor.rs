//! Playing with the keyboard: which card it is at, and which ones it has taken.

use crate::felt::Way;
use crate::game::{Move, Pile, ROWS, SUITS, Table};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub pile: Pile,
    /// How many cards it would take, from the top.
    pub count: usize,
    /// Those it has taken. They stay where they are until they are put down.
    pub taken: Option<(Pile, usize)>,
}

impl Default for Cursor {
    fn default() -> Cursor {
        Cursor::at(Pile::Pack)
    }
}

/// The upper row, in the columns of the piles below it. Nothing is in the third one.
fn above(column: usize) -> Pile {
    match column {
        0 => Pile::Pack,
        1 | 2 => Pile::Open,
        _ => Pile::Suit(column - (ROWS - SUITS)),
    }
}

fn column(pile: Pile) -> usize {
    match pile {
        Pile::Pack => 0,
        Pile::Open => 1,
        Pile::Suit(at) => ROWS - SUITS + at,
        Pile::Row(at) => at,
    }
}

impl Cursor {
    pub fn at(pile: Pile) -> Cursor {
        Cursor {
            pile,
            count: 1,
            taken: None,
        }
    }

    pub fn go(&mut self, way: Way, table: &Table) {
        let open = table.free(self.pile).len();
        let at = column(self.pile);
        let is_below = matches!(self.pile, Pile::Row(_));
        let goes_deeper = is_below && self.taken.is_none();
        let pile = match way {
            Way::Up if goes_deeper && self.count < open => {
                self.count += 1;
                return;
            }
            Way::Down if goes_deeper && self.count > 1 => {
                self.count -= 1;
                return;
            }
            Way::Up if is_below => above(at),
            Way::Down if !is_below => Pile::Row(at),
            Way::Left | Way::Right => {
                // From the open cards to the first suit, there is nothing between.
                let to = match (way, is_below, at) {
                    (Way::Left, false, 3) => Some(1),
                    (Way::Right, false, 1) => Some(3),
                    (Way::Left, ..) => at.checked_sub(1),
                    _ => Some(at + 1).filter(|to| *to < ROWS),
                };
                match to {
                    Some(to) if is_below => Pile::Row(to),
                    Some(to) => above(to),
                    None => return,
                }
            }
            _ => return,
        };
        (self.pile, self.count) = (pile, 1);
    }

    /// What the space bar does here: a step of the game, or `None` if it only took or let go of something.
    pub fn use_it(&mut self, table: &Table) -> Option<Move> {
        if let Some((from, count)) = self.taken.take() {
            self.count = 1;
            return (from != self.pile).then_some(Move::Take {
                from,
                count,
                to: self.pile,
            });
        }
        match self.pile {
            Pile::Pack if table.pack.is_empty() => Some(Move::Again),
            Pile::Pack => Some(Move::Draw),
            Pile::Row(at) if table.free(self.pile).is_empty() => Some(Move::Turn(at)),
            pile => {
                let is_there = !table.free(pile).is_empty();
                self.taken = is_there.then_some((pile, self.count));
                None
            }
        }
    }

    /// After a step, there may be fewer cards.
    pub fn stay(&mut self, table: &Table) {
        self.count = self.count.min(table.free(self.pile).len()).max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Game, Rules};

    #[test]
    fn the_arrows_reach_every_pile_and_every_open_card() {
        let game = Game::deal(1, Rules::default());
        let table = game.table();
        let mut cursor = Cursor::default();
        let mut way = |ways: &[Way]| {
            for one in ways {
                cursor.go(*one, table);
            }
            cursor.pile
        };
        use Way::{Down, Left, Right, Up};
        assert_eq!(way(&[Left]), Pile::Pack);
        assert_eq!(way(&[Right]), Pile::Open);
        assert_eq!(way(&[Right]), Pile::Suit(0));
        assert_eq!(
            way(&[Left, Right, Right, Right, Right, Right]),
            Pile::Suit(3)
        );
        assert_eq!(way(&[Down]), Pile::Row(6));
        assert_eq!(way(&[Down, Left, Left, Left, Left]), Pile::Row(2));
        assert_eq!(way(&[Up]), Pile::Open);
        assert_eq!(way(&[Down, Left]), Pile::Row(0));
        assert_eq!(way(&[Up]), Pile::Pack);
        assert_eq!(cursor.count, 1);
    }

    #[test]
    fn it_takes_a_part_of_a_pile_and_puts_it_down_elsewhere() {
        let mut table = Game::deal(1, Rules::default()).table().clone();
        table.rows[3].closed = 0;
        let mut cursor = Cursor::at(Pile::Row(3));
        for _ in 0..9 {
            cursor.go(Way::Up, &table);
            if cursor.count == 3 {
                break;
            }
        }
        assert_eq!(cursor.use_it(&table), None);
        assert_eq!(cursor.taken, Some((Pile::Row(3), 3)));
        cursor.go(Way::Right, &table);
        let wanted = Move::Take {
            from: Pile::Row(3),
            count: 3,
            to: Pile::Row(4),
        };
        assert_eq!(cursor.use_it(&table), Some(wanted));
        assert_eq!(cursor.taken, None);
    }
}
