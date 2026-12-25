//! Where every item of a list or icon view is, worked out from a few numbers. Nothing here grows with the number of
//! items, so ten thousand cost no more than fifty.

use std::ops::Range;

use crate::geometry::{Point, Rect, Size};

/// Places in whole pixels from the upper left corner of the content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Places {
    pub shape: Shape,
    /// The groups from the top. There is always at least one.
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// One below the other, as wide as the list.
    Rows { height: i32 },
    /// Side by side, and in the next line when one is full.
    Cells {
        cell: Size,
        gap: Size,
        left: i32,
        across: usize,
    },
}

/// One group of items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Span {
    /// The number of its first item, counted through all groups.
    pub first: usize,
    pub count: usize,
    pub top: i32,
    /// Where its first item begins, below its heading.
    pub inside: i32,
    pub bottom: i32,
}

/// The room a group needs besides its items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Around {
    pub count: usize,
    pub above: i32,
    pub below: i32,
}

/// Wide enough for every window, and far from the end of what the numbers can hold.
const WIDE: i32 = 1 << 24;

impl Places {
    pub fn new(shape: Shape, groups: &[Around]) -> Places {
        let shape = match shape {
            Shape::Rows { height } => Shape::Rows {
                height: height.max(1),
            },
            Shape::Cells {
                cell,
                gap,
                left,
                across,
            } => Shape::Cells {
                cell: Size::new(cell.width.max(1), cell.height.max(1)),
                gap,
                left,
                across: across.max(1),
            },
        };
        let mut places = Places {
            shape,
            spans: Vec::with_capacity(groups.len()),
        };
        let (mut first, mut top) = (0, 0);
        for group in groups {
            let inside = top + group.above;
            let lines = places.lines(group.count) as i32;
            let items = match shape {
                Shape::Rows { height } => lines * height,
                Shape::Cells { cell, gap, .. } => {
                    (lines * (cell.height + gap.height) - gap.height).max(0)
                }
            };
            let bottom = inside + items + group.below;
            places.spans.push(Span {
                first,
                count: group.count,
                top,
                inside,
                bottom,
            });
            first += group.count;
            top = bottom;
        }
        places
    }

    /// How many cells fit side by side.
    pub fn across(width: i32, left: i32, cell: i32, gap: i32) -> usize {
        ((width - 2 * left + gap) / (cell + gap).max(1)).max(1) as usize
    }

    pub fn count(&self) -> usize {
        self.spans.last().map_or(0, |span| span.first + span.count)
    }

    /// The height of everything.
    pub fn height(&self) -> i32 {
        self.spans.last().map_or(0, |span| span.bottom)
    }

    fn side_by_side(&self) -> usize {
        match self.shape {
            Shape::Rows { .. } => 1,
            Shape::Cells { across, .. } => across,
        }
    }

    fn lines(&self, count: usize) -> usize {
        count.div_ceil(self.side_by_side())
    }

    /// From one line to the next.
    pub fn pitch(&self) -> i32 {
        match self.shape {
            Shape::Rows { height } => height,
            Shape::Cells { cell, gap, .. } => cell.height + gap.height,
        }
    }

    /// The group of an item.
    pub fn span_of(&self, item: usize) -> Option<usize> {
        let after = self
            .spans
            .partition_point(|span| span.first + span.count <= item);
        (after < self.spans.len()).then_some(after)
    }

    /// The group whose ground is at this height. The last one goes on to the bottom.
    pub fn span_at(&self, y: i32) -> Option<usize> {
        if y < 0 || self.spans.is_empty() {
            return None;
        }
        let after = self.spans.partition_point(|span| span.bottom <= y);
        Some(after.min(self.spans.len() - 1))
    }

    pub fn of(&self, item: usize) -> Option<Rect> {
        let span = self.spans[self.span_of(item)?];
        let within = item - span.first;
        Some(match self.shape {
            Shape::Rows { height } => {
                Rect::new(0, span.inside + within as i32 * height, WIDE, height)
            }
            Shape::Cells {
                cell,
                gap,
                left,
                across,
            } => Rect::new(
                left + (within % across) as i32 * (cell.width + gap.width),
                span.inside + (within / across) as i32 * (cell.height + gap.height),
                cell.width,
                cell.height,
            ),
        })
    }

    /// The item at a place.
    pub fn at(&self, at: Point) -> Option<usize> {
        let span = self.spans[self.span_at(at.y)?];
        let line = at.y.checked_sub(span.inside).filter(|y| *y >= 0)? / self.pitch();
        let column = match self.shape {
            Shape::Rows { .. } => 0,
            Shape::Cells {
                cell,
                gap,
                left,
                across,
            } => {
                let column = at.x.checked_sub(left).filter(|x| *x >= 0)? / (cell.width + gap.width);
                (column as usize).lt(&across).then_some(column as usize)?
            }
        };
        let within = line as usize * self.side_by_side() + column;
        let item = (within < span.count).then_some(span.first + within)?;
        self.of(item).filter(|place| place.contains(at))?;
        Some(item)
    }

    /// The items of a group whose lines are between these heights.
    pub fn between(&self, span: &Span, from: i32, to: i32) -> Range<usize> {
        let (pitch, side) = (self.pitch(), self.side_by_side());
        let lines = self.lines(span.count) as i32;
        let first = ((from - span.inside).div_euclid(pitch)).clamp(0, lines) as usize;
        let last = ((to - span.inside + pitch - 1).div_euclid(pitch)).clamp(0, lines) as usize;
        let end = |line: usize| span.first + (line * side).min(span.count);
        end(first)..end(last.max(first))
    }

