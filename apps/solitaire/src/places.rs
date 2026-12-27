//! Where each card lies, in physical pixels from the corner of the table.

use crate::cards::Card;
use crate::game::{Pile, ROWS, SUITS, Table};
use doma_toolkit::*;

/// Something on the table that can be pointed at. A later one lies on top of those before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub pile: Pile,
    pub what: What,
    /// All of it, also what is below the next card.
    pub place: Rect,
    /// How much of it shows, from its top.
    pub shows: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// The place itself, which is there before any card.
    Empty,
    /// All cards of the pack, with how much higher it looks than a single one. 0 is an empty pack.
    Pack { high: usize },
    /// The number of this one in its pile, counted from 1, and whether it can be turned over.
    Closed { number: usize, is_top: bool },
    /// A card, and how many would come along if it is taken. 0: it is covered and can't be.
    Open { card: Card, count: usize },
}

/// Where a card can land.
#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub pile: Pile,
    /// Everything that counts as over it.
    pub around: Rect,
    /// What gets the mark: the top card, or the empty place.
    pub mark: Rect,
}

pub struct Places<'a> {
    table: &'a Table,
    size: Size,
    scale: f32,
    look: &'a Look,
}

impl Places<'_> {
    pub fn new<'a>(table: &'a Table, size: Size, scale: f32, look: &'a Look) -> Places<'a> {
        Places {
            table,
            size,
            scale,
            look,
        }
    }

    fn px(&self, logical: f32) -> i32 {
        px(logical, self.scale)
    }

    pub fn card(&self) -> Size {
        let [wide, high] = self.look.size.solitaire.card;
        Size::new(self.px(wide), self.px(high))
    }

    /// The place of a pile: seven columns, and the suits above the last four.
    pub fn of(&self, pile: Pile) -> Rect {
        let sizes = &self.look.size.solitaire;
        let card = self.card();
        let columns = ROWS as i32;
        let beside =
            ((self.size.width - columns * card.width) / (columns + 1)).max(self.px(sizes.beside));
        let left = (self.size.width - columns * card.width - (columns - 1) * beside) / 2;
        let above = self.px(sizes.above);
        let (column, y) = match pile {
            Pile::Pack => (0, above),
            Pile::Open => (1, above),
            Pile::Suit(at) => (ROWS - SUITS + at, above),
            Pile::Row(at) => (at, above + card.height + self.px(sizes.between)),
        };
        let x = left.max(0) + column as i32 * (card.width + beside);
        Rect::new(x, y, card.width, card.height)
    }

    /// How far each closed and each open card of a pile is from the next one. In a long pile they are closer together: first
    /// the open ones, as long as their number shows, and then the closed ones.
    fn steps(&self, row: usize) -> (i32, i32) {
        let sizes = &self.look.size.solitaire;
        let [closed_least, closed] = sizes.closed.map(|step| self.px(step));
        let [open_least, open] = sizes.open.map(|step| self.px(step));
        let cards = &self.table.rows[row];
        let count_closed = cards.closed as i32;
        // The last card shows whole, whatever it is.
        let count_open = (cards.open() as i32 - 1).max(0);
        let place = self.of(Pile::Row(row));
        let room = self.size.height - self.px(sizes.above) - place.bottom();
        let fit = |rest: i32, count: i32, least: i32, most: i32| match count {
            0 => most,
            _ => (rest / count).clamp(least, most.max(least)),
        };
        let open = fit(room - count_closed * closed, count_open, open_least, open);
        let closed = fit(room - count_open * open, count_closed, closed_least, closed);
        (closed, open)
    }

    /// The place of a card in one of the seven piles.
    fn in_row(&self, row: usize, at: usize) -> Rect {
        let (closed, open) = self.steps(row);
        let below = self.table.rows[row].closed.min(at);
        let down = below as i32 * closed + (at - below) as i32 * open;
        self.of(Pile::Row(row)).translate(0, down)
    }

    /// From one card that is dragged to the next.
    pub fn step(&self, from: Pile) -> i32 {
        match from {
            Pile::Row(row) => self.steps(row).1,
            _ => 0,
        }
    }

    /// The cards from the pack lie side by side. `lifted` of them are in somebody's hand.
    fn shown_open(&self, lifted: usize) -> Vec<(Card, Rect)> {
        let cards = &self.table.open[..self.table.open.len() - lifted];
        let count = self
            .table
            .fan
            .saturating_sub(lifted)
            .max(1)
            .min(cards.len());
        let place = self.of(Pile::Open);
        let fan = self.px(self.look.size.solitaire.fan);
        let shown = cards[cards.len() - count..].iter().enumerate();
        shown
            .map(|(at, card)| (*card, place.translate(at as i32 * fan, 0)))
            .collect()
    }

    /// Everything there is, without the cards that are lifted from the top of a pile.
    pub fn spots(&self, lifted: Option<(Pile, usize)>) -> Vec<Spot> {
        let missing = |pile: Pile| match lifted {
            Some((from, count)) if from == pile => count,
            _ => 0,
        };
        let whole = self.card().height;
        let mut spots = Vec::new();
        let mut add = |pile, what, place, shows| {
            spots.push(Spot {
                pile,
                what,
                place,
                shows,
            });
        };
        let high = self.table.pack.len().div_ceil(8);
        let [right, down] = self.look.size.solitaire.heap.map(|step| self.px(step));
        let more = high.saturating_sub(1) as i32;
        let mut pack = self.of(Pile::Pack);
        (pack.width, pack.height) = (pack.width + more * right, pack.height + more * down);
        add(Pile::Pack, What::Pack { high }, pack, pack.height);

        add(Pile::Open, What::Empty, self.of(Pile::Open), whole);
        let shown = self.shown_open(missing(Pile::Open));
        let last = shown.len();
        for (at, (card, place)) in shown.into_iter().enumerate() {
            let count = usize::from(at + 1 == last);
            add(Pile::Open, What::Open { card, count }, place, whole);
        }
        for (at, cards) in self.table.suits.iter().enumerate() {
            let pile = Pile::Suit(at);
            let place = self.of(pile);
            add(pile, What::Empty, place, whole);
            if let Some(card) = cards[..cards.len() - missing(pile)].last() {
                add(
                    pile,
                    What::Open {
                        card: *card,
                        count: 1,
                    },
                    place,
                    whole,
                );
            }
        }
        // The next card covers all but this much. Its corners are round, so a little more is drawn.
        let corner = self.px(self.look.size.solitaire.corner);
        for (row, cards) in self.table.rows.iter().enumerate() {
            let pile = Pile::Row(row);
            add(pile, What::Empty, self.of(pile), whole);
            let count = cards.cards.len() - missing(pile);
            for (at, card) in cards.cards[..count].iter().enumerate() {
                let place = self.in_row(row, at);
                let what = match at < cards.closed {
                    true => What::Closed {
                        number: at + 1,
                        is_top: at + 1 == cards.cards.len(),
                    },
                    false => What::Open {
                        card: *card,
                        count: cards.cards.len() - at,
                    },
                };
                let shows = match at + 1 == count {
                    true => whole,
                    false => self.in_row(row, at + 1).y - place.y + corner,
                };
                add(pile, what, place, shows.min(whole));
            }
        }
        spots
    }

    /// Where the card is that so many others lie on, counted with itself from the top. The place itself if there is none.
    pub fn place_from_top(&self, pile: Pile, count: usize) -> Rect {
        match pile {
            Pile::Row(row) => {
                let cards = self.table.rows[row].cards.len();
                self.in_row(row, cards.saturating_sub(count.max(1)))
            }
            Pile::Open => {
                let shown = self.shown_open(0);
                shown.last().map_or(self.of(pile), |(_, place)| *place)
            }
            _ => self.of(pile),
        }
    }

    pub fn goal(&self, pile: Pile) -> Goal {
        let mark = self.place_from_top(pile, 1);
        Goal {
            pile,
            around: self.of(pile).union(mark),
            mark,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::Suit;
    use crate::game::Row;

    /// The longest pile there can be: six closed cards, and on them all from the king to the ace.
    fn longest() -> Table {
        let mut table = Table::default();
        let open = (1..=13).rev().map(|rank| Card {
            suit: if rank % 2 == 0 {
                Suit::Hearts
            } else {
                Suit::Clubs
            },
            rank,
        });
        let closed = (1..=6).map(|rank| Card {
            suit: Suit::Spades,
            rank,
        });
        table.rows = std::array::from_fn(|_| Row {
            closed: 6,
            cards: closed.clone().chain(open.clone()).collect(),
        });
        table
    }

    #[test]
    fn seven_of_the_longest_piles_fit_into_the_smallest_window() {
        let look = Look::built_in();
        let sizes = &look.size.solitaire;
        let bars = look.size.menu.bar + look.size.list.status;
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for [wide, high] in [sizes.least, look.size.open.solitaire] {
                let size = Size::new(px(wide, scale), px(high - bars, scale));
                let table = longest();
                let places = Places::new(&table, size, scale, look);
                let whole = Rect::from_size(size);
                let spots = places.spots(None);
                for spot in &spots {
                    assert!(whole.contains_rect(spot.place), "{spot:?} at {scale}");
                }
                // The number of a covered card shows: it ends 17 below its edge.
                let open = spots
                    .iter()
                    .filter(|spot| matches!(spot.what, What::Open { .. }));
                assert!(open.clone().count() == 7 * 13);
                assert!(open.into_iter().all(|spot| spot.shows >= px(17.0, scale)));
            }
        }
    }

    #[test]
    fn a_short_pile_has_room_and_a_long_one_gets_closer_together() {
        let look = Look::built_in();
        let mut table = longest();
        table.rows[0].cards.truncate(9);
        let places = Places::new(&table, Size::new(728, 518), 1.0, look);
        assert_eq!(places.steps(0), (5, 27));
        let (closed, open) = places.steps(1);
        assert!(closed <= 5 && (17..27).contains(&open), "{closed} {open}");
        let large = Places::new(&table, Size::new(1200, 900), 1.0, look);
        assert_eq!(large.steps(1), (5, 27));
    }

    #[test]
    fn three_cards_from_the_pack_lie_side_by_side_until_they_are_taken() {
        let mut table = Table {
            open: Card::all().take(5).collect(),
            fan: 3,
            ..Table::default()
        };
        let places = Places::new(&table, Size::new(728, 518), 1.0, Look::built_in());
        let ranks = |lifted| -> Vec<(u8, i32)> {
            let left = places.of(Pile::Open).x;
            let shown = places.shown_open(lifted).into_iter();
            shown
                .map(|(card, place)| (card.rank, place.x - left))
                .collect()
        };
        assert_eq!(ranks(0), [(3, 0), (4, 16), (5, 32)]);
        assert_eq!(ranks(1), [(3, 0), (4, 16)]);
        table.fan = 1;
        let places = Places::new(&table, Size::new(728, 518), 1.0, Look::built_in());
        assert_eq!(places.shown_open(1)[0].0.rank, 4);
    }
}
