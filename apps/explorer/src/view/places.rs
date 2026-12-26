//! Where the icons on the desktop are, in physical pixels from its upper left corner.
//!
//! The views are laid out by the toolkit, and the pointer is looked up here. Both start from the same places, so that a click
//! lands on what is seen.

use doma_toolkit::{Point, Rect};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places(pub Vec<Rect>);

/// How icons without a place of their own stand: in columns from the upper left, each of them from the top down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub cell: (i32, i32),
    /// The first one.
    pub corner: (i32, i32),
    /// How far down they go.
    pub height: i32,
}

impl Places {
    /// `put` says where an icon was put by hand. The others fill what is left in their order.
    pub fn new(count: usize, grid: Grid, put: impl Fn(usize) -> Option<(i32, i32)>) -> Places {
        let (wide, high) = grid.cell;
        let own: Vec<Option<Rect>> = (0..count)
            .map(|at| put(at).map(|(x, y)| Rect::new(x, y, wide, high)))
            .collect();
        let taken: Vec<Rect> = own.iter().flatten().copied().collect();
        let down = ((grid.height - grid.corner.1) / high.max(1)).max(1);
        let mut free = (0..)
            .map(|n| {
                Rect::new(
                    grid.corner.0 + n / down * wide,
                    grid.corner.1 + n % down * high,
                    wide,
                    high,
                )
            })
            .filter(|cell| {
                // Half covered is still covered, but a small overlap at the edge is nobody's problem.
                let covers = |taken: &Rect| {
                    let both = taken.intersect(*cell);
                    both.width * 2 > wide && both.height * 2 > high
                };
                !taken.iter().any(covers)
            });
        let cells = own.into_iter().map(|own| own.or_else(|| free.next()));
        Places(cells.map(Option::unwrap_or_default).collect())
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    pub fn of(&self, item: usize) -> Option<Rect> {
        self.0.get(item).copied()
    }

    /// The last one is in front.
    pub fn at(&self, at: Point) -> Option<usize> {
        self.0.iter().rposition(|cell| cell.contains(at))
    }

    /// Everything that this part of the desktop touches.
    pub fn within(&self, part: Rect) -> impl Iterator<Item = usize> {
        let touches = move |cell: &Rect| !cell.intersect(part).is_empty();
        let cells = self.0.iter().enumerate();
        cells
            .filter(move |(_, cell)| touches(cell))
            .map(|(at, _)| at)
    }

    /// The next item in a direction, for the arrow keys: `(0, 1)` is down.
    pub fn next(&self, from: usize, (dx, dy): (i32, i32)) -> Option<usize> {
        let here = middle(self.0.get(from)?);
        let candidates = self.0.iter().enumerate().filter_map(|(at, cell)| {
            let there = middle(cell);
            let (x, y) = (there.x - here.x, there.y - here.y);
            let (ahead, aside) = if dx != 0 {
                (x * dx, y.abs())
            } else {
                (y * dy, x.abs())
            };
            // Straight ahead comes before nearer but to the side.
            (at != from && ahead > 0 && aside <= ahead * 2 + cell.height)
                .then_some((ahead + aside * 3, at))
        });
        candidates.min().map(|(_, at)| at)
    }
}

fn middle(rect: &Rect) -> Point {
    Point::new(rect.x + rect.width / 2, rect.y + rect.height / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid {
        cell: (75, 75),
        corner: (4, 12),
        height: 250,
    };

    #[test]
    fn icons_fill_the_places_that_are_free() {
        let places = Places::new(4, GRID, |_| None);
        let of = |places: &Places, at| places.of(at).unwrap().origin();
        assert_eq!(of(&places, 0), Point::new(4, 12));
        assert_eq!(of(&places, 2), Point::new(4, 162));
        assert_eq!(of(&places, 3), Point::new(79, 12));
        // The last one was put where the first would go.
        let places = Places::new(4, GRID, |at| (at == 3).then_some((6, 14)));
        assert_eq!(of(&places, 3), Point::new(6, 14));
        assert_eq!(of(&places, 0), Point::new(4, 87));
        assert_eq!(places.at(Point::new(5, 88)), Some(0));
        assert_eq!(places.at(Point::new(300, 300)), None);
    }

    #[test]
    fn arrow_keys_go_to_the_neighbour() {
        let places = Places::new(5, GRID, |_| None);
        assert_eq!(places.next(0, (0, 1)), Some(1));
        assert_eq!(places.next(0, (1, 0)), Some(3));
        assert_eq!(places.next(4, (-1, 0)), Some(1));
        assert_eq!(places.next(0, (-1, 0)), None);
        assert_eq!(places.next(2, (0, 1)), None);
    }
}
