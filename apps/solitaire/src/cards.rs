//! The 52 cards, and how a number becomes the order they lie in.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Suit {
    Clubs,
    Diamonds,
    Hearts,
    Spades,
}

impl Suit {
    pub const ALL: [Suit; 4] = [Suit::Clubs, Suit::Diamonds, Suit::Hearts, Suit::Spades];

    pub fn is_red(self) -> bool {
        matches!(self, Suit::Diamonds | Suit::Hearts)
    }

    pub fn name(self) -> &'static str {
        match self {
            Suit::Clubs => "clubs",
            Suit::Diamonds => "diamonds",
            Suit::Hearts => "hearts",
            Suit::Spades => "spades",
        }
    }
}

pub const ACE: u8 = 1;
pub const KING: u8 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Card {
    pub suit: Suit,
    /// From 1, the ace, to 13, the king.
    pub rank: u8,
}

impl Card {
    /// All of them, suit by suit.
    pub fn all() -> impl Iterator<Item = Card> {
        let suit = |suit| (ACE..=KING).map(move |rank| Card { suit, rank });
        Suit::ALL.into_iter().flat_map(suit)
    }

    fn rank_name(self) -> String {
        match self.rank {
            ACE => "ace".into(),
            11 => "jack".into(),
            12 => "queen".into(),
            KING => "king".into(),
            rank => rank.to_string(),
        }
    }

    /// The end of the ID of a card on the table, such as `7-of-hearts`.
    pub fn id(self) -> String {
        format!("{}-of-{}", self.rank_name(), self.suit.name())
    }

    /// Whether this one goes on that one in a pile: one less, and of the other color.
    pub fn goes_on(self, other: Card) -> bool {
        self.rank + 1 == other.rank && self.suit.is_red() != other.suit.is_red()
    }
}

/// `7 of hearts`, `Queen of spades`.
impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rank = self.rank_name();
        let (first, rest) = rank.split_at(1);
        write!(f, "{}{rest} of {}", first.to_uppercase(), self.suit.name())
    }
}

/// Numbers that look random and are always the same for the same seed (SplitMix64). A seed in a file or in a test has to mean
/// the same deal forever, which no crate promises of its own numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Chance {
        Chance(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// One of `count` numbers from 0 on.
    pub fn below(&mut self, count: usize) -> usize {
        ((u128::from(self.next()) * count as u128) >> 64) as usize
    }

    pub fn between(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// All cards in the order that belongs to this number.
pub fn shuffled(seed: u64) -> Vec<Card> {
    let mut cards: Vec<Card> = Card::all().collect();
    let mut chance = Chance::new(seed);
    for last in (1..cards.len()).rev() {
        cards.swap(last, chance.below(last + 1));
    }
    cards
}
