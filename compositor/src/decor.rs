//! The seam for a window's frame and its title.
//!
//! Every window gets a frame and a title from Doma. The compositor knows only this trait. [`Frames`](crate::frame::Frames)
//! implements it with the approved design, and the program hands it over with [`State::set_decor`]. Until then [`Bare`] is in
//! place: no title, no frame, no color. Windows are moved with `Super` and the left button, and resized with `Super` and the
//! right one.
//!
//! What the implementation gets and gives, always in logical pixels from the top left corner of the *content* of the window in
//! front, so that the title above it has a negative `y`:
//!
//! 1. [`Decor::layout`] says how large the frame is and where the title is. It is called when something in the [`Dress`] is
//!    different, and never while a window just sits there. The answer is the only thing [`crate::wm`] knows about the frame:
//!    placing, maximizing and finding what is under the pointer all follow from it.
//! 2. [`Decor::paint`] gives the pictures for one scale. Keep them: the same [`MemoryRenderBuffer`] or [`Fill`] in the next
//!    call means that nothing changed, and then nothing is drawn. Text is painted at the scale it is asked for, and ends up on
//!    the screen pixel by pixel, without being stretched.
//! 3. [`Decor::pointer`] hears about the pointer while it is on the title or the frame, and about a finger that acts like one. It
//!    answers with what should happen, and the compositor does it. [`habits`] has the answers that don't depend on the look.
//! 4. [`Decor::controls`] names the controls, so that tests and agents find them like any other.
//!
//! A preview's colored frame is the same thing with another [`Dress::style`].
//!
//! [`State::set_decor`]: crate::state::State::set_decor

use std::sync::Arc;

use doma_screens::protocol::Node;
use smithay::{
    backend::renderer::{
        Color32F,
        element::{Id, memory::MemoryRenderBuffer},
        utils::CommitCounter,
    },
    input::pointer::CursorIcon,
    utils::{Buffer, Logical, Point, Rectangle},
};

use crate::thirdparty::icon::Icon;
use crate::wm::{Edges, Frame, Insets, Part, StackId, StackInfo, WindowId};

/// The pointer that shows where dragging these edges goes.
pub fn edge_cursor(edges: Edges) -> CursorIcon {
    match (edges.left, edges.top, edges.right, edges.bottom) {
        (true, true, _, _) | (_, _, true, true) => CursorIcon::NwseResize,
        (_, true, true, _) | (true, _, _, true) => CursorIcon::NeswResize,
        (true, ..) | (_, _, true, _) => CursorIcon::EwResize,
        (_, true, ..) | (.., true) => CursorIcon::NsResize,
        _ => CursorIcon::Default,
    }
}

/// Everything a frame depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dress {
    /// The windows that share this frame, which one is in front, and whether it is active.
    pub stack: StackInfo,
    /// The app of each tab: `files`, or the app ID of a third-party app.
    pub apps: Vec<String>,
    /// A window is held over the tabs. If it is let go now, it becomes the tab before the one with this number.
    pub drop: Option<usize>,
    /// Empty for ordinary windows, `preview` for a desktop that is being tried. Whoever set it with
    /// [`State::set_window_style`](crate::state::State::set_window_style) chose the word.
    pub style: String,
    /// What this frame says about the window, such as `Preview`. Usually empty.
    pub label: String,
    /// It belongs to another window and can only be closed.
    pub dialog: bool,
    /// The icon that the window brought. Usually it has none, and the one of its app is shown.
    pub icon: Option<Arc<Icon>>,
}

/// A rectangle in one color. Clones are the same rectangle.
#[derive(Debug, Clone)]
pub struct Fill {
    id: Id,
    commit: CommitCounter,
    area: Rectangle<i32, Logical>,
    color: Color32F,
}

impl Fill {
    pub fn new(area: Rectangle<i32, Logical>, color: impl Into<Color32F>) -> Self {
        Fill {
            id: Id::new(),
            commit: CommitCounter::default(),
            area,
            color: color.into(),
        }
    }

    /// Moves or recolors it. It is drawn again only if something is different.
    pub fn set(&mut self, area: Rectangle<i32, Logical>, color: impl Into<Color32F>) {
        let color = color.into();
        if color != self.color {
            self.color = color;
            self.commit.increment();
        }
        self.area = area;
    }

    /// Moves it without changing it for others.
    pub(crate) fn place(&mut self, area: Rectangle<i32, Logical>) {
        self.area = area;
    }

