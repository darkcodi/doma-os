//! Where everything in a folder's window is. Pure arithmetic, in physical pixels from the top left corner of what scrolls.
//!
//! The views are laid out by the toolkit, and the pointer is looked up here. Both start from the same sizes of the look, so
//! that a click lands on what is seen.

use doma_toolkit::{Point, Rect};

/// The part of a window that a group of files is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ground {
    Kept,
    Temporary,
    Plain,
}

/// One group of files on its ground.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub ground: Ground,
    /// The number of its first item. Items are counted through all zones.
    pub first: usize,
    pub count: usize,
    /// Of the ground.
    pub top: i32,
    pub bottom: i32,
    /// Where the items begin, below the ledge.
    pub inside: i32,
}

/// Where the items are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Places {
    /// One below the other, all of this height.
    Rows { zones: Vec<Zone>, height: i32 },
    /// Icons, each at its own place.
    Cells { zones: Vec<Zone>, cells: Vec<Rect> },
}

/// What the rows of a list measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSizes {
    pub row: i32,
    /// From the top of a temporary zone to its first item. `whole` counts if it is the only zone.
    pub ledge: i32,
    pub ledge_whole: i32,
    pub below_kept: i32,
    pub below_temporary: i32,
}

/// What icons measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellSizes {
    pub cell: (i32, i32),
    pub gap: (i32, i32),
    pub padding: (i32, i32),
    pub ledge: i32,
    pub ledge_whole: i32,
    /// How much of the content shows across.
    pub width: i32,
}

/// A zone before anything is measured: its ground, whether it has a line above it, and how many items it has.
pub type Group = (Ground, bool, usize);

impl Places {
    pub fn rows(groups: &[Group], sizes: &RowSizes) -> Places {
        let (mut top, mut first) = (0, 0);
        let zones = groups.iter().map(|&(ground, ledge, count)| {
            let inside = top + ledge_height(ledge, groups.len(), sizes.ledge, sizes.ledge_whole);
            let below = match ground {
                Ground::Kept => sizes.below_kept,
                Ground::Temporary => sizes.below_temporary,
                Ground::Plain => 0,
            };
            let bottom = inside + count as i32 * sizes.row + below;
            let zone = Zone {
                ground,
                first,
                count,
                top,
                bottom,
                inside,
            };
            (top, first) = (bottom, first + count);
            zone
        });
        Places::Rows {
            zones: zones.collect(),
            height: sizes.row,
        }
    }

    /// `put` says where an icon was put by hand, from the corner of its zone. The others fill the free places in order.
    pub fn cells(
        groups: &[Group],
        sizes: &CellSizes,
        put: impl Fn(usize) -> Option<(i32, i32)>,
    ) -> Places {
        let (wide, high) = sizes.cell;
        let across = ((sizes.width - 2 * sizes.padding.0 + sizes.gap.0)
            / (wide + sizes.gap.0).max(1))
        .max(1);
        let (mut top, mut first) = (0, 0);
        let mut cells = Vec::new();
        let mut zones = Vec::new();
        for &(ground, ledge, count) in groups {
            let inside = top + ledge_height(ledge, groups.len(), sizes.ledge, sizes.ledge_whole);
            let own: Vec<Option<Rect>> = (first..first + count)
                .map(|at| {
                    let (x, y) = put(at)?;
                    Some(Rect::new(x.max(0), inside + y.max(0), wide, high))
                })
                .collect();
            let taken: Vec<Rect> = own.iter().flatten().copied().collect();
            let mut free = (0..).map(|n| {
                Rect::new(
                    sizes.padding.0 + (n % across) * (wide + sizes.gap.0),
                    inside + sizes.padding.1 + (n / across) * (high + sizes.gap.1),
                    wide,
                    high,
                )
            });
            let mut lowest = inside;
            for own in own {
                let cell = own.unwrap_or_else(|| {
                    // Half covered is still covered, but a small overlap at the edge is nobody's problem.
                    let is_free = |cell: &Rect| {
                        let covers = |other: &Rect| {
                            let both = other.intersect(*cell);
                            both.width > wide / 4 && both.height > high / 4
                        };
                        !taken.iter().any(covers)
                    };
                    free.find(is_free).unwrap_or_default()
                });
                lowest = lowest.max(cell.bottom());
                cells.push(cell);
            }
            let bottom = lowest + sizes.padding.1;
            zones.push(Zone {
                ground,
                first,
                count,
                top,
                bottom,
                inside,
            });
            (top, first) = (bottom, first + count);
        }
        Places::Cells { zones, cells }
    }

    pub fn zones(&self) -> &[Zone] {
        match self {
            Places::Rows { zones, .. } | Places::Cells { zones, .. } => zones,
        }
    }

    pub fn count(&self) -> usize {
        self.zones()
            .last()
            .map_or(0, |zone| zone.first + zone.count)
    }

    /// The place of an item. A row is as wide as anything.
    pub fn of(&self, item: usize) -> Option<Rect> {
        match self {
            Places::Rows { zones, height } => {
                let zone = zones
                    .iter()
                    .find(|zone| (zone.first..zone.first + zone.count).contains(&item))?;
                let top = zone.inside + (item - zone.first) as i32 * height;
                Some(Rect::new(0, top, i32::MAX / 4, *height))
            }
            Places::Cells { cells, .. } => cells.get(item).copied(),
        }
    }

