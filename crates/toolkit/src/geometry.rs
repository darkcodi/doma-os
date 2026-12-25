//! Places and sizes. Everything after layout is in whole pixels of the picture, so that lines stay sharp at every scale.

/// A place in whole pixels of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Point {
        Point { x, y }
    }

    pub fn offset(self, dx: i32, dy: i32) -> Point {
        Point::new(self.x + dx, self.y + dy)
    }
}

/// A width and a height in whole pixels of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub const ZERO: Size = Size::new(0, 0);

    pub const fn new(width: i32, height: i32) -> Size {
        Size { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

/// A rectangle in whole pixels of the picture. Right and bottom edge are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect::new(0, 0, 0, 0);

    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_size(size: Size) -> Rect {
        Rect::new(0, 0, size.width, size.height)
    }

    /// From the edges. Empty if they are the wrong way round.
    pub fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    pub fn right(self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            i64::from(self.width) * i64::from(self.height)
        }
    }

    pub fn contains(self, at: Point) -> bool {
        at.x >= self.x && at.x < self.right() && at.y >= self.y && at.y < self.bottom()
    }

    /// The part both have in common.
    pub fn intersect(self, other: Rect) -> Rect {
        Rect::from_edges(
            self.x.max(other.x),
            self.y.max(other.y),
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        )
    }

    pub fn intersects(self, other: Rect) -> bool {
        !self.intersect(other).is_empty()
    }

    pub fn contains_rect(self, other: Rect) -> bool {
        other.is_empty() || self.intersect(other) == other
    }

    /// The smallest rectangle around both. An empty one doesn't count.
    pub fn union(self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Rect::from_edges(
            self.x.min(other.x),
            self.y.min(other.y),
            self.right().max(other.right()),
            self.bottom().max(other.bottom()),
        )
    }

    pub fn translate(self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    /// Smaller by this much on each side, or larger if negative.
    pub fn inset(self, by: i32) -> Rect {
        self.inset_by(by, by, by, by)
    }

    pub fn inset_by(self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect::from_edges(
            self.x + left,
            self.y + top,
            self.right() - right,
            self.bottom() - bottom,
        )
    }

    /// A box of this size in the middle. With an odd pixel left, it is nearer to the right and to the top.
    pub fn centered(self, size: Size) -> Rect {
        Rect::new(
            self.x + (self.width - size.width + 1).div_euclid(2),
            self.y + (self.height - size.height).div_euclid(2),
            size.width,
            size.height,
        )
    }
}

/// The parts of a picture that have to be drawn again: a few rectangles that don't overlap much.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Region {
    rects: Vec<Rect>,
}

impl Region {
    /// More than this many rectangles cost more than they save.
    const MOST: usize = 16;

    pub fn new() -> Region {
        Region::default()
    }

    pub fn of(rect: Rect) -> Region {
        let mut region = Region::new();
        region.add(rect);
        region
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn bounds(&self) -> Rect {
        self.rects
            .iter()
            .fold(Rect::EMPTY, |all, rect| all.union(*rect))
    }

    /// The number of pixels, counting none twice.
    pub fn area(&self) -> i64 {
        self.rects.iter().map(|rect| rect.area()).sum()
    }

    /// Adds a rectangle. The rectangles never overlap afterwards, so no pixel is drawn twice.
    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty() || self.rects.iter().any(|old| old.contains_rect(rect)) {
            return;
        }
        let mut rect = rect;
        // Joining with one can make the result touch another, so start over until nothing changes.
        while let Some(at) = self.rects.iter().position(|old| {
            let joined = old.union(rect);
            old.intersects(rect) || joined.area() * 10 <= (old.area() + rect.area()) * 13
        }) {
            rect = rect.union(self.rects.swap_remove(at));
        }
        self.rects.push(rect);
        if self.rects.len() > Region::MOST {
            let all = self.bounds();
            self.rects.clear();
            self.rects.push(all);
        }
    }

    pub fn add_all(&mut self, other: &Region) {
        for rect in &other.rects {
            self.add(*rect);
        }
    }

    pub fn clipped(&self, to: Rect) -> Region {
        let mut region = Region::new();
        for rect in &self.rects {
            region.add(rect.intersect(to));
        }
        region
    }

    pub fn intersects(&self, rect: Rect) -> bool {
        self.rects.iter().any(|own| own.intersects(rect))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_that_touch_nothing_stay_apart() {
        let mut region = Region::new();
        region.add(Rect::new(0, 0, 10, 10));
        region.add(Rect::new(500, 500, 10, 10));
        assert_eq!(region.rects().len(), 2);
        assert_eq!(region.area(), 200);
    }

    #[test]
    fn overlapping_rectangles_are_joined_and_no_pixel_counts_twice() {
        let mut region = Region::new();
        region.add(Rect::new(0, 0, 10, 10));
        region.add(Rect::new(5, 0, 10, 10));
        assert_eq!(region.rects(), &[Rect::new(0, 0, 15, 10)]);
        region.add(Rect::new(2, 2, 3, 3));
        assert_eq!(region.rects().len(), 1);
    }

    #[test]
    fn many_rectangles_become_one() {
        let mut region = Region::new();
        for at in 0..40 {
            region.add(Rect::new(at * 100, at * 100, 5, 5));
        }
        assert!(region.rects().len() <= Region::MOST);
        for at in 0..40 {
            assert!(region.intersects(Rect::new(at * 100, at * 100, 5, 5)));
        }
    }

    #[test]
    fn an_empty_rectangle_changes_nothing() {
        let mut region = Region::of(Rect::new(3, 3, 0, 10));
        assert!(region.is_empty());
        region.add(Rect::from_edges(10, 10, 5, 5));
        assert!(region.is_empty());
    }
}
