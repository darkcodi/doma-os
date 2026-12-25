//! Stacks: windows that share one place and one frame, each with a tab of its own. Most stacks have a single window.

use std::sync::Arc;

use super::display::Spot;
use super::geometry::{Insets, Rect, Size};
use super::window::WindowId;

/// Counts up from 1 and is never used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackId(pub u64);

/// The sizes of a frame, as the module that draws it reports them. All positions count from the content's top left corner, so a
/// tab above the content has a negative `y`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Frame {
    /// Room around the content. Tabs aren't part of it.
    pub border: Insets,
    /// Where the tab of each window is. Next to the last one there is nothing: clicks go through.
    pub tabs: Vec<(WindowId, Rect)>,
    /// How far outside of what is visible the pointer still catches an edge.
    pub margin: i32,
    /// How far from a corner an edge still counts as the corner.
    pub corner: i32,
    /// The smallest content it can go around.
    pub smallest: Size,
    /// How much of the content belongs to the frame at the bottom right corner, on both sides. It resizes, too.
    pub grip: i32,
}

impl Frame {
    pub fn tab(&self, window: WindowId) -> Option<Rect> {
        self.tabs
            .iter()
            .find(|(id, tab)| *id == window && !tab.is_empty())
            .map(|(_, tab)| *tab)
    }

    /// The room that border and tabs take together. A tab that is wider than the window doesn't count.
    pub fn room(&self) -> Insets {
        self.tabs.iter().fold(self.border, |room, (_, tab)| Insets {
            left: room.left.max(-tab.x),
            top: room.top.max(-tab.y),
            ..room
        })
    }

    /// How far the row of tabs is from the left edge now, and how far it could be around content of this width.
    pub(super) fn slides(&self, width: i32) -> (i32, i32) {
        let tabs = || {
            let tabs = self.tabs.iter().map(|(_, tab)| tab);
            tabs.filter(|tab| !tab.is_empty())
        };
        let Some(left) = tabs().map(|tab| tab.x).min() else {
            return (0, 0);
        };
        let right = tabs().map(|tab| tab.right()).max().unwrap_or(left);
        let edge = -self.border.left;
        let free = width + self.border.right - edge - (right - left);
        ((left - edge).max(0), free.max(0))
    }

    pub(super) fn limited(self) -> Self {
        Frame {
            border: self.border.limited(),
            tabs: self
                .tabs
                .into_iter()
                .map(|(window, tab)| (window, tab.limited()))
                .collect(),
            margin: self.margin.clamp(0, 1000),
            corner: self.corner.clamp(0, 1000),
            smallest: self.smallest.limited(),
            grip: self.grip.clamp(0, 1000),
        }
    }
}

/// One tab, as far as its look depends on the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub window: WindowId,
    pub title: Arc<str>,
    pub attention: bool,
}

/// All that a frame depends on. If none of it changes, the frame looks the same and needn't be laid out again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackInfo {
    pub id: StackId,
    /// From left to right.
    pub tabs: Vec<Tab>,
    pub front: WindowId,
    /// The size of the content.
    pub size: Size,
    /// The window in front is the active one.
    pub active: bool,
    pub zoomed: bool,
    /// There is no frame around a window that fills the display.
    pub fullscreen: bool,
    pub resizable: bool,
    /// How far the tabs are from the left edge of the frame, if it is wide enough for that. Never negative.
    pub slide: i32,
}

/// Zoomed windows go back to the spot of their stack.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Zoom {
    /// The size that showed everything when it was zoomed.
    pub fit: Option<Size>,
    /// Somebody moved it since. As in Haiku, it keeps the size, and zooming again still goes back.
    pub moved: Option<Spot>,
}

