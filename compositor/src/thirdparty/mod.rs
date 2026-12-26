//! What third-party apps expect of any desktop, beyond windows, input and the clipboard.
//!
//! One file per protocol, or per group of them that belongs together. [`ThirdParty`] keeps Smithay's state for each, and the
//! handler traits are implemented for [`State`] in the file they belong to. `delegate_dispatch2!` in [`crate::protocols`] covers
//! them all.
//!
//! | File | Protocols | Who may use them |
//! | --- | --- | --- |
//! | [`activation`] | xdg-activation | Everybody. Only a token that comes from a click or a key raises a window |
//! | [`idle`] | ext-idle-notify, idle-inhibit | Everybody |
//! | [`input_method`] | text-input v3 | Everybody |
//! | | input-method v2, virtual-keyboard | Parts of the desktop, and the keyboard only for the input method |
//! | [`pointer`] | pointer-constraints, relative-pointer, pointer-gestures | Everybody, while their window has the keyboard |
//! | [`keys`] | keyboard-shortcuts-inhibit | Everybody, until `Super+Escape` |
//! | [`icon`] | xdg-toplevel-icon | Everybody |
//! | [`bell`] | xdg-system-bell | Everybody |
//! | [`dmabuf`] | linux-dmabuf, linux-drm-syncobj | Everybody, if there is a graphics card |
//! | [`tablet`] | tablet v2 | Everybody |
//! | [`sandbox`] | security-context | Everybody outside a sandbox |
//! | [`capture`] | ext-foreign-toplevel-list, ext-image-capture-source, ext-image-copy-capture | Parts of the desktop |
//! | [`x11`] | None. Starts `xwayland-satellite` for older apps | |
//!
//! xdg-foreign and content-type have no decisions to make and are handled here.
//!
//! Not offered: tearing-control, because every picture waits for the display and nothing could obey it, and the protocols of
//! wlroots for panels and screenshots, because every app could use them to read the screen.

pub mod activation;
pub mod bell;
pub mod capture;
pub mod dmabuf;
pub mod icon;
pub mod idle;
pub mod input_method;
pub mod keys;
pub mod pointer;
pub(crate) mod proxy;
pub mod sandbox;
pub mod tablet;
pub mod x11;

use smithay::{
    reexports::{
        calloop::LoopHandle,
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point},
    wayland::{
        content_type::ContentTypeState,
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
};

use crate::{notice::Notice, options::Options, run::StartError, seat::Input, state::State};

/// What this module remembers.
#[derive(Debug)]
pub struct ThirdParty {
    pub(crate) activation: activation::Activation,
    pub(crate) idle: idle::Idle,
    pub(crate) input_method: input_method::InputMethod,
    pub(crate) pointer: pointer::Held,
    pub(crate) keys: keys::Keys,
    _icons: icon::Icons,
    _bell: smithay::wayland::xdg_system_bell::XdgSystemBellState,
    pub(crate) dmabuf: dmabuf::Memory,
    pub(crate) tablet: tablet::Tablets,
    _sandbox: smithay::wayland::security_context::SecurityContextState,
    pub(crate) capture: capture::Capture,
    foreign: XdgForeignState,
    _content_type: ContentTypeState,
    pub(crate) x11: Option<x11::Satellite>,
    pub(crate) proxy: proxy::Proxied,
}

impl ThirdParty {
    /// Announces everything that doesn't depend on the graphics card.
    pub(crate) fn new(
        display: &DisplayHandle,
        event_loop: &LoopHandle<'static, State>,
        seat: &smithay::input::Seat<State>,
    ) -> Self {
        proxy::announce(display);
        ThirdParty {
            activation: activation::Activation::new(display),
            idle: idle::Idle::new(display, event_loop),
            input_method: input_method::InputMethod::new(display),
            pointer: pointer::Held::new(display),
            keys: keys::Keys::new(display),
            _icons: icon::Icons::new(display),
            _bell: smithay::wayland::xdg_system_bell::XdgSystemBellState::new::<State>(display),
            dmabuf: dmabuf::Memory::default(),
            tablet: tablet::Tablets::new(display, seat),
            _sandbox: sandbox::announce(display),
            capture: capture::Capture::new(display),
            foreign: XdgForeignState::new::<State>(display),
            _content_type: ContentTypeState::new::<State>(display),
            x11: None,
            proxy: proxy::Proxied::default(),
        }
    }
}

/// What has to wait for the displays, or for the options.
pub(crate) fn start(state: &mut State, options: &Options) -> Result<(), StartError> {
    dmabuf::start(state);
    x11::start(state, options);
    Ok(())
}

/// An app made a surface.
pub(crate) fn new_surface(_: &mut State, surface: &WlSurface) {
    dmabuf::wait_for_pictures(surface);
}

/// Whether the window with the keyboard gets the keys that would otherwise be Doma's.
pub(crate) fn wants_every_key(state: &State) -> bool {
    state.focused_window_wants_every_key()
}

/// Where the pointer may go instead of `to`. `None` keeps it where it is.
pub(crate) fn hold_pointer(
    state: &mut State,
    to: Point<f64, Logical>,
) -> Option<Point<f64, Logical>> {
    state.held_pointer(to)
}

/// A person, or a test in their place, is about to do this.
pub(crate) fn before_input(state: &mut State, input: &Input) {
    state.somebody_is_here();
    state.restore_keymap(input);
    state.watch_the_way_out(input);
}

pub(crate) fn notice(state: &mut State, notice: &Notice) {
    match notice {
        Notice::WindowOpened(id) => {
            state.list_window(*id);
            state.dress_icon(*id);
        }
        Notice::WindowChanged(id) => state.list_window(*id),
        Notice::WindowClosed(id) => state.unlist_window(*id),
        Notice::ActiveChanged(Some(id)) => state.returned_to(*id),
        Notice::Covered(true) => state.take_keys_from_input_method(),
        Notice::Drew { display, .. } => state.share_display(display),
        Notice::Stopping => state.thirdparty.x11 = None,
        _ => {}
    }
    if !matches!(notice, Notice::Drew { .. }) {
        state.review_idle();
        state.review_shares();
        state.review_held_pointer();
    }
}

/// `DISPLAY` for older apps, such as `:1`. `main.rs` passes it on to the session manager.
pub fn x11_display(state: &State) -> Option<String> {
    state.thirdparty.x11.as_ref().map(x11::Satellite::display)
}

/// Whether an X server runs at the moment. It starts with the first app that needs it.
pub fn x11_is_running(state: &State) -> bool {
    state
        .thirdparty
        .x11
        .as_ref()
        .is_some_and(x11::Satellite::is_running)
}

/// A token for a program that is about to start. The window it is used for comes to the front.
pub(crate) fn token_for(state: &mut State, app: &str) -> Option<String> {
    Some(state.activation_token(Some(app)))
}

/// A dialog can belong to the window of another program. The portal's dialogs use this.
impl XdgForeignHandler for State {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.thirdparty.foreign
    }
}
