//! What is around a window: the frame with the title bar.

use super::geometry::{Insets, Rect, Size};
use super::window::WindowId;

/// The sizes of a frame, as the module that draws it reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frame {
    /// Room around the content. At the top, the title bar is part of it.
    pub border: Insets,
    /// How high the title bar is. It lies directly above the content and is as wide.
    pub title: i32,
    /// How far outside of what is visible the pointer still catches an edge.
    pub margin: i32,
    /// How far from a corner an edge still counts as the corner.
    pub corner: i32,
    /// The smallest content that a person can make.
    pub smallest: Size,
}

impl Frame {
    pub(super) fn limited(self) -> Self {
        let border = self.border.limited();
        Frame {
            border,
            title: self.title.clamp(0, border.top),
            margin: self.margin.clamp(0, 1000),
            corner: self.corner.clamp(0, 1000),
            smallest: self.smallest.limited(),
        }
    }

    /// The title bar above this content. Empty if there is none.
    pub fn title_of(&self, content: Rect) -> Rect {
        if self.title == 0 {
            return Rect::default();
        }
        Rect::new(content.x, content.y - self.title, content.width, self.title)
    }

    /// The part that has to stay within reach: the title bar, or the top of the content without one.
    pub(super) fn handle(&self, content: Rect) -> Rect {
        match self.title_of(content) {
            title if title.is_empty() => Rect::new(
                content.x,
                content.y,
                content.width.max(1),
                content.height.clamp(1, 24),
            ),
            title => title,
        }
    }
}

/// The frames there are. A window that fills the display has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frames {
    pub normal: Frame,
    /// Around a maximized window, which needs no edges.
    pub maximized: Frame,
}

/// What a window can be resized to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    pub min: Size,
    pub max: Size,
}

impl Limits {
    /// Where the two contradict each other, the smallest size wins.
    pub fn clamp(&self, size: Size) -> Size {
        size.min(self.max).max(self.min)
    }

    pub fn fixed(&self) -> bool {
        self.max.width <= self.min.width && self.max.height <= self.min.height
    }
}

/// What to draw for one window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    pub window: WindowId,
    pub content: Rect,
    /// The content and the frame around it.
    pub outer: Rect,
    /// The title bar. Empty if there is none.
    pub title: Rect,
    pub active: bool,
    /// Nothing but the window, on this area. What the window leaves free stays black.
    pub fullscreen: Option<Rect>,
}

impl Drawn {
    /// Everything it covers.
    pub fn whole(&self) -> Rect {
        self.fullscreen.unwrap_or(self.outer)
    }

    /// Only the frame.
    pub fn frame(&self) -> impl Iterator<Item = Rect> {
        let whole = self.fullscreen.is_none();
        pieces(self.outer, self.content).filter(move |_| whole)
    }
}

/// What lies between two rectangles, one inside of the other.
pub(super) fn pieces(outer: Rect, inner: Rect) -> impl Iterator<Item = Rect> {
    let above = inner.y - outer.y;
    let below = outer.bottom() - inner.bottom();
    let after = outer.right() - inner.right();
    [
        Rect::new(outer.x, outer.y, outer.width, above),
        Rect::new(outer.x, inner.bottom(), outer.width, below),
        Rect::new(outer.x, inner.y, inner.x - outer.x, inner.height),
        Rect::new(inner.right(), inner.y, after, inner.height),
    ]
    .into_iter()
    .filter(|piece| !piece.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_bar_is_part_of_the_border() {
        let frame = Frame {
            border: Insets::new(4, 23, 4, 4),
            title: 19,
            ..Frame::default()
        };
        let content = Rect::new(100, 100, 200, 100);
        assert_eq!(frame.title_of(content), Rect::new(100, 81, 200, 19));
        assert_eq!(frame.handle(content), Rect::new(100, 81, 200, 19));
        let bare = Frame::default();
        assert!(bare.title_of(content).is_empty());
        assert_eq!(bare.handle(content), Rect::new(100, 100, 200, 24));
        let wrong = Frame { title: 50, ..frame };
        assert_eq!(wrong.limited().title, 23, "never more than there is room");
    }

    #[test]
    fn the_frame_goes_around_the_content_without_a_gap() {
        let content = Rect::new(100, 100, 200, 100);
        let drawn = Drawn {
            window: WindowId(1),
            content,
            outer: content.grown(Insets::new(4, 23, 4, 4)),
            title: Rect::default(),
            active: true,
            fullscreen: None,
        };
        let ring: i64 = drawn.frame().map(|piece| piece.overlap(piece)).sum();
        assert_eq!(ring, 208 * 127 - 200 * 100);
        assert!(drawn.frame().all(|piece| piece.common(content).is_none()));
    }

    #[test]
    fn the_smallest_size_wins_over_the_largest() {
        let limits = Limits {
            min: Size::new(300, 100),
            max: Size::new(200, 400),
        };
        assert_eq!(limits.clamp(Size::new(1, 1000)), Size::new(300, 400));
        assert!(!limits.fixed());
    }
}
