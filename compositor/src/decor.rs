//! The seam for a window's frame and its title.
//!
//! Every window gets a frame and a title from Doma. The compositor knows only this trait. [`Frames`](crate::frame::Frames)
//! implements it with the approved design, and the program hands it over with [`State::set_decor`]. Until then [`Bare`] is in
//! place: no title, no frame, no color. Windows are moved with `Super` and the left button, and resized with `Super` and the
//! right one.
//!
//! What the implementation gets and gives, always in logical pixels from the top left corner of the *content* of the window, so
//! that the title above it has a negative `y`:
//!
//! 1. [`Decor::frames`] says how large a frame is, and how high the title bar in it. That is the only thing [`crate::wm`] knows
//!    about it: placing, maximizing and finding what is under the pointer all follow from it.
//! 2. [`Decor::paint`] gives the pictures for one scale. Keep them: the same [`MemoryRenderBuffer`] or [`Fill`] in the next
//!    call means that nothing changed, and then nothing is drawn. Text is painted at the scale it is asked for, and ends up on
//!    the screen pixel by pixel, without being stretched.
//! 3. [`Decor::pointer`] hears about the pointer while it is on the title or the frame, and about a finger that acts like one. It
//!    answers with what should happen, and the compositor does it. [`habits`] has the answers that don't depend on the look.
//! 4. [`Decor::controls`] names the controls, so that tests and agents find them like any other.
//!
//! A preview's colored title is the same thing with [`Dress::preview`].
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

use crate::frame::{
    menu::Menu,
    switch::{Entry, SwitchBox},
};
use crate::thirdparty::icon::Icon;
use crate::wm::{Edges, Frames, Insets, Part, Size, WindowId};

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
    pub window: WindowId,
    /// `explorer`, or the app ID of a third-party app.
    pub app: Arc<str>,
    pub title: Arc<str>,
    /// The icon that the window brought. Usually it has none, and the one of its app is shown.
    pub icon: Option<Arc<Icon>>,
    /// Of the content.
    pub size: Size,
    /// It is the active window.
    pub front: bool,
    pub maximized: bool,
    /// It has half of its display.
    pub half: bool,
    /// It belongs to another window and can only be closed.
    pub dialog: bool,
    pub can_maximize: bool,
    pub can_resize: bool,
    /// There is another display that it can go to.
    pub can_go: bool,
    /// Somebody else's desktop that is being tried.
    pub preview: bool,
    /// What this frame says about the window, such as `Preview`. Usually empty.
    pub label: String,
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

/// One picture of a frame. The first one in a list lies on top.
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
    pub window: WindowId,
    /// Never [`Part::Content`]. That is the app's.
    pub part: Part,
    pub at: Point<f64, Logical>,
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

/// What should happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Bring this window to the front and give it the keyboard.
    Activate(WindowId),
    /// Move it while the button is held. Starts after a few pixels, so that a click stays a click.
    Move(WindowId),
    /// Resize while the button is held.
    Resize(WindowId, Edges),
    /// Ask the app to close it. It may ask back, about unsaved work for example.
    Close(WindowId),
    /// Maximize it, or take it back to its place.
    Maximize(WindowId),
    /// Only the taskbar shows it.
    Minimize(WindowId),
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

/// What a frame does in any design. A button in the title comes first, and everything it isn't pressed on can go here:
///
/// - Pressing a title brings its window to the front. Dragging it moves the window.
/// - Dragging an edge or a corner resizes. The pointer shows it beforehand.
pub fn habits(spot: Spot, event: Pointer) -> Answer {
    const LEFT: u32 = crate::seat::LEFT;
    let window = spot.window;
    match (event, spot.part) {
        (Pointer::Press { button: LEFT, .. }, Part::Title) => {
            Answer::acts([Act::Activate(window), Act::Move(window)])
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

/// Draws the frames of all windows.
pub trait Decor {
    /// How large frames are. Asked at the start and after [`Decor::reload`]. A window that fills the display has none.
    fn frames(&self) -> Frames;

    /// All pictures for one scale. Called for every picture of a display that shows the window, so keep what was painted.
    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint>;

    /// Something happens on the frame.
    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        let _ = dress;
        habits(spot, event)
    }

    /// The line around the place that a window gets if it is let go now, for one scale and with this size. Counted from its corner.
    /// As with [`Decor::paint`], keep what was painted.
    fn paint_outline(&mut self, size: Size, scale: f64) -> Vec<Paint> {
        let _ = (size, scale);
        Vec::new()
    }

    /// The controls on the frame.
    fn controls(&self, dress: &Dress) -> Vec<Node>;

    /// The menu of a window, as large as its words need. `None` if this module draws no menus.
    fn menu(
        &mut self,
        dress: &Dress,
        minimized: bool,
        pinned: Option<bool>,
        properties: bool,
    ) -> Option<Menu> {
        let _ = (dress, minimized, pinned, properties);
        None
    }

    /// Local screen sharing controls, separate from window decorations sent to apps.
    fn sharing_look(&self) -> &doma_look::Look {
        doma_look::Look::built_in()
    }
    fn paint_sharing(
        &mut self,
        _label: &str,
        _stop: &str,
        _width: i32,
        _scale: f64,
    ) -> Option<MemoryRenderBuffer> {
        None
    }

    /// The picture of an open menu for one scale. As with [`Decor::paint`], keep what was painted.
    fn paint_menu(&mut self, menu: &Menu, scale: f64) -> Option<MemoryRenderBuffer> {
        let _ = (menu, scale);
        None
    }

    /// The box with these windows for `Alt+Tab`, and which one is chosen. `None` if this module draws none.
    fn switch_box(&mut self, entries: Vec<Entry>, at: usize) -> Option<SwitchBox> {
        let _ = (entries, at);
        None
    }

    /// The picture of that box for one scale. As with [`Decor::paint`], keep what was painted.
    fn paint_switch(&mut self, shown: &SwitchBox, scale: f64) -> Option<MemoryRenderBuffer> {
        let _ = (shown, scale);
        None
    }

    /// A window is gone, and with it what was painted for it.
    fn forget(&mut self, window: WindowId);

    /// The files with colors and sizes have changed. Everything is painted again after this.
    fn reload(&mut self) {}
}

/// No title and no frame. In place until something else is, and in tests that aren't about frames.
#[derive(Debug, Default)]
pub struct Bare;

impl Decor for Bare {
    fn frames(&self) -> Frames {
        Frames::default()
    }

    fn paint(&mut self, _: &Dress, _: f64) -> Vec<Paint> {
        Vec::new()
    }

    fn controls(&self, _: &Dress) -> Vec<Node> {
        Vec::new()
    }

    fn forget(&mut self, _: WindowId) {}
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

    fn press(part: Part) -> Vec<Act> {
        let spot = Spot {
            window: WindowId(1),
            part,
            at: Point::default(),
        };
        let button = crate::seat::LEFT;
        habits(spot, Pointer::Press { button, count: 1 }).acts
    }

    #[test]
    fn a_title_moves_its_window() {
        let one = WindowId(1);
        assert_eq!(press(Part::Title), [Act::Activate(one), Act::Move(one)]);
    }

    #[test]
    fn an_edge_resizes_and_the_rest_of_the_frame_does_not() {
        let one = WindowId(1);
        let right = Edges {
            right: true,
            ..Edges::default()
        };
        assert_eq!(
            press(Part::Border(right)),
            [Act::Activate(one), Act::Resize(one, right)]
        );
        assert_eq!(press(Part::Border(Edges::default())), [Act::Activate(one)]);
    }
}