    pub(crate) fn parts(&self) -> (&Id, CommitCounter, Rectangle<i32, Logical>, Color32F) {
        (&self.id, self.commit, self.area, self.color)
    }
}

/// One picture of a tab or a frame. The first one in a list lies on top.
#[derive(Debug, Clone)]
pub enum Paint {
    Fill(Fill),
    /// A picture with as many pixels as it takes on the screen. Create it with a buffer scale of 1.
    Picture {
        at: Point<i32, Logical>,
        picture: MemoryRenderBuffer,
    },
    /// A part of a picture that keeps to an edge or a corner of the content, so that both meet without a gap at any scale.
    Edge {
        /// Two corners of an area. Along an edge of the content they lie on it, and at a corner both are the same.
        from: Point<i32, Logical>,
        to: Point<i32, Logical>,
        /// How far it reaches out of that area, in pixels of the screen. A negative number makes it smaller.
        beyond: Insets,
        picture: MemoryRenderBuffer,
        /// The pixel of the picture that is at its top left corner. The picture has to be large enough to the right and below.
        skip: Point<i32, Buffer>,
    },
}

/// Where on a frame the pointer is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    /// The window whose tab it is, or the one in front.
    pub window: WindowId,
    /// Never [`Part::Content`]. That is the app's.
    pub part: Part,
    pub at: Point<f64, Logical>,
    /// `Super` is held.
    pub logo: bool,
    pub shift: bool,
    /// Another window of its stack is in front of it.
    pub behind: bool,
}

/// What the pointer does there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Move,
    /// It went elsewhere, also when a drag has started.
    Leave,
    Press {
        /// As in `linux/input-event-codes.h`: 0x110 is the left button.
        button: u32,
        /// 2 for the second press of a double-click.
        count: u32,
    },
    Release {
        button: u32,
    },
}

/// What should happen. Everything but [`Act::MoveTab`] concerns the whole stack of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Bring this window to the front, also in its stack, and give it the keyboard.
    Activate(WindowId),
    /// Move the stack while the button is held. Starts after a few pixels, so that a click stays a click.
    Move(WindowId),
    /// Move this one tab: within its row, or out of the stack.
    MoveTab(WindowId),
    /// Move the tabs of the stack along the top of their window, which stays where it is.
    Slide(WindowId),
    /// Resize while the button is held.
    Resize(WindowId, Edges),
    /// Ask the app to close this one window. It may ask back, about unsaved work for example.
    Close(WindowId),
    /// Show everything there is, or go back.
    Zoom(WindowId),
    /// Only the Deskbar shows it.
    Minimize(WindowId),
    /// Behind all other windows.
    ToBack(WindowId),
    /// Open the menu of the window.
    Menu(WindowId),
}

/// The answer to a pointer event.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    /// [`Decor::paint`] gives something else now, such as a button that lights up.
    pub repaint: bool,
    pub cursor: Option<CursorIcon>,
    pub acts: Vec<Act>,
}

impl Answer {
    fn acts(acts: impl IntoIterator<Item = Act>) -> Self {
        Answer {
            acts: acts.into_iter().collect(),
            ..Answer::default()
        }
    }
}

/// What a frame does in any design. A button on a tab comes first, and everything it isn't pressed on can go here:
///
/// - Pressing a tab brings its window to the front. Dragging it moves the whole stack. The tab of a window that wasn't in front
///   comes out of its stack, as any does with `Super`. With `Shift`, only the tabs move, along the top of the window.
/// - Dragging an edge or a corner resizes. The pointer shows it beforehand.
pub fn habits(spot: Spot, event: Pointer) -> Answer {
    const LEFT: u32 = crate::seat::LEFT;
    let window = spot.window;
    match (event, spot.part) {
        (Pointer::Press { button: LEFT, .. }, Part::Tab) => {
            let drag = if spot.shift {
                Act::Slide(window)
            } else if spot.logo || spot.behind {
                Act::MoveTab(window)
            } else {
                Act::Move(window)
            };
            Answer::acts([Act::Activate(window), drag])
        }
        (Pointer::Press { button: LEFT, .. }, Part::Border(edges)) if edges.any() => {
            Answer::acts([Act::Activate(window), Act::Resize(window, edges)])
        }
        (Pointer::Press { .. }, _) => Answer::acts([Act::Activate(window)]),
        (Pointer::Move, Part::Border(edges)) if edges.any() => Answer {
            cursor: Some(edge_cursor(edges)),
            ..Answer::default()
        },
        _ => Answer::default(),
    }
}

