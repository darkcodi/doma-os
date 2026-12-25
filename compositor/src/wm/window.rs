//! One window: what the app says about it, and what everybody else needs to know.

use std::fmt;
use std::sync::Arc;

use super::geometry::{Point, Rect, Size};
use super::stack::StackId;

/// Counts up from 1 and is never used again, not even after the desktop was replaced in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u64);

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What the app says about sizes, all of them for the content. A side of 0 means that it said nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hints {
    pub min: Size,
    pub max: Size,
    /// While a person resizes, the size is `base` and a multiple of `step`, such as whole lines and columns in a terminal.
    /// Without a base, `min` is used.
    pub base: Size,
    pub step: Size,
    /// The size that shows everything there is, such as all icons of a folder. This is what zooming goes to. Without it,
    /// zooming fills the display.
    pub fit: Option<Size>,
}

impl Hints {
    pub(super) fn sensible(self) -> Self {
        let min = self.min.limited();
        let max = self.max.limited();
        let side = |max: i32, min: i32| if max == 0 { 0 } else { max.max(min) };
        Hints {
            min,
            max: Size::new(side(max.width, min.width), side(max.height, min.height)),
            base: self.base.limited(),
            step: self.step.limited(),
            fit: self.fit.map(Size::limited).filter(|fit| !fit.is_empty()),
        }
    }

    /// The nearest size that isn't larger and has whole steps.
    pub(super) fn stepped(&self, size: Size) -> Size {
        let side = |side: i32, step: i32, base: i32, min: i32| {
            let base = if base > 0 { base } else { min };
            if step > 1 && side > base {
                side - (side - base) % step
            } else {
                side
            }
        };
        Size::new(
            side(size.width, self.step.width, self.base.width, self.min.width),
            side(
                size.height,
                self.step.height,
                self.base.height,
                self.min.height,
            ),
        )
    }
}

/// A window that is about to open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewWindow {
    /// `files`, or the app ID of a third-party app.
    pub app: String,
    /// What it shows, such as the path of a folder. App and key together find its place again.
    pub key: Option<String>,
    /// The number that the app proxy gave it. It stays the same on every compositor of this session.
    pub number: Option<u32>,
    pub title: String,
    pub pid: Option<u32>,
    /// It is a dialog of this window.
    pub parent: Option<WindowId>,
    /// Its parent can't be used until it is closed.
    pub modal: bool,
    pub hints: Hints,
    /// The size of its first picture. Empty while that isn't known yet.
    pub size: Size,
    /// Where to open it, for a window that hasn't a place yet. Otherwise it opens on the display with the active window.
    pub display: Option<String>,
    /// Open it next to this window, whatever place it had before.
    pub beside: Option<WindowId>,
    /// Open it behind the active window, and only mark it. For apps that nobody asked to show something.
    pub quiet: bool,
    pub zoomed: bool,
    pub fullscreen: bool,
}

/// What the app should be told. The compositor sends it as a configure event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ask {
    /// For the content. `None`: the app chooses.
    pub size: Option<Size>,
    /// The most there is room for on its display, for apps that choose.
    pub bounds: Size,
    pub active: bool,
    /// It fills the space for windows, and should draw no corners or shadows.
    pub zoomed: bool,
    pub fullscreen: bool,
    /// A person is resizing it right now.
    pub resizing: bool,
    /// Nobody can see it, so it can stop drawing.
    pub hidden: bool,
}

/// Everything about a window that the Deskbar, Search, tests and agents can see.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub id: WindowId,
    pub app: Arc<str>,
    pub key: Option<Arc<str>>,
    pub title: Arc<str>,
    pub pid: Option<u32>,
    pub parent: Option<WindowId>,
    pub modal: bool,
    pub stack: StackId,
    /// Other windows share its frame.
    pub stacked: bool,
    /// Counts from 0.
    pub workspace: u32,
    /// Without tab and frame. For a window that can't be seen, this is where it would be.
    pub content: Rect,
    /// Its tab on the screen. Empty as long as the frame has none.
    pub tab: Rect,
    pub active: bool,
    /// On the current workspace, in front in its stack and not minimized. Others may still cover it.
    pub visible: bool,
    /// Only the Deskbar shows it.
    pub minimized: bool,
    pub zoomed: bool,
    pub fullscreen: bool,
    /// It wants to be looked at, and hasn't been yet.
    pub attention: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Window {
    pub id: WindowId,
    pub app: Arc<str>,
    pub key: Option<Arc<str>>,
    pub number: Option<u32>,
    pub title: Arc<str>,
    pub pid: Option<u32>,
    pub parent: Option<WindowId>,
    pub modal: bool,
    pub hints: Hints,
    /// What the app draws. It may take a while to follow what it was asked for.
    pub size: Size,
    /// It was asked for another size and hasn't answered.
    pub unanswered: bool,
    /// What it has been told last.
    pub told: Ask,
    pub fullscreen: Option<Fullscreen>,
    pub attention: bool,
    /// False after a restart, until the app has connected again. Such a window keeps its place in every list, but nobody sees
    /// it and nothing can be done with it.
    pub here: bool,
    pub stack: StackId,
    /// The window with the highest number was active last.
    pub used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fullscreen {
    /// The app asked for this one. Otherwise it is the one the window is on.
    pub display: Option<String>,
}

/// A spot on the screen and what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub window: WindowId,
    pub part: Part,
    /// The corner of the content of the window in front. Positions in the window count from here.
    pub content: Point,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The app decides whether this belongs to it, because a window can have holes. If not, the next hit counts.
    Content,
    /// The tab of `Hit::window`, which isn't always the one in front.
    Tab,
    /// The frame, and the edges it stands for.
    Border(super::geometry::Edges),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_from_an_app_are_made_sensible() {
        let hints = Hints {
            min: Size::new(200, -5),
            max: Size::new(100, i32::MAX),
            fit: Some(Size::new(0, 10)),
            ..Hints::default()
        }
        .sensible();
        assert_eq!(hints.min, Size::new(200, 0));
        assert_eq!(hints.max.width, 200, "never less than the smallest");
        assert!(hints.max.height < i32::MAX);
        assert_eq!(hints.fit, None);
        assert_eq!(Hints::default().sensible(), Hints::default());
    }

    #[test]
    fn a_terminal_grows_in_whole_lines() {
        let hints = Hints {
            base: Size::new(4, 2),
            step: Size::new(8, 16),
            ..Hints::default()
        };
        assert_eq!(hints.stepped(Size::new(100, 100)), Size::new(100, 98));
        assert_eq!(hints.stepped(Size::new(99, 97)), Size::new(92, 82));
        assert_eq!(hints.stepped(Size::new(3, 1)), Size::new(3, 1));
        assert_eq!(
            Hints::default().stepped(Size::new(99, 97)),
            Size::new(99, 97)
        );
    }
}
