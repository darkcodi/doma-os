//! What happened, for the parts that listen.
//!
//! Handlers never call each other. They leave a notice with [`State::tell`], and at the end of the same turn of the loop
//! [`State::settle`] hands every notice to [`crate::desktop`], [`crate::screen`] and [`crate::thirdparty`], in this order, and
//! then to the observers. By then no lock of Smithay is held, so a listener may do whatever it wants to the state.

use crate::state::State;
use crate::wm::WindowId;

/// Something that happened, small enough to copy to everybody.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// `Super` was pressed and released with nothing in between.
    SuperTapped,
    /// The keys of a shortcut were pressed. Carries the `id` it was set with.
    Shortcut(String),
    /// A window shows its first picture.
    WindowOpened(WindowId),
    /// Its title, app, place, size, workspace, stack or state is different.
    WindowChanged(WindowId),
    WindowClosed(WindowId),
    /// Another window is active, or none.
    ActiveChanged(Option<WindowId>),
    WorkspaceChanged(u32),
    /// The remembered places of windows are different. [`Wm::save_places`](crate::wm::Wm::save_places) has them all.
    PlacesChanged,
    /// An app wants the menu of its window here, on the desktop. It drew its own title bar and got a right click on it.
    WindowMenu {
        window: WindowId,
        at: (i32, i32),
    },
    /// A display came, went or changed.
    DisplaysChanged,
    /// The session is covered from now on, or not any more.
    Covered(bool),
    /// A new picture is on a display. `frame` counts the pictures of all displays.
    Drew {
        display: String,
        frame: u64,
    },
    /// A program closed its connection.
    ClientLeft {
        pid: Option<i32>,
    },
    /// An app rang the bell. A window that nobody is using is marked already.
    Bell {
        window: Option<WindowId>,
    },
    /// The loop ends after this turn.
    Stopping,
}

/// Called with every notice, last of all.
pub type Observer = Box<dyn FnMut(&mut State, &Notice)>;