    pub fn at(&self, at: Point) -> Option<usize> {
        match self {
            Places::Rows { zones, height } => {
                let zone = zones
                    .iter()
                    .find(|zone| (zone.inside..zone.bottom).contains(&at.y))?;
                let row = ((at.y - zone.inside) / (*height).max(1)) as usize;
                (row < zone.count).then_some(zone.first + row)
            }
            // The last one is in front.
            Places::Cells { cells, .. } => cells.iter().rposition(|cell| cell.contains(at)),
        }
    }

    /// Everything that this part of the content touches.
    pub fn within(&self, part: Rect) -> Vec<usize> {
        match self {
            Places::Rows { height, .. } => (0..self.count())
                .filter(|item| {
                    let top = self.of(*item).map_or(0, |place| place.y);
                    top < part.bottom() && top + height > part.y
                })
                .collect(),
            Places::Cells { cells, .. } => {
                let touches = |cell: &Rect| !cell.intersect(part).is_empty();
                (0..cells.len()).filter(|at| touches(&cells[*at])).collect()
            }
        }
    }

    /// The ground at this height. Below everything, the last one goes on.
    pub fn ground(&self, y: i32) -> Option<&Zone> {
        let zones = self.zones();
        zones.iter().find(|zone| y < zone.bottom).or(zones.last())
    }

    /// The next item in a direction, for the arrow keys: `(0, 1)` is down.
    pub fn next(&self, from: usize, (dx, dy): (i32, i32)) -> Option<usize> {
        let Places::Cells { cells, .. } = self else {
            let next = from as i64 + i64::from(dy);
            return usize::try_from(next)
                .ok()
                .filter(|next| dx == 0 && *next < self.count());
        };
        let here = middle(cells.get(from)?);
        let candidates = cells.iter().enumerate().filter_map(|(at, cell)| {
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

fn ledge_height(ledge: bool, zones: usize, among: i32, whole: i32) -> i32 {
    match (ledge, zones) {
        (false, _) => 0,
        (true, 1) => whole,
        (true, _) => among,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: RowSizes = RowSizes {
        row: 20,
        ledge: 23,
        ledge_whole: 22,
        below_kept: 5,
        below_temporary: 6,
    };
    const CELLS: CellSizes = CellSizes {
        cell: (92, 66),
        gap: (2, 4),
        padding: (8, 10),
        ledge: 23,
        ledge_whole: 22,
        width: 300,
    };

    fn height(places: &Places) -> i32 {
        places.zones().last().map_or(0, |zone| zone.bottom)
    }

    #[test]
    fn rows_are_found_where_the_mock_has_them() {
        let places = Places::rows(
            &[(Ground::Kept, false, 9), (Ground::Temporary, true, 4)],
            &ROWS,
        );
        assert_eq!(places.at(Point::new(5, 0)), Some(0));
        assert_eq!(places.at(Point::new(5, 179)), Some(8));
        for nothing in [180, 185, 207] {
            assert_eq!(places.at(Point::new(5, nothing)), None, "{nothing}");
        }
        assert_eq!(places.at(Point::new(5, 208)), Some(9));
        assert_eq!(places.at(Point::new(5, 287)), Some(12));
        assert_eq!(places.at(Point::new(5, 288)), None);
        assert_eq!(height(&places), 294);
        assert_eq!(places.of(12).unwrap().y, 268);
        assert_eq!(places.ground(1000).unwrap().ground, Ground::Temporary);
        assert_eq!(places.within(Rect::new(0, 170, 10, 40)), [8, 9]);
        let whole = Places::rows(&[(Ground::Temporary, true, 1)], &ROWS);
        assert_eq!(whole.of(0).unwrap().y, 22);
        assert_eq!(height(&Places::rows(&[], &ROWS)), 0);
    }

    #[test]
    fn icons_fill_the_places_that_are_free() {
        let groups = [(Ground::Temporary, true, 4)];
        let places = Places::cells(&groups, &CELLS, |_| None);
        let of = |places: &Places, at| places.of(at).unwrap().origin();
        assert_eq!(of(&places, 0), Point::new(8, 32));
        assert_eq!(of(&places, 2), Point::new(196, 32));
        assert_eq!(of(&places, 3), Point::new(8, 102));
        // The last one was put where the first would go.
        let places = Places::cells(&groups, &CELLS, |at| (at == 3).then_some((10, 12)));
        assert_eq!(of(&places, 3), Point::new(10, 34));
        assert_eq!(of(&places, 0), Point::new(102, 32));
        assert_eq!(of(&places, 2), Point::new(8, 102));
        // Far below makes the window's content longer.
        let places = Places::cells(&groups, &CELLS, |at| (at == 0).then_some((0, 900)));
        assert_eq!(height(&places), 22 + 900 + 66 + 10);
    }

    #[test]
    fn arrow_keys_go_to_the_neighbour() {
        let places = Places::cells(&[(Ground::Kept, false, 7)], &CELLS, |_| None);
        assert_eq!(places.next(0, (1, 0)), Some(1));
        assert_eq!(places.next(0, (0, 1)), Some(3));
        assert_eq!(places.next(4, (0, -1)), Some(1));
        assert_eq!(places.next(0, (-1, 0)), None);
        assert_eq!(places.next(6, (0, 1)), None);
        let rows = Places::rows(
            &[(Ground::Kept, false, 2), (Ground::Temporary, true, 2)],
            &ROWS,
        );
        assert_eq!(rows.next(1, (0, 1)), Some(2));
        assert_eq!(rows.next(3, (0, 1)), None);
    }
}