#[derive(Debug, Clone)]
pub(super) struct Stack {
    pub id: StackId,
    /// From left to right, never empty.
    pub windows: Vec<WindowId>,
    pub front: WindowId,
    /// For a dialog, its root's workspace counts instead. The same goes for `minimized`.
    pub workspace: u32,
    pub minimized: bool,
    /// Its place when it isn't zoomed.
    pub spot: Spot,
    pub zoom: Option<Zoom>,
    /// Corner or edges that stay where they are while an app is slower than the person who resizes: the right one and the
    /// bottom one.
    pub hold_right: bool,
    pub hold_bottom: bool,
    /// A dialog that nobody has moved stays in the middle of its parent when it grows.
    pub centered: bool,
    /// See [`StackInfo::slide`]. A window that gets narrower pushes its tabs back, and they return when it gets wider again.
    pub slide: i32,
    pub frame: Frame,
}

/// What a stack can be resized to.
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

/// What to draw for one stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    pub stack: StackId,
    /// The window in front. The others are only tabs.
    pub window: WindowId,
    pub content: Rect,
    /// The content and the border around it.
    pub outer: Rect,
    pub tabs: Vec<(WindowId, Rect)>,
    pub active: bool,
    /// Nothing but the window, on this area. What the window leaves free stays black.
    pub fullscreen: Option<Rect>,
}

impl Drawn {
    /// Everything it covers.
    pub fn pieces(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.fullscreen.unwrap_or(self.outer))
            .chain(self.tabs.iter().map(|(_, tab)| *tab))
    }

    /// Only the border and the tabs.
    pub fn frame(&self) -> impl Iterator<Item = Rect> {
        let (outer, content) = (self.outer, self.content);
        let above = content.y - outer.y;
        let below = outer.bottom() - content.bottom();
        [
            Rect::new(outer.x, outer.y, outer.width, above),
            Rect::new(outer.x, content.bottom(), outer.width, below),
            Rect::new(outer.x, content.y, content.x - outer.x, content.height),
            Rect::new(
                content.right(),
                content.y,
                outer.right() - content.right(),
                content.height,
            ),
        ]
        .into_iter()
        .chain(self.tabs.iter().map(|(_, tab)| *tab))
        .filter(|piece| self.fullscreen.is_none() && !piece.is_empty())
    }

    /// The part that has to stay within reach: the tab of the window in front, or the top of the content without one.
    pub(super) fn handle(content: Rect, frame: &Frame, window: WindowId) -> Rect {
        match frame.tab(window) {
            Some(tab) => tab.moved(content.origin()),
            None => Rect::new(
                content.x,
                content.y,
                content.width.max(1),
                content.height.clamp(1, 24),
            ),
        }
    }
}

/// Where a dragged window would go if it were let go now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drop {
    pub onto: StackId,
    /// Between which tabs: before the one that has this number now.
    pub index: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            border: Insets::new(5, 5, 5, 5),
            tabs: vec![
                (WindowId(1), Rect::new(-5, -25, 80, 20)),
                (WindowId(2), Rect::new(75, -25, 60, 20)),
            ],
            ..Frame::default()
        }
    }

    #[test]
    fn a_frame_takes_room_for_its_border_and_its_tabs() {
        assert_eq!(frame().room(), Insets::new(5, 25, 5, 5));
        assert_eq!(frame().tab(WindowId(2)), Some(Rect::new(75, -25, 60, 20)));
        assert_eq!(frame().tab(WindowId(3)), None);
        assert_eq!(Frame::default().room(), Insets::default());
    }

    #[test]
    fn tabs_can_slide_as_far_as_the_frame_is_wide() {
        assert_eq!(frame().slides(200), (0, 70));
        assert_eq!(frame().slides(100), (0, 0));
        let mut frame = frame();
        for (_, tab) in &mut frame.tabs {
            tab.x += 30;
        }
        assert_eq!(frame.slides(200), (30, 70));
        assert_eq!(Frame::default().slides(200), (0, 0));
    }

    #[test]
    fn the_border_goes_around_the_content_without_a_gap() {
        let content = Rect::new(100, 100, 200, 100);
        let drawn = Drawn {
            stack: StackId(1),
            window: WindowId(1),
            content,
            outer: content.grown(frame().border),
            tabs: Vec::new(),
            active: true,
            fullscreen: None,
        };
        let ring: i64 = drawn.frame().map(|piece| piece.overlap(piece)).sum();
        assert_eq!(ring, 210 * 110 - 200 * 100);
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
