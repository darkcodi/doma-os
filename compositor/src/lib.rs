//! The compositor of Doma OS: windows, input and displays. Built on [Smithay](https://github.com/Smithay/smithay).
//!
//! Colors, fonts and sizes come from `crates/look`, and only [`frame`] knows them.
//!
//! # One turn of the loop
//!
//! ```text
//! an app, a key, a timer ──► a handler notes what changed ──► State::settle ──► sleep
//!                                                                 │
//!             windows ─► popups ─► pointer, keyboard, scale ─► draw what was asked for ─► notices ─► flush
//! ```
//!
//! Handlers never draw and never call each other. They change something, say so with `redraw(…)`, `layout_changed()`,
//! `windows_changed()` or `tell(…)`, and return. [`State::settle`](state::State) does the rest once per turn. **At rest there is
//! no frame, no timer and no wakeup.** `tests/rest.rs` counts them, so a timer that repeats fails there. The only timers are the
//! tick after a picture, a cursor that moves by itself, and a few that go off once.
//!
//! # What is where
//!
//! | Module | Job |
//! | --- | --- |
//! | [`run`], [`options`], [`sockets`], [`clients`] | Starting and stopping, and who may connect |
//! | [`state`] | [`State`](state::State), which has everything, and the end of a turn |
//! | [`protocols`] | One file per group of Wayland protocols. They only pass on what apps ask for |
//! | [`wm`] | Where windows are and which one is active. No Wayland, no drawing |
//! | [`windows`] | Between the two: tells `wm` what apps do, and apps what came of it |
//! | [`seat`] | What a person does, and who gets it |
//! | `answers` | Whether apps still answer when somebody uses them |
//! | [`displays`], [`frame`] | Which displays there are, and when each of them draws |
//! | [`backend`], [`input`] | Where pictures go, and where displays, keys and clicks come from |
//! | [`scene`] | The one list of everything that shows, and how it becomes a picture |
//! | [`cover`] | Hiding the session, for the lock screen |
//! | [`decor`] | The seam for titles and frames |
//! | [`frame`](mod@frame) | The titles and frames of the approved design |
//! | [`cursor`], [`picture`] | The pointer's picture, and pictures for tests |
//! | [`notice`] | What happened, for everybody who listens |
//!
//! # Where to plug in
//!
//! Each part has files of its own. **Nobody should have to edit another file** to add to one of them, except for features in
//! `Cargo.toml`. If something is missing in [`state`], [`scene`] or [`seat`], add a method there rather than reach around it.
//!
//! **1. Displays and devices:** a [`Backend`](backend::Backend) hands over displays with `state.add_display(output)`, draws what
//! `state.elements(renderer, &View::of(output))` returns, and calls `state.tick(…)` when it is on the screen. There are three:
//! [`backend::headless`] in memory, [`backend::nested`] in windows of another desktop, and [`backend::drm`] on real displays,
//! with a graphics card or without. [`input`] makes [`Input`](seat::Input) of what devices report. A layout goes through
//! [`State::try_displays`](state::State::try_displays), which goes back by itself, or
//! [`State::prefer_displays`](state::State::prefer_displays), which is for the one in the profile.
//!
//! **2. `doma screen`:** [`screen`] is written. It acts with `state.input(…)`, looks with `state.picture(…)`, `state.under(…)`
//! and `state.windows.wm`, and runs at the end of every turn. Whatever a program has to say about itself comes in over
//! [`desktop`]. The talking on `screen.sock` is done by [`doma_screens::Server`].
//!
//! **3. The parts of the desktop:** [`desktop`] is written. Layers, the lock, `desktop.sock` and the windows that are saved for the
//! next compositor are in there. Only the lock screen opens a covered session, and only through `desktop/lock.rs`. A line that
//! Doma's programs send is a variant in [`doma_desktop::ToCompositor`] and an arm in `desktop/lines.rs`.
//!
//! **4. More protocols for apps:** [`thirdparty`]. Announce a global in `start` and implement its handler for `State`. That is
//! all Smithay needs, because [`protocols`] dispatches for every protocol there is.
//!
//! **Titles and frames** are [`Frames`](frame::Frames), an implementation of [`Decor`](decor::Decor). The program passes it to
//! `state.set_decor(…)`. Without it, as in most tests, windows have neither.
//!
//! # Rules that keep it working
//!
//! - **Smithay holds locks while it calls handlers.** In [`SeatHandler`](smithay::input::SeatHandler) and in a grab, asking the
//!   pointer or the keyboard for anything can wait forever. Note what you need, and do it at the end of the turn.
//! - **Everything visible is in [`State::items`](state::State::items).** Something that is drawn elsewhere would show on a locked
//!   screen.
//! - **[`State::backend`](state::State::backend) is empty while it draws.** Nothing that is called from there may need it.
//! - **An app can vanish at any moment,** also between two lines of a drag. An ID or a surface that is gone changes nothing.
//! - **No `unwrap` on anything an app can influence.** One that breaks the rules loses its connection, and nobody else notices.
//! - **Smithay has to be the commit in `Cargo.toml`.** Its examples have changed since the last release.
//!
//! # Testing
//!
//! `tests/common` has a headless compositor on a thread and a small app that speaks to it over the real wire:
//!
//! ```ignore
//! let session = Session::start("800x600");
//! let mut app = session.app();
//! app.window("One", (300, 200), RED);
//! session.click(60.0, 70.0);
//! app.until("the click arrives", |app| app.saw(&Seen::Button(LEFT, true)));
//! assert_eq!(session.picture("HEADLESS-1").pixel(60, 70), Some(RED));
//! ```
//!
//! `tests/anything.rs` does things at random and compares what was drawn bit by bit with a picture that is drawn from nothing.
//! `DOMA_ROUNDS=500` makes it go on for a while, and its ignored test says what everyday things cost.
//!
//! Never test on the owner's desktop or displays. The nested mode is tested inside a headless compositor of our own, and real
//! displays in a virtual machine: `doma-small-vm` runs `tests/drm.rs` there.

// The documentation is for people who work on this crate, and leads them to functions that nobody else can call.
#![allow(rustdoc::private_intra_doc_links)]

#[cfg(test)]
extern crate self as doma_compositor;

pub mod answers;
pub mod away;
pub mod backend;
pub mod clients;
pub mod cover;
pub mod cursor;
pub mod decor;
pub mod desktop;
pub mod displays;
pub mod frame;
pub mod input;
pub mod notice;
pub mod on_time;
pub mod options;
pub mod pace;
pub mod picture;
pub mod protocols;
pub mod rings;
pub mod run;
pub mod scene;
pub mod screen;
pub mod seat;
mod sharing;
pub mod sockets;
pub mod state;
pub mod steady;
pub mod thirdparty;
mod whole;
pub mod windows;
pub mod wm;