/// Lays out and draws the tabs and frames of all windows.
pub trait Decor {
    /// The frame of a window that is alone, as long as its own isn't known, without the tab, and the tab. New windows are placed
    /// so that it fits.
    fn usual(&self) -> (Frame, crate::wm::Rect);

    /// Sizes for this stack. Not asked while a window fills the screen: there is no frame then.
    fn layout(&mut self, dress: &Dress) -> Frame;

    /// All pictures for one scale. Called for every frame of a display that shows the stack, so keep what was painted.
    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint>;

    /// What lies over the content, such as the corner that resizes. Where the pointer gets hold of it is
    /// [`Frame::grip`]. As with [`Decor::paint`], keep what was painted.
    fn over(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let _ = (dress, scale);
        Vec::new()
    }

    /// Something happens on the tab or the frame.
    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        let _ = dress;
        habits(spot, event)
    }

    /// The controls on the tab and the frame.
    fn controls(&self, dress: &Dress) -> Vec<Node>;

    /// A stack is gone, and with it what was painted for it.
    fn forget(&mut self, stack: StackId);

    /// The files with colors and sizes have changed. Everything is laid out and painted again after this.
    fn reload(&mut self) {}
}

/// No tab and no frame. In place until something else is, and in tests that aren't about tabs.
#[derive(Debug, Default)]
pub struct Bare;

impl Decor for Bare {
    fn usual(&self) -> (Frame, crate::wm::Rect) {
        Default::default()
    }

    fn layout(&mut self, _: &Dress) -> Frame {
        Frame::default()
    }

    fn paint(&mut self, _: &Dress, _: f64) -> Vec<Paint> {
        Vec::new()
    }

    fn controls(&self, _: &Dress) -> Vec<Node> {
        Vec::new()
    }

    fn forget(&mut self, _: StackId) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_has_its_cursor() {
        let edges = |left, top, right, bottom| {
            edge_cursor(Edges {
                left,
                top,
                right,
                bottom,
            })
        };
        assert_eq!(edges(true, true, false, false), CursorIcon::NwseResize);
        assert_eq!(edges(false, false, true, true), CursorIcon::NwseResize);
        assert_eq!(edges(false, true, true, false), CursorIcon::NeswResize);
        assert_eq!(edges(true, false, false, true), CursorIcon::NeswResize);
        assert_eq!(edges(true, false, false, false), CursorIcon::EwResize);
        assert_eq!(edges(false, false, true, false), CursorIcon::EwResize);
        assert_eq!(edges(false, true, false, false), CursorIcon::NsResize);
        assert_eq!(edges(false, false, false, true), CursorIcon::NsResize);
        assert_eq!(edges(false, false, false, false), CursorIcon::Default);
    }

    fn press(part: Part, logo: bool) -> Vec<Act> {
        press_as(part, logo, false, false)
    }

    fn press_holding(part: Part, logo: bool, shift: bool) -> Vec<Act> {
        press_as(part, logo, shift, false)
    }

    fn press_as(part: Part, logo: bool, shift: bool, behind: bool) -> Vec<Act> {
        let spot = Spot {
            window: WindowId(1),
            part,
            at: Point::default(),
            logo,
            shift,
            behind,
        };
        let button = crate::seat::LEFT;
        habits(spot, Pointer::Press { button, count: 1 }).acts
    }

    #[test]
    fn a_tab_moves_its_stack_or_with_super_only_itself_or_with_shift_only_the_tabs() {
        let one = WindowId(1);
        assert_eq!(
            press(Part::Tab, false),
            [Act::Activate(one), Act::Move(one)]
        );
        assert_eq!(
            press_as(Part::Tab, false, false, true),
            [Act::Activate(one), Act::MoveTab(one)],
            "a tab that was behind comes out"
        );
        assert_eq!(
            press(Part::Tab, true),
            [Act::Activate(one), Act::MoveTab(one)]
        );
        assert_eq!(
            press_holding(Part::Tab, false, true),
            [Act::Activate(one), Act::Slide(one)]
        );
    }

    #[test]
    fn an_edge_resizes_and_the_rest_of_the_frame_does_not() {
        let one = WindowId(1);
        let right = Edges {
            right: true,
            ..Edges::default()
        };
        assert_eq!(
            press(Part::Border(right), false),
            [Act::Activate(one), Act::Resize(one, right)]
        );
        assert_eq!(
            press(Part::Border(Edges::default()), false),
            [Act::Activate(one)]
        );
    }
}
