//! Places and sizes, in whole logical pixels.

/// Nothing is farther from the corner of the desktop than this. A client can ask for any number, and sums must not overflow.
pub const FAR: i32 = 1 << 20;

/// No window is larger than this, on either side.
pub const LARGEST: i32 = 1 << 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Point { x, y }
    }

    /// The pixel that a pointer at these coordinates is on.
    pub fn floor(x: f64, y: f64) -> Self {
        // A cast stops at the ends of i32 and makes 0 of a value that isn't a number.
        Point::new(x.floor() as i32, y.floor() as i32).limited()
    }

    pub fn plus(self, other: Point) -> Self {
        Point::new(self.x + other.x, self.y + other.y)
    }

    pub fn minus(self, other: Point) -> Self {
        Point::new(self.x - other.x, self.y - other.y)
    }

    pub(super) fn limited(self) -> Self {
        Point::new(self.x.clamp(-FAR, FAR), self.y.clamp(-FAR, FAR))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub const fn new(width: i32, height: i32) -> Self {
        Size { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    /// The larger one of each side.
    pub fn max(self, other: Size) -> Self {
        Size::new(self.width.max(other.width), self.height.max(other.height))
    }

    /// The smaller one of each side.
    pub fn min(self, other: Size) -> Self {
        Size::new(self.width.min(other.width), self.height.min(other.height))
    }

    pub(super) fn limited(self) -> Self {
        Size::new(self.width.clamp(0, LARGEST), self.height.clamp(0, LARGEST))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn at(origin: Point, size: Size) -> Self {
        Rect::new(origin.x, origin.y, size.width, size.height)
    }

    pub fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }

    /// The first column that isn't inside any more.
    pub fn right(self) -> i32 {
        self.x + self.width
    }

    /// The first row that isn't inside any more.
    pub fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub fn is_empty(self) -> bool {
        self.size().is_empty()
    }

    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    /// All of `other` is inside.
    pub fn covers(self, other: Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// The smallest one that has both inside.
    pub fn around(self, other: Rect) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = self.right().max(other.right());
        Rect::new(
            x,
            y,
            right - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub fn moved(self, by: Point) -> Self {
        Rect::new(self.x + by.x, self.y + by.y, self.width, self.height)
    }

    /// What both have in common, unless that is nothing.
    pub fn common(self, other: Rect) -> Option<Rect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let both = Rect::new(
            x,
            y,
            self.right().min(other.right()) - x,
            self.bottom().min(other.bottom()) - y,
        );
        (!both.is_empty()).then_some(both)
    }

    /// How many pixels both have in common.
    pub fn overlap(self, other: Rect) -> i64 {
        self.common(other)
            .map_or(0, |both| i64::from(both.width) * i64::from(both.height))
    }

    pub fn grown(self, by: Insets) -> Self {
        Rect::new(
            self.x - by.left,
            self.y - by.top,
            self.width + by.left + by.right,
            self.height + by.top + by.bottom,
        )
    }

    /// What is left inside. At least one pixel, however little room there is.
    pub fn shrunk(self, by: Insets) -> Self {
        Rect::new(
            self.x + by.left,
            self.y + by.top,
            (self.width - by.left - by.right).max(1),
            (self.height - by.top - by.bottom).max(1),
        )
    }

    pub(super) fn limited(self) -> Self {
        Rect::at(self.origin().limited(), self.size().limited())
    }
}

/// Room along the four sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Insets {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Insets {
            left,
            top,
            right,
            bottom,
        }
    }

    pub(super) fn limited(self) -> Self {
        let side = |side: i32| side.clamp(0, LARGEST);
        Insets::new(
            side(self.left),
            side(self.top),
            side(self.right),
            side(self.bottom),
        )
    }
}

/// The sides of a window that a drag takes along. Two of them make a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Edges {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Edges {
    pub fn any(self) -> bool {
        self.left || self.top || self.right || self.bottom
    }

    /// Opposite sides can't move together: the right and the bottom one win.
    pub(super) fn sensible(self) -> Self {
        Edges {
            left: self.left && !self.right,
            top: self.top && !self.bottom,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_is_on_the_pixel_it_is_over() {
        assert_eq!(Point::floor(10.9, -0.1), Point::new(10, -1));
        assert_eq!(Point::floor(f64::NAN, f64::INFINITY), Point::new(0, FAR));
    }

    #[test]
    fn rectangles_that_only_touch_have_nothing_in_common() {
        let left = Rect::new(0, 0, 10, 10);
        assert_eq!(left.common(Rect::new(10, 0, 10, 10)), None);
        assert_eq!(
            left.common(Rect::new(9, 4, 10, 10)),
            Some(Rect::new(9, 4, 1, 6))
        );
        assert_eq!(left.overlap(Rect::new(9, 4, 10, 10)), 6);
    }

    #[test]
    fn growing_and_shrinking_are_opposites() {
        let rect = Rect::new(5, 5, 100, 50);
        let by = Insets::new(1, 20, 3, 4);
        assert_eq!(rect.grown(by), Rect::new(4, -15, 104, 74));
        assert_eq!(rect.grown(by).shrunk(by), rect);
        assert_eq!(
            Rect::new(0, 0, 3, 3).shrunk(by).size(),
            Size::new(1, 1),
            "never empty"
        );
    }

    #[test]
    fn opposite_edges_never_move_together() {
        let all = Edges {
            left: true,
            top: true,
            right: true,
            bottom: true,
        };
        assert_eq!(
            all.sensible(),
            Edges {
                right: true,
                bottom: true,
                ..Edges::default()
            }
        );
    }
}