    /// Every item that a frame touches, from the top.
    pub fn within(&self, frame: Rect) -> impl Iterator<Item = usize> + '_ {
        self.spans
            .iter()
            .flat_map(move |span| self.between(span, frame.y, frame.bottom()))
            .filter(move |item| self.of(*item).is_some_and(|place| place.intersects(frame)))
    }

    /// The next item in this direction: `across` to the right, `down` below. `None` at the end.
    pub fn step(&self, from: usize, across: i32, down: i32) -> Option<usize> {
        let count = self.count();
        if across != 0 {
            let next = from.checked_add_signed(across as isize)?;
            return (next < count).then_some(next);
        }
        let at = self.span_of(from)?;
        let (span, side) = (self.spans[at], self.side_by_side());
        let within = from - span.first;
        let (line, column) = (within / side, within % side);
        if down < 0 {
            if line > 0 {
                return Some(from - side);
            }
            // The last line of the group above, in the same column if it is long enough.
            let above = self.spans[..at].iter().rev().find(|span| span.count > 0)?;
            let last = (self.lines(above.count) - 1) * side;
            return Some(above.first + (last + column).min(above.count - 1));
        }
        if (line + 1) * side < span.count {
            return Some(span.first + ((line + 1) * side + column).min(span.count - 1));
        }
        let below = self.spans[at + 1..].iter().find(|span| span.count > 0)?;
        Some(below.first + column.min(below.count - 1))
    }

    /// The item about this many pixels below, or above.
    pub fn far(&self, from: usize, by: i32) -> usize {
        let lines = (by.abs() / self.pitch()).max(1);
        let mut at = from;
        for _ in 0..lines {
            match self.step(at, 0, by.signum()) {
                Some(next) => at = next,
                None if self.side_by_side() > 1 => break,
                None if by < 0 => return 0,
                None => return self.count().saturating_sub(1),
            }
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(counts: &[usize]) -> Places {
        let groups: Vec<Around> = counts
            .iter()
            .map(|count| Around {
                count: *count,
                above: 23,
                below: 5,
            })
            .collect();
        Places::new(Shape::Rows { height: 20 }, &groups)
    }

    fn cells(counts: &[usize]) -> Places {
        let groups: Vec<Around> = counts
            .iter()
            .map(|count| Around {
                count: *count,
                above: 10,
                below: 10,
            })
            .collect();
        let shape = Shape::Cells {
            cell: Size::new(90, 60),
            gap: Size::new(2, 4),
            left: 8,
            across: 4,
        };
        Places::new(shape, &groups)
    }

    #[test]
    fn every_item_is_found_at_its_own_place() {
        for places in [rows(&[3, 0, 5]), cells(&[3, 0, 9]), rows(&[0]), cells(&[1])] {
            for item in 0..places.count() {
                let place = places.of(item).unwrap();
                assert_eq!(places.at(place.origin()), Some(item));
                assert!(place.bottom() <= places.height());
            }
            assert_eq!(places.of(places.count()), None);
            assert_eq!(places.at(Point::new(9, places.height() + 1)), None);
        }
    }

    #[test]
    fn a_heading_and_the_gap_between_cells_belong_to_nobody() {
        assert_eq!(rows(&[2, 2]).at(Point::new(5, 22)), None);
        assert_eq!(rows(&[2, 2]).at(Point::new(5, 23)), Some(0));
        assert_eq!(rows(&[2, 2]).span_at(70), Some(1));
        assert_eq!(cells(&[6]).at(Point::new(8 + 91, 20)), None);
    }

    #[test]
    fn a_frame_finds_what_it_touches() {
        let places = cells(&[6, 3]);
        let second = places.of(1).unwrap();
        let frame = Rect::from_edges(second.x, second.y, second.right() + 10, 130);
        assert_eq!(places.within(frame).collect::<Vec<_>>(), [1, 2, 5]);
        let all = Rect::new(-50, -50, 5000, 5000);
        assert_eq!(places.within(all).count(), 9);
        assert_eq!(places.within(Rect::new(0, 0, 5, 5)).count(), 0);
    }

    #[test]
    fn arrows_go_through_lines_of_any_length_and_from_group_to_group() {
        // 0 1 2 3 / 4 5 // 6 7 8
        let places = cells(&[6, 0, 3]);
        assert_eq!(places.step(1, 0, 1), Some(5));
        assert_eq!(places.step(3, 0, 1), Some(5));
        assert_eq!(places.step(5, 0, 1), Some(7));
        assert_eq!(places.step(8, 0, -1), Some(5));
        assert_eq!(places.step(7, 0, -1), Some(5));
        assert_eq!(places.step(6, 0, -1), Some(4));
        assert_eq!(places.step(5, 1, 0), Some(6));
        assert_eq!(places.step(8, 1, 0), None);
        assert_eq!(places.step(0, 0, -1), None);
        assert_eq!(rows(&[3, 2]).step(2, 0, 1), Some(3));
    }

    #[test]
    fn a_page_ends_at_the_end() {
        let places = rows(&[10, 10]);
        assert_eq!(places.far(0, 100), 5);
        assert_eq!(places.far(8, 100), 13);
        assert_eq!(places.far(18, 100), 19);
        assert_eq!(places.far(3, -100), 0);
    }

    #[test]
    fn what_shows_of_a_long_list_is_a_few_items() {
        let places = rows(&[100_000]);
        let shows = places.between(&places.spans[0], 1_000_000, 1_000_400);
        assert_eq!(shows, 49_998..50_019);
        assert_eq!(places.between(&places.spans[0], -50, 0), 0..0);
    }

    #[test]
    fn a_narrow_window_still_has_one_column() {
        assert_eq!(Places::across(20, 8, 92, 2), 1);
        assert_eq!(Places::across(16 + 92 * 3 + 4, 8, 92, 2), 3);
        assert_eq!(Places::across(16 + 92 * 3 + 3, 8, 92, 2), 2);
    }
}
