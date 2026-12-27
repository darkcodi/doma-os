//! The rules: where the mines are, what a click opens, and who has won.
//!
//! ```
//! use doma_minesweeper::{game::{Game, Phase}, levels::Size};
//! let mut game = Game::new(Size { wide: 9, high: 9, mines: 10 }, 7);
//! game.open(40);
//! assert_eq!(game.phase(), Phase::Running, "the first one is never a mine");
//! assert_eq!(game.left(), 10);
//! ```

use crate::levels::Size;

#[cfg(test)]
mod tests;

/// How far a game is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is open yet.
    Ready,
    Running,
    Won,
    Lost,
}

/// What somebody has put on a closed field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mark {
    #[default]
    None,
    Flag,
    Question,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Field {
    mine: bool,
    open: bool,
    mark: Mark,
}

/// What a field looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shown {
    Closed,
    Flag,
    Question,
    /// Open, with so many mines around it.
    Open(u8),
    /// After a loss: a mine that nobody has found.
    Mine,
    /// The mine that was hit.
    Hit,
    /// A flag where no mine is.
    WrongFlag,
}

/// One game. Its fields are counted row by row, from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    size: Size,
    fields: Vec<Field>,
    phase: Phase,
}

impl Game {
    /// The same seed always gives the same board.
    pub fn new(size: Size, seed: u64) -> Game {
        let count = size.wide * size.high;
        let mut fields = vec![Field::default(); count];
        let mut places: Vec<usize> = (0..count).collect();
        let mut random = Random(seed);
        for at in 0..size.mines.min(count) {
            let other = at + random.below(count - at);
            places.swap(at, other);
            fields[places[at]].mine = true;
        }
        Game {
            size,
            fields,
            phase: Phase::Ready,
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether anything can still be opened or marked.
    pub fn is_on(&self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Running)
    }

    /// How many mines have no flag yet. Below zero if there are more flags than mines.
    pub fn left(&self) -> i32 {
        let flags = self.fields.iter().filter(|field| field.mark == Mark::Flag);
        self.size.mines as i32 - flags.count() as i32
    }

    pub fn shown(&self, at: usize) -> Shown {
        let field = self.fields[at];
        let lost = self.phase == Phase::Lost;
        match field.mark {
            _ if field.open && field.mine => Shown::Hit,
            _ if field.open => Shown::Open(self.mines_around(at)),
            Mark::Flag if lost && !field.mine => Shown::WrongFlag,
            Mark::Flag => Shown::Flag,
            _ if lost && field.mine => Shown::Mine,
            Mark::Question => Shown::Question,
            Mark::None => Shown::Closed,
        }
    }

    /// Where the mines are, for tests. The first click can still move one.
    pub fn mines(&self) -> Vec<usize> {
        let fields = self.fields.iter().enumerate();
        fields
            .filter(|(_, field)| field.mine)
            .map(|(at, _)| at)
            .collect()
    }

    /// The fields that touch this one: eight, and fewer at the edge.
    pub fn around(&self, at: usize) -> impl Iterator<Item = usize> + use<> {
        let Size { wide, high, .. } = self.size;
        let (row, column) = (at / wide, at % wide);
        let rows = row.saturating_sub(1)..(row + 2).min(high);
        rows.flat_map(move |row| {
            let columns = column.saturating_sub(1)..(column + 2).min(wide);
            columns.map(move |column| row * wide + column)
        })
        .filter(move |other| *other != at)
    }

    fn mines_around(&self, at: usize) -> u8 {
        self.around(at).filter(|at| self.fields[*at].mine).count() as u8
    }

    /// Whether this field is open and says how many mines are around it.
    pub fn is_number(&self, at: usize) -> bool {
        matches!(self.shown(at), Shown::Open(1..))
    }

    /// Opens a field, and everything around it as long as no mine is near. A flag protects its field.
    pub fn open(&mut self, at: usize) {
        if !self.is_on() || !self.can_open(at) {
            return;
        }
        if self.phase == Phase::Ready {
            self.phase = Phase::Running;
            self.make_safe(at);
        }
        self.open_all(vec![at]);
    }

    /// Opens what is around a number once so many flags are there. A wrong flag costs the game.
    pub fn open_around(&mut self, at: usize) {
        let Shown::Open(mines) = self.shown(at) else {
            return;
        };
        let flags = self
            .around(at)
            .filter(|at| self.fields[*at].mark == Mark::Flag);
        if self.phase == Phase::Running && mines > 0 && flags.count() == usize::from(mines) {
            let closed = self.around(at).filter(|at| self.can_open(*at)).collect();
            self.open_all(closed);
        }
    }

    /// Goes on to the next mark: a flag, a question mark if there are any, and nothing.
    pub fn mark(&mut self, at: usize, questions: bool) {
        if !self.is_on() || self.fields[at].open {
            return;
        }
        let mark = &mut self.fields[at].mark;
        *mark = match *mark {
            Mark::None => Mark::Flag,
            Mark::Flag if questions => Mark::Question,
            Mark::Flag | Mark::Question => Mark::None,
        };
    }

    /// Whether a click on this field opens it.
    pub fn can_open(&self, at: usize) -> bool {
        !self.fields[at].open && self.fields[at].mark != Mark::Flag
    }

    /// The first click never hits a mine. If one is there, it goes to the first free field from the upper left.
    fn make_safe(&mut self, at: usize) {
        if !self.fields[at].mine {
            return;
        }
        if let Some(free) = self.fields.iter().position(|field| !field.mine) {
            self.fields[at].mine = false;
            self.fields[free].mine = true;
        }
    }

    fn open_all(&mut self, mut next: Vec<usize>) {
        while let Some(at) = next.pop() {
            if !self.can_open(at) {
                continue;
            }
            self.fields[at] = Field {
                open: true,
                mark: Mark::None,
                ..self.fields[at]
            };
            if self.fields[at].mine {
                self.phase = Phase::Lost;
            } else if self.mines_around(at) == 0 {
                next.extend(self.around(at));
            }
        }
        if self.phase == Phase::Running && self.fields.iter().all(|field| field.open != field.mine)
        {
            self.phase = Phase::Won;
            for field in self.fields.iter_mut().filter(|field| field.mine) {
                field.mark = Mark::Flag;
            }
        }
    }
}

/// [SplitMix64](https://prng.di.unimi.it/splitmix64.c): short, and the same everywhere and in every version.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        ((u128::from(self.next()) * end as u128) >> 64) as usize
    }
}
