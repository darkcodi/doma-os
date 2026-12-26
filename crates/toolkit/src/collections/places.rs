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
    /// For each group, what was put somewhere by hand. Empty if nothing was.
    put: Vec<Put>,
}

/// The items of one group that were put somewhere by hand. The others fill the places of the grid that are left.
#[derive(Debug, Clone, PartialEq, Default)]
struct Put {
    /// Their numbers within the group, in order.
    items: Vec<usize>,
    /// Where each of them is.
    places: Vec<Rect>,
    /// The numbers of the grid's places that they cover, in order.
    covered: Vec<usize>,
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
    /// One below the other, and at the top of the next column when this many are.
    Columns { cell: Size, left: i32, down: usize },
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
/// Nobody puts anything further away. A damaged file may say so.
const FAR: i32 = 1 << 20;

impl Places {
    #[cfg(test)]
    pub fn new(shape: Shape, groups: &[Around]) -> Places {
        Places::with(shape, groups, 0, Vec::new())
    }

    /// With cells that were put somewhere by hand. Their places are counted from the corner of their group, which is
    /// this far above its first cell.
    pub fn with(
        shape: Shape,
        groups: &[Around],
        edge: i32,
        mut put: Vec<(usize, Point)>,
    ) -> Places {
        put.sort_by_key(|(item, _)| *item);
        put.dedup_by_key(|(item, _)| *item);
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
            Shape::Columns { cell, left, down } => Shape::Columns {
                cell: Size::new(cell.width.max(1), cell.height.max(1)),
                left,
                down: down.max(1),
            },
        };
        let mut places = Places {
            shape,
            spans: Vec::with_capacity(groups.len()),
            put: Vec::new(),
        };
        let (mut first, mut top) = (0, 0);
        let mut rest = put.as_slice();
        for group in groups {
            let inside = top + group.above;
            let (own, others) =
                rest.split_at(rest.partition_point(|(item, _)| *item < first + group.count));
            rest = others;
            let put = places.put_at(inside, edge, first, own);
            // As many places of the grid as it takes until all the others have one.
            let used = match group.count - put.items.len() {
                0 => 0,
                left => nth_beside(&put.covered, left - 1) + 1,
            };
            let lines = places.lines(used) as i32;
            let items = match shape {
                Shape::Rows { height } => lines * height,
                Shape::Cells { cell, gap, .. } => {
                    (lines * (cell.height + gap.height) - gap.height).max(0)
                }
                Shape::Columns { cell, down, .. } => used.min(down) as i32 * cell.height,
            };
            let lowest = put.places.iter().map(|place| place.bottom() - inside);
            let bottom = inside + lowest.fold(items, i32::max) + group.below;
            if !own.is_empty() {
                places.put.resize_with(places.spans.len(), Put::default);
                places.put.push(put);
            }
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

    /// Works out what cells that were put somewhere by hand cover.
    fn put_at(&self, inside: i32, edge: i32, first: usize, own: &[(usize, Point)]) -> Put {
        let Shape::Cells {
            cell,
            gap,
            left,
            across,
        } = self.shape
        else {
            return Put::default();
        };
        let mut put = Put::default();
        for (item, at) in own {
            let corner = inside - edge;
            let place = Rect::new(
                at.x.clamp(0, FAR),
                corner + at.y.clamp(0, FAR),
                cell.width,
                cell.height,
            );
            put.items.push(item - first);
            put.places.push(place);
            let pitch = Size::new(cell.width + gap.width, cell.height + gap.height);
            let columns = (place.x - left).div_euclid(pitch.width).max(0)
                ..=((place.right() - 1 - left).div_euclid(pitch.width)).min(across as i32 - 1);
            let lines = (place.y - inside).div_euclid(pitch.height).max(0)
                ..=(place.bottom() - 1 - inside).div_euclid(pitch.height);
            for number in lines.flat_map(|line| {
                let line = line as usize * across;
                columns.clone().map(move |column| line + column as usize)
            }) {
                // Half covered is covered, but a little at the edge is nobody's problem.
                let both = self.cell(inside, number).intersect(place);
                if both.width > cell.width / 4 && both.height > cell.height / 4 {
                    put.covered.push(number);
                }
            }
        }
        put.covered.sort_unstable();
        put.covered.dedup();
        put
    }

    /// A place of the grid by its number, in a group whose first one is at this height.
    fn cell(&self, inside: i32, number: usize) -> Rect {
        match self.shape {
            Shape::Rows { height } => Rect::new(0, inside + number as i32 * height, WIDE, height),
            Shape::Cells {
                cell,
                gap,
                left,
                across,
            } => Rect::new(
                left + (number % across) as i32 * (cell.width + gap.width),
                inside + (number / across) as i32 * (cell.height + gap.height),
                cell.width,
                cell.height,
            ),
            Shape::Columns { cell, left, down } => Rect::new(
                left + (number / down) as i32 * cell.width,
                inside + (number % down) as i32 * cell.height,
                cell.width,
                cell.height,
            ),
        }
    }

    fn put(&self, group: usize) -> Option<&Put> {
        self.put.get(group).filter(|put| !put.items.is_empty())
    }

    /// How far right anything goes that was put somewhere by hand, or what goes on in columns.
    pub fn width(&self) -> i32 {
        if let Shape::Columns { cell, left, down } = self.shape {
            return left + self.count().div_ceil(down) as i32 * cell.width;
        }
        let all = self.put.iter().flat_map(|put| &put.places);
        all.map(|place| place.right()).max().unwrap_or(0)
    }

    /// How many cells fit side by side.
    pub fn across(width: i32, left: i32, cell: i32, gap: i32) -> usize {
        ((width - left + gap) / (cell + gap).max(1)).max(1) as usize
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
            Shape::Rows { .. } | Shape::Columns { .. } => 1,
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
            Shape::Columns { cell, .. } => cell.height,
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
        let group = self.span_of(item)?;
        let span = &self.spans[group];
        let within = item - span.first;
        let Some(put) = self.put(group) else {
            return Some(self.cell(span.inside, within));
        };
        Some(match put.items.binary_search(&within) {
            Ok(own) => put.places[own],
            Err(before) => self.cell(span.inside, nth_beside(&put.covered, within - before)),
        })
    }

    /// The item at a place. Of several, the one in front.
    pub fn at(&self, at: Point) -> Option<usize> {
        let group = self.span_at(at.y)?;
        let span = &self.spans[group];
        let own = self.put(group).and_then(|put| {
            let own = put.places.iter().rposition(|place| place.contains(at))?;
            Some(span.first + put.items[own])
        });
        self.in_grid(group, at).max(own)
    }

    fn in_grid(&self, group: usize, at: Point) -> Option<usize> {
        let span = &self.spans[group];
        let line = at.y.checked_sub(span.inside).filter(|y| *y >= 0)? / self.pitch();
        if let Shape::Columns { cell, left, down } = self.shape {
            let column = at.x.checked_sub(left).filter(|x| *x >= 0)? / cell.width;
            let within = column as usize * down + line as usize;
            return (line < down as i32 && within < span.count).then_some(span.first + within);
        }
        let column = match self.shape {
            Shape::Rows { .. } | Shape::Columns { .. } => 0,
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
        let mut within = line as usize * self.side_by_side() + column;
        if let Some(put) = self.put(group) {
            let before = put.covered.binary_search(&within).err()?;
            let left = span.count - put.items.len();
            let nth = Some(within - before).filter(|nth| *nth < left)?;
            within = nth_beside(&put.items, nth);
        }
        let item = (within < span.count).then_some(span.first + within)?;
        self.of(item).filter(|place| place.contains(at))?;
        Some(item)
    }

    /// The items of a group whose lines are between these heights. With columns, those whose columns are between these
    /// places from left to right.
    pub fn between(&self, span: &Span, from: i32, to: i32) -> Range<usize> {
        if let Shape::Columns { cell, left, down } = self.shape {
            let column = |x: i32| (x - left).div_euclid(cell.width).max(0) as usize;
            let (first, last) = (column(from) * down, (column(to - 1) + 1) * down);
            let first = first.min(span.count);
            return span.first + first..span.first + last.clamp(first, span.count);
        }
        let (pitch, side) = (self.pitch(), self.side_by_side());
        let lines = self.lines(span.count) as i32;
        let first = ((from - span.inside).div_euclid(pitch)).clamp(0, lines) as usize;
        let last = ((to - span.inside + pitch - 1).div_euclid(pitch)).clamp(0, lines) as usize;
        let end = |line: usize| span.first + (line * side).min(span.count);
        end(first)..end(last.max(first))
    }

    /// The items of a group that are at least partly between these heights, in order.
    pub fn seen(&self, group: usize, from: i32, to: i32) -> Vec<usize> {
        let span = &self.spans[group];
        let Some(put) = self.put(group) else {
            return self.between(span, from, to).collect();
        };
        let (pitch, side) = (self.pitch(), self.side_by_side());
        let left = span.count - put.items.len();
        // How many of those in the grid come before a line.
        let before = |line: i32| {
            let number = line.max(0) as usize * side;
            (number - put.covered.partition_point(|own| *own < number)).min(left)
        };
        let first = before((from - span.inside).div_euclid(pitch));
        let last = before((to - span.inside + pitch - 1).div_euclid(pitch));
        let own = put.items.iter().zip(&put.places);
        let own = own.filter(|(_, place)| place.y < to && place.bottom() > from);
        let mut all: Vec<usize> = (first..last)
            .map(|nth| nth_beside(&put.items, nth))
            .chain(own.map(|(item, _)| *item))
            .map(|within| span.first + within)
            .collect();
        all.sort_unstable();
        all
    }

    /// Every item that a frame touches, from the first one.
    pub fn within(&self, frame: Rect) -> impl Iterator<Item = usize> + '_ {
        let (from, to) = match self.shape {
            Shape::Columns { .. } => (frame.x, frame.right()),
            _ => (frame.y, frame.bottom()),
        };
        (0..self.spans.len())
            .flat_map(move |group| self.seen(group, from, to))
            .filter(move |item| self.of(*item).is_some_and(|place| place.intersects(frame)))
    }

    /// The next item in this direction: `across` to the right, `down` below. `None` at the end.
    pub fn step(&self, from: usize, across: i32, down: i32) -> Option<usize> {
        if !self.put.is_empty() {
            return self.nearest(from, across, down);
        }
        let count = self.count();
        if let Shape::Columns { down: long, .. } = self.shape {
            let next = from as i64 + i64::from(down) + i64::from(across) * long as i64;
            // The last column may be shorter.
            let last = (from / long + 1 < count.div_ceil(long)).then_some(count - 1);
            return match usize::try_from(next) {
                Ok(next) if next < count => Some(next),
                Ok(_) if across > 0 => last,
                _ => None,
            };
        }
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

    /// The next item in this direction where some are anywhere: straight ahead comes before nearer but to the side.
    fn nearest(&self, from: usize, across: i32, down: i32) -> Option<usize> {
        let place = self.of(from)?;
        let middle = |place: Rect| (place.x + place.width / 2, place.y + place.height / 2);
        let here = middle(place);
        let rate = |item: usize| {
            let there = middle(self.of(item)?);
            let (x, y) = (there.0 - here.0, there.1 - here.1);
            let (ahead, aside) = if across != 0 {
                (x * across, y.abs())
            } else {
                (y * down, x.abs())
            };
            (item != from && ahead > 0 && aside <= ahead * 2 + place.height)
                .then_some((ahead + aside * 3, item))
        };
        // Whatever is further away than this is rated higher, so most of the time a few lines around it are enough.
        let mut reach = self.pitch() * 4;
        loop {
            let around = Rect::from_edges(-WIDE, here.1 - reach, WIDE, here.1 + reach);
            let best = self.within(around).filter_map(rate).min();
            let all = reach >= self.height();
            if all || best.is_some_and(|(rating, _)| rating <= reach) {
                return best.map(|(_, item)| item);
            }
            reach *= 4;
        }
    }

    /// The item about this many pixels below, or above.
    pub fn far(&self, from: usize, by: i32) -> usize {
        if !self.put.is_empty() {
            let height = |item: usize| self.of(item).map_or(0, |place| place.y);
            let mut at = from;
            while let Some(next) = self.step(at, 0, by.signum()) {
                if at != from && (height(next) - height(from)).abs() > by.abs() {
                    break;
                }
                at = next;
            }
            return at;
        }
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

/// The number that has this many smaller ones which aren't in the list. The list is in order.
fn nth_beside(list: &[usize], nth: usize) -> usize {
    let (mut low, mut high) = (0, list.len());
    while low < high {
        let middle = low + (high - low) / 2;
        if list[middle] - middle <= nth {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    nth + low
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
        assert_eq!(Places::across(8 + 92 * 3 + 4, 8, 92, 2), 3);
        assert_eq!(Places::across(8 + 92 * 3 + 3, 8, 92, 2), 2);
    }

    /// The groups of [`cells`], with some that were put somewhere.
    fn put(counts: &[usize], put: &[(usize, (i32, i32))]) -> Places {
        let plain = cells(counts);
        let groups: Vec<Around> = counts
            .iter()
            .map(|count| Around {
                count: *count,
                above: 10,
                below: 10,
            })
            .collect();
        let put = put.iter().map(|(item, (x, y))| (*item, Point::new(*x, *y)));
        Places::with(plain.shape, &groups, 10, put.collect())
    }

    fn corners(places: &Places) -> Vec<(i32, i32)> {
        let all = (0..places.count()).map(|item| places.of(item).unwrap());
        all.map(|place| (place.x, place.y)).collect()
    }

    #[test]
    fn the_others_fill_the_places_that_are_left() {
        // The fourth was put where the first would go, and covers no more than a bit of the second place.
        let places = put(&[4], &[(3, (10, 12))]);
        assert_eq!(
            corners(&places),
            [(100, 10), (192, 10), (284, 10), (10, 12)]
        );
        // Between four places, all of them are covered.
        let places = put(&[3], &[(0, (54, 42))]);
        assert_eq!(corners(&places), [(54, 42), (192, 10), (284, 10)]);
        // Far below makes the content longer, and only the group that it belongs to.
        let places = put(&[2, 2], &[(1, (0, 900))]);
        assert_eq!(places.spans[0].bottom, 900 + 60 + 10);
        assert_eq!(corners(&places)[2], (8, 970 + 10));
        // Whoever is put somewhere twice or isn't there changes nothing.
        assert_eq!(put(&[2], &[(7, (0, 0))]), cells(&[2]));
    }

    #[test]
    fn a_damaged_place_is_still_a_place() {
        let places = put(&[3], &[(0, (i32::MIN, i32::MAX)), (1, (i32::MAX, 5))]);
        assert_eq!(corners(&places), [(0, FAR), (FAR, 5), (8, 10)]);
        assert_eq!(places.width(), FAR + 90);
        assert_eq!(places.step(2, 0, 1), Some(0));
        assert_eq!(places.step(0, 0, -1), Some(2));
    }

    #[test]
    fn what_was_put_somewhere_is_found_like_the_rest() {
        let mut chance = 7_u32;
        let mut next = |below: i32| {
            chance = chance.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((chance >> 16) as i32) % below
        };
        for _ in 0..200 {
            let counts = [next(30) as usize, next(30) as usize];
            let own: Vec<_> = (0..next(12))
                .map(|_| (next(60) as usize, (next(500), next(700))))
                .collect();
            let places = put(&counts, &own);
            let all: Vec<Rect> = (0..places.count())
                .map(|item| places.of(item).unwrap())
                .collect();
            for (item, place) in all.iter().enumerate() {
                let span = &places.spans[places.span_of(item).unwrap()];
                assert!(place.y >= span.top && place.bottom() <= span.bottom);
                // The last one that contains a place is in front.
                let at = Point::new(place.x + next(90), place.y + next(60));
                let front = all.iter().rposition(|place| place.contains(at));
                assert_eq!(places.at(at), front, "{own:?}");
            }
            let frame = Rect::new(next(400), next(700), 1 + next(300), 1 + next(300));
            let touched = all.iter().enumerate();
            let touched = touched.filter(|(_, place)| place.intersects(frame));
            assert_eq!(
                places.within(frame).collect::<Vec<_>>(),
                touched.map(|(item, _)| item).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn arrows_lead_to_the_neighbour_wherever_it_is() {
        // The first is at the right of the third line, below nothing but the third place.
        let places = put(&[6], &[(0, (192, 138))]);
        assert_eq!(corners(&places)[0], (192, 138));
        assert_eq!(places.step(1, 1, 0), Some(2));
        assert_eq!(places.step(3, 0, 1), Some(0));
        assert_eq!(places.step(0, 0, -1), Some(3));
        assert_eq!(places.step(1, -1, 0), None);
        assert_eq!(places.far(3, 1000), 0);
        assert_eq!(places.far(0, -1000), 3);
    }

    #[test]
    fn a_few_that_were_moved_cost_nothing_in_a_large_folder() {
        let places = put(&[100_000], &[(5, (300, 40)), (99_999, (700, 1_000_000))]);
        assert!(places.seen(0, 1_000, 1_400).len() <= 32);
        assert_eq!(places.step(50_000, 0, 1), Some(50_004));
        assert!(places.seen(0, 1_000_000, 1_000_050).contains(&99_999));
    }
}
