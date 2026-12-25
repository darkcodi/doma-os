//! `doma screen`: tests and agents see and use a virtual screen. Not written yet.
//!
//! The protocol is [`doma_screens::protocol`]: one JSON object per line on `screen.sock`. This folder is its server.
//!
//! # What goes here
//!
//! [`Screen`] keeps the connections and what is waited for. These functions are called already, always on the thread of the
//! compositor:
//!
//! | Function | When |
//! | --- | --- |
//! | [`start`] | Once, after the displays are there |
//! | [`listen`] | Once, with the socket. [`Socket::open`](crate::sockets::Socket::open) opens it, [`watch`](crate::sockets::Socket::watch) reports connections |
//! | [`notice`] | For everything that happens, see [`Notice`] |
//! | [`settled`] | At the end of every turn. Send waiting lines here |
//!
//! | Action | How |
//! | --- | --- |
//! | `click`, `type`, `drag`, `scroll`… | [`State::input`]. `state.under(at)` says what a click would hit, for `covered` |
//! | `press` | [`Combo::parse`](crate::seat::shortcuts::Combo::parse) reads the keys, `state.seat.keyboard().keycode_for_keysym(…)` finds the key |
//! | `windows` | `state.windows.wm.windows()`. `state.dress(stack)` and [`Decor::controls`](crate::decor::Decor::controls) have the names on the tabs |
//! | `tree` | From the app, over [`crate::desktop`] |
//! | `capture` | `state.view_of_window(id)`, `view_of_display(name, cursor)` or `view_of_area(area, cursor)`, then `state.picture(&view)`, and [`Picture::save`](crate::picture::Picture::save) on another thread |
//! | `settle` | [`Notice::Drew`] is every new picture, `state.displays.at_rest()` whether another one is on its way |
//! | `set-displays` | `state.set_displays(list)`. Then `state.displays.described()` |
//! | `stats` | `state.stats`, and `/proc` for the programs |
//! | `run` | Set `WAYLAND_DISPLAY` to `state.app_socket` for the new process only. [`Notice::WindowOpened`] when its window is there. [`clients::pid`](crate::clients::pid) says whose it is |
//! | `take-over`, `hand-back` | Refuse before calling `state.input` |
//!
//! [`State::stats`] counts a wakeup for every turn, also for those that a request causes.

use crate::{
    notice::Notice,
    options::{Listen, Options},
    run::StartError,
    state::State,
};

/// What this module remembers.
#[derive(Debug, Default)]
pub struct Screen {}

pub(crate) fn start(_: &mut State, _: &Options) -> Result<(), StartError> {
    Ok(())
}

pub(crate) fn listen(_: &mut State, listen: Listen) -> Result<(), StartError> {
    if !matches!(listen, Listen::Off) {
        tracing::warn!("Nobody answers on screen.sock in this build yet.");
    }
    Ok(())
}

pub(crate) fn notice(_: &mut State, _: &Notice) {}

pub(crate) fn settled(_: &mut State) {}
