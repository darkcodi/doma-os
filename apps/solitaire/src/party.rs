//! The win: one card after the other jumps from its place and bounces over the table, and leaves a trail. The kings go first,
//! in turn over the suits, then the queens, down to the aces.
//!
//! Time goes in steps of a sixtieth of a second, each of them one stamp of the trail. So the trails look the same however often
//! the display shows a picture, and only what has moved is drawn.

use crate::cards::{Card, Chance};
use doma_toolkit::*;
use std::time::Duration;

/// How long a step is, in seconds.
const STEP: f64 = 1.0 / 60.0;
/// More than this at once is no slow computer, but a window that nobody could see for a while. The cards have waited.
const MOST_STEPS: u32 = 4;
/// All of these are in logical pixels and steps.
const SLOWEST: f64 = 1.8;
const FASTEST: f64 = 7.0;
const UP: f64 = -9.0;
const DOWN: f64 = 2.0;
const FALLS: f64 = 0.8;
/// So much of its speed is left after a card has hit the edge.
const KEEPS: f64 = 0.8;

/// A card in the air. The place is that of its corner, in physical pixels.
#[derive(Debug, Clone, PartialEq)]
struct Jump {
    card: Card,
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
}

#[derive(Debug, Clone)]
pub struct Party {
    /// Which cards jump, in turn, and where each one starts.
    cards: Vec<(Card, Point)>,
    next: usize,
    jump: Option<Jump>,
    chance: Chance,
    /// What is left of the time after the last whole step, in seconds.
    rest: f64,
}

impl Party {
    pub fn new(cards: Vec<(Card, Point)>, seed: u64) -> Party {
        Party {
            cards,
            next: 0,
            jump: None,
            chance: Chance::new(seed),
            rest: 0.0,
        }
    }

    pub fn is_over(&self) -> bool {
        self.jump.is_none() && self.next >= self.cards.len()
    }

    /// Lets time pass, and says where a card was seen meanwhile.
    pub fn pass(
        &mut self,
        time: Duration,
        table: Size,
        card: Size,
        scale: f32,
        mut stamp: impl FnMut(Card, Point),
    ) {
        self.rest += time.as_secs_f64();
        // A picture comes a little early or late, and is still the next step.
        let steps = (self.rest / STEP).round() as u32;
        self.rest -= f64::from(steps) * STEP;
        if steps > MOST_STEPS {
            self.rest = 0.0;
        }
        for _ in 0..steps.min(MOST_STEPS) {
            if let Some((card, at)) = self.step(table, card, f64::from(scale)) {
                stamp(card, at);
            }
        }
    }

    fn step(&mut self, table: Size, size: Size, scale: f64) -> Option<(Card, Point)> {
        let jump = match &mut self.jump {
            Some(jump) => {
                jump.x += jump.dx;
                jump.y += jump.dy;
                jump.dy += FALLS * scale;
                let floor = f64::from(table.height - size.height);
                if jump.y > floor {
                    jump.y = floor;
                    jump.dy = -jump.dy * KEEPS;
                }
                jump
            }
            None => {
                let (card, at) = *self.cards.get(self.next)?;
                self.next += 1;
                let side = if self.chance.below(5) < 3 { -1.0 } else { 1.0 };
                self.jump.insert(Jump {
                    card,
                    x: f64::from(at.x),
                    y: f64::from(at.y),
                    dx: self.chance.between(SLOWEST, FASTEST) * side * scale,
                    dy: self.chance.between(UP, DOWN) * scale,
                })
            }
        };
        let at = Point::new(jump.x.round() as i32, jump.y.round() as i32);
        let card = jump.card;
        if at.x + size.width <= 0 || at.x >= table.width {
            self.jump = None;
        }
        Some((card, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::Suit;

    #[test]
    fn cards_jump_one_by_one_lose_height_and_are_gone_in_the_end() {
        let table = Size::new(728, 518);
        let card = Size::new(88, 124);
        let kings = Suit::ALL.map(|suit| Card { suit, rank: 13 });
        let starts = kings.iter().enumerate();
        let starts: Vec<_> = starts
            .map(|(at, king)| (*king, Point::new(300 + at as i32 * 100, 12)))
            .collect();
        for seed in 0..20 {
            let mut party = Party::new(starts.clone(), seed);
            let mut seen: Vec<(Card, Point)> = Vec::new();
            let mut pictures = 0;
            while !party.is_over() {
                party.pass(
                    Duration::from_micros(16_667),
                    table,
                    card,
                    1.0,
                    |card, at| {
                        seen.push((card, at));
                    },
                );
                pictures += 1;
                assert!(pictures < 4 * 500, "it never ends with {seed}");
            }
            let mut order: Vec<Card> = seen.iter().map(|(card, _)| *card).collect();
            order.dedup();
            assert_eq!(order, kings);
            for (king, start) in &starts {
                let way: Vec<Point> = seen
                    .iter()
                    .filter(|(c, _)| c == king)
                    .map(|(_, at)| *at)
                    .collect();
                assert_eq!(way[0], *start);
                let last = way[way.len() - 1];
                assert!(last.x <= -88 || last.x >= 728, "{last:?}");
                assert!(
                    way.iter().all(|at| at.y <= 518 - 124),
                    "one fell through the edge"
                );
                // Each time it comes up less high.
                let tops = way
                    .windows(3)
                    .filter(|w| w[1].y < w[0].y && w[1].y <= w[2].y);
                let tops: Vec<i32> = tops.map(|w| w[1].y).collect();
                let lower = |pair: &[i32]| pair[1] >= pair[0] - 1;
                assert!(tops.windows(2).all(lower), "{tops:?} with {seed}");
            }
        }
    }

    /// The display of a gaming computer shows 144 pictures a second, and a slow one 30.
    #[test]
    fn it_is_as_fast_on_every_display() {
        let (table, card) = (Size::new(728, 518), Size::new(88, 124));
        for pictures in [30, 60, 75, 144] {
            let starts = Card::all().map(|card| (card, Point::new(300, 12)));
            let mut party = Party::new(starts.collect(), 1);
            let mut stamps = 0;
            for _ in 0..pictures * 5 {
                let time = Duration::from_secs(1) / pictures;
                party.pass(time, table, card, 1.0, |_, _| stamps += 1);
            }
            assert!((299..=301).contains(&stamps), "{stamps} with {pictures}");
        }
    }

    #[test]
    fn a_long_pause_moves_nothing_far() {
        let king = Card {
            suit: Suit::Hearts,
            rank: 13,
        };
        let mut party = Party::new(vec![(king, Point::new(300, 12))], 1);
        let mut stamps = 0;
        let (table, card) = (Size::new(728, 518), Size::new(88, 124));
        party.pass(Duration::from_secs(60), table, card, 1.0, |_, _| {
            stamps += 1
        });
        assert_eq!(stamps, MOST_STEPS);
        party.pass(Duration::from_millis(17), table, card, 1.0, |_, _| {
            stamps += 1
        });
        assert_eq!(stamps, MOST_STEPS + 1);
    }
}
