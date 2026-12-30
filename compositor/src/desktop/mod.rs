//! Doma's own parts: the taskbar, Search, notifications, the wallpaper, the lock screen and the greeter, and handing the
//! session to the next compositor.
//!
//! The parts connect through the second Wayland socket, where [`clients::is_part`](crate::clients::is_part) is true, and speak
//! JSON lines on `desktop.sock`. Why it is split like this is in [`doma_desktop`], and what the session manager expects in
//! `services/session-manager/HANDOVER.md`.
//!
//! | File | Job |
//! | --- | --- |
//! | `layers.rs` | A place on the desktop for each part |
//! | `lock.rs` | Who may cover the session, and who may open it again |
//! | `lid.rs` | What a closed lid does to the displays |
//! | `nobody.rs` | The picture, the password, displays that go off, and sleep, when nobody is there |
//! | `alive.rs` | A lock screen that hangs |
//! | `lines.rs` | `desktop.sock`: windows, `Super`, shortcuts, menus, tokens |
//! | `early.rs` | Letters that are typed before Search is there |
//! | `sights.rs` | What somebody sees of each window |
//! | `displays.rs` | Layouts in the words of the profile. Trying one is in [`crate::backend`] |
//! | `saved.rs` | Windows and places that outlive the compositor |
//!
//! The control trees of Doma's programs come in here and are kept by [`crate::screen`]. In a live session nobody asks for them.
//!
//! **Nothing here draws or decides what is visible.** Layers are in Smithay's map, where [`crate::scene`] finds them, and the
//! lock screen's surfaces are the cover of [`crate::cover`].

mod alive;
mod displays;
mod early;
mod keys;
mod layers;
mod lid;
mod lines;
mod list;
mod lock;
mod nobody;
mod saved;
mod sights;

use std::path::Path;

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

pub(crate) use layers::{is_ask, is_taskbar};
pub(crate) use nobody::Touch;

use crate::{
    notice::Notice,
    options::{Listen, Options},
    run::StartError,
    state::State,
    wm::WindowId,
};

/// What this module remembers.
#[derive(Debug, Default)]
pub struct Desktop {
    pub(crate) sharing:
        std::collections::BTreeMap<doma_desktop::ProgramId, crate::sharing::Session>,
    pub(crate) shared_edge: Option<crate::decor::Fill>,
    /// Lies over everything behind a question about an app.
    pub(crate) behind_question: Option<crate::decor::Fill>,
    layers: layers::Layers,
    lock: lock::Lock,
    alive: alive::Alive,
    nobody: nobody::Nobody,
    lid: lid::Lid,
    layouts: keys::Layouts,
    lines: lines::Lines,
    saved: saved::Saved,
    early: early::Early,
    sights: sights::Sights,
    list: list::List,
}

impl Desktop {
    /// Another process than the one that started this program may lock, set shortcuts and so on. For tests, which start a
    /// compositor on a thread of their own process.
    pub fn trust(&mut self, pid: u32) {
        self.lines.set_session(pid);
    }

    /// Asks the room of this app about the clipboard. Returns whether there is one.
    pub(crate) fn ask_for_clipboard(&mut self, app: &str, by_hand: bool) -> bool {
        self.lines.ask_for_clipboard(app, by_hand)
    }

    /// How many milliseconds may lie between the two clicks of a double-click.
    pub fn double_click(&self) -> u32 {
        self.lines.double_click()
    }

    /// Where `desktop.sock` is, for programs that are started from here.
    pub fn path(&self) -> Option<&Path> {
        self.lines.path.as_deref()
    }
}

pub(crate) fn start(state: &mut State, options: &Options) -> Result<(), StartError> {
    state.desktop = Desktop {
        sharing: Default::default(),
        shared_edge: None,
        behind_question: None,
        layers: layers::announce(&state.display_handle),
        lock: lock::announce(&state.display_handle, options.locked),
        alive: alive::Alive::default(),
        nobody: nobody::Nobody::new(std::env::var_os("DOMA_SCREEN").is_some()),
        lid: lid::Lid::default(),
        layouts: keys::Layouts::default(),
        lines: lines::Lines::new(),
        saved: saved::Saved::default(),
        early: early::Early::default(),
        sights: sights::Sights::default(),
        list: list::List::default(),
    };
    state.tell_layouts();
    state.start_counting();
    saved::start(state, options.state.clone());
    Ok(())
}

pub(crate) fn listen(state: &mut State, listen: Listen) -> Result<(), StartError> {
    lines::listen(state, listen)
}

/// A surface that isn't a window, a popup or a cursor has a new picture.
pub(crate) fn committed(state: &mut State, surface: &WlSurface) {
    state.layer_committed(surface);
}

pub(crate) fn notice(state: &mut State, notice: &Notice) {
    match notice {
        Notice::SuperTapped => state.super_tapped(),
        Notice::Shortcut(id) => state.shortcut_pressed(id),
        Notice::WindowOpened(id) => {
            state.dress_new_window(*id);
            state.news();
            state.save_soon();
        }
        Notice::WindowClosed(_) => {
            state.news();
            state.save_soon();
        }
        Notice::ActiveChanged(_) => {
            state.leave_list();
            state.news();
        }
        Notice::Covered(true) => state.leave_list(),
        Notice::WindowChanged(_) => state.news(),
        Notice::PlacesChanged => state.save_soon(),
        Notice::DisplaysChanged => {
            state.fit_lock_surfaces();
            if state.is_covered() {
                state.update_keyboard_focus(smithay::utils::SERIAL_COUNTER.next_serial());
            }
            state.tell_displays();
        }
        Notice::ClientLeft { .. } => state.lock_screen_may_be_gone(),
        Notice::WantsEnd(id) => state.tell_wants_end(*id),
        Notice::Stopping => state.save_now(),
        _ => {}
    }
}

/// A window is about to go, whatever the reason is.
pub(crate) fn window_closes(state: &mut State, id: WindowId) {
    state.keep_for_a_moment(id);
}

/// The end of a turn.
pub(crate) fn settled(state: &mut State) {
    state.settle_lock();
    // A program sends its controls before the picture that shows them, but on this other socket. Looking here once more makes
    // sure that nobody who sees the picture finds older controls.
    state.read_lines();
    state.settle_nobody();
    state.tell_news();
    state.tell_sights();
    state.settle_saved();
}

/// The connections of `desktop.sock`. [`crate::screen`] asks Doma's own programs for their controls through it.
pub(crate) fn server(state: &mut State) -> Option<&mut doma_desktop::Server> {
    state.desktop.lines.server()
}
