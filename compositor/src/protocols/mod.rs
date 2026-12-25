//! What the compositor offers to programs, one file per group of protocols.
//!
//! [`Protocols::new`] announces the ones that every app may see. A protocol that is added elsewhere, in [`crate::thirdparty`]
//! or [`crate::desktop`], keeps its state there and is announced when that module starts. The line
//! `delegate_dispatch2!(State)` below serves all of them: a new protocol of Smithay's needs its state, a call that announces
//! it and its handler trait on [`State`], and nothing here.

pub mod compositor;
pub mod cursor;
pub mod decoration;
pub mod output;
pub mod presentation;
pub mod scale;
pub mod seat;
pub mod selection;
pub mod shm;
pub mod xdg_popup;
pub mod xdg_shell;

use smithay::{
    delegate_dispatch2,
    reexports::wayland_server::DisplayHandle,
    utils::{Clock, Monotonic},
    wayland::{
        compositor::CompositorState,
        cursor_shape::CursorShapeManagerState,
        fractional_scale::FractionalScaleManagerState,
        output::OutputManagerState,
        presentation::PresentationState,
        selection::{data_device::DataDeviceState, primary_selection::PrimarySelectionState},
        shell::{
            kde::decoration::KdeDecorationState,
            xdg::{XdgShellState, decoration::XdgDecorationState, dialog::XdgDialogState},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
        xdg_toplevel_tag::XdgToplevelTagManager,
    },
};

use crate::state::State;

/// Smithay's state for every protocol that is always there.
#[derive(Debug)]
pub struct Protocols {
    pub compositor: CompositorState,
    pub shm: ShmState,
    pub xdg_shell: XdgShellState,
    pub xdg_decoration: XdgDecorationState,
    pub kde_decoration: KdeDecorationState,
    pub xdg_dialog: XdgDialogState,
    pub toplevel_tag: XdgToplevelTagManager,
    pub output_manager: OutputManagerState,
    pub data_device: DataDeviceState,
    pub primary_selection: PrimarySelectionState,
    pub viewporter: ViewporterState,
    pub fractional_scale: FractionalScaleManagerState,
    pub cursor_shape: CursorShapeManagerState,
    pub presentation: PresentationState,
    pub single_pixel_buffer: SinglePixelBufferState,
}

impl Protocols {
    pub(crate) fn new(display: &DisplayHandle, clock: &Clock<Monotonic>) -> Self {
        Protocols {
            compositor: CompositorState::new_v6::<State>(display),
            shm: shm::announce(display),
            xdg_shell: xdg_shell::announce(display),
            xdg_decoration: XdgDecorationState::new::<State>(display),
            kde_decoration: decoration::announce(display),
            xdg_dialog: XdgDialogState::new::<State>(display),
            toplevel_tag: XdgToplevelTagManager::new::<State>(display),
            output_manager: OutputManagerState::new_with_xdg_output::<State>(display),
            data_device: DataDeviceState::new::<State>(display),
            primary_selection: PrimarySelectionState::new::<State>(display),
            viewporter: ViewporterState::new::<State>(display),
            fractional_scale: FractionalScaleManagerState::new::<State>(display),
            cursor_shape: CursorShapeManagerState::new::<State>(display),
            presentation: PresentationState::new::<State>(display, clock.id() as u32),
            single_pixel_buffer: SinglePixelBufferState::new::<State>(display),
        }
    }
}

delegate_dispatch2!(State);
