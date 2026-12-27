//! How large a board is, and who was the fastest on it.

use serde::{Deserialize, Serialize};

/// What a clock shows at most, and the best time as long as there is none.
pub const LONGEST: u32 = 999;
/// Whoever doesn't say who they are.
pub const NOBODY: &str = "Anonymous";
/// Letters in a name.
pub const LONGEST_NAME: usize = 32;

/// How many fields and mines there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub wide: usize,
    pub high: usize,
    pub mines: usize,
}

/// What somebody can choose for a board of their own.
pub const HIGH: (usize, usize) = (9, 24);
pub const WIDE: (usize, usize) = (9, 30);
pub const FEWEST_MINES: usize = 10;

impl Size {
    /// The most mines that fit: a row and a column stay free.
    pub fn most_mines(self) -> usize {
        self.wide.saturating_sub(1) * self.high.saturating_sub(1)
    }

    /// The nearest one that can be chosen.
    pub fn within_limits(self) -> Size {
        let size = Size {
            wide: self.wide.clamp(WIDE.0, WIDE.1),
            high: self.high.clamp(HIGH.0, HIGH.1),
            ..self
        };
        Size {
            mines: self.mines.clamp(FEWEST_MINES, size.most_mines()),
            ..size
        }
    }
}

/// The three that have a best time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    Beginner,
    Intermediate,
    Expert,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Beginner, Level::Intermediate, Level::Expert];

    pub const fn size(self) -> Size {
        let (wide, high, mines) = match self {
            Level::Beginner => (9, 9, 10),
            Level::Intermediate => (16, 16, 40),
            Level::Expert => (30, 16, 99),
        };
        Size { wide, high, mines }
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Beginner => "Beginner",
            Level::Intermediate => "Intermediate",
            Level::Expert => "Expert",
        }
    }
}

/// The fastest game of a level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Best {
    pub seconds: u32,
    pub name: String,
}

impl Default for Best {
    fn default() -> Best {
        Best {
            seconds: LONGEST,
            name: NOBODY.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BestTimes {
    beginner: Best,
    intermediate: Best,
    expert: Best,
}

impl BestTimes {
    pub fn of(&self, level: Level) -> &Best {
        match level {
            Level::Beginner => &self.beginner,
            Level::Intermediate => &self.intermediate,
            Level::Expert => &self.expert,
        }
    }

    pub fn is_beaten_by(&self, level: Level, seconds: u32) -> bool {
        seconds < self.of(level).seconds
    }

    pub fn set(&mut self, level: Level, best: Best) {
        *match level {
            Level::Beginner => &mut self.beginner,
            Level::Intermediate => &mut self.intermediate,
            Level::Expert => &mut self.expert,
        } = best;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_board_of_your_own_has_limits() {
        let limited = |wide, high, mines| {
            let size = Size { wide, high, mines }.within_limits();
            (size.wide, size.high, size.mines)
        };
        assert_eq!(limited(0, 0, 0), (9, 9, 10));
        assert_eq!(limited(1000, 1000, 1000), (30, 24, 667));
        assert_eq!(limited(20, 10, 1000), (20, 10, 171));
        for level in Level::ALL {
            assert_eq!(level.size().within_limits(), level.size());
        }
    }

    #[test]
    fn only_a_faster_time_is_a_best_one() {
        let mut best = BestTimes::default();
        assert!(!best.is_beaten_by(Level::Expert, LONGEST));
        assert!(best.is_beaten_by(Level::Expert, 998));
        let ana = Best {
            seconds: 120,
            name: "Ana".into(),
        };
        best.set(Level::Expert, ana.clone());
        assert!(!best.is_beaten_by(Level::Expert, 120));
        assert_eq!(best.of(Level::Expert), &ana);
        assert_eq!(best.of(Level::Beginner), &Best::default());
    }
}
