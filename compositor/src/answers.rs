//! Whether apps answer, and how much waits for one that doesn't.
//!
//! After a click or a key for a window, its app is asked for a sign of life: a ping of `xdg_wm_base`, which every app answers
//! by itself as long as it reads what it is sent. One question at a time, and one deadline for it. If the answer is late, the
//! windows of that app say so in their titles, until it comes after all. Nobody is asked without a reason, so at rest nothing
//! happens here.
//!
//! **A stuck app stays connected.** What it doesn't read waits in its socket. That has little room, and an app whose socket is
//! full is cut off, with everything that wasn't saved. A few seconds of moving the pointer over a frozen window are enough for
//! that. So input is counted, and a question after every hundred parcels of it says how much the app has read. If too much
//! waits, the app misses moves, and later also clicks and keys. It hears of the next ones once it has caught up.
//!
//! Older apps are behind a program that answers for them ([`crate::thirdparty`]), so nobody knows how they are.

use std::time::Duration;

use smithay::{
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{Resource, backend::ClientId, protocol::wl_surface::WlSurface},
    },
    utils::SERIAL_COUNTER,
    wayland::shell::xdg::ShellClient,
};

use crate::{notice::Notice, state::State, wm::WindowId};

/// How long an app may be busy with something else. Windows has the same five seconds.
const PATIENCE: Duration = Duration::from_secs(5);

/// Input that goes out in one turn of the loop travels as one parcel, and what fills the socket is mostly the wrapping. So
/// parcels are counted. One has no more than so many events in it.
const IN_ONE: u32 = 8;
/// After so many parcels, an app is asked how far it is.
const OFTEN: u32 = 100;
/// So many may wait for an app before it misses moves of the pointer. At a thousand in a second, that is a third of a second.
const MOST_MOVES: u32 = 300;
/// And so many before it misses clicks and keys as well. The usual 208 KB of a socket have room for a few more.
const MOST: u32 = 360;

/// What the title of a window says when its app is late.
pub const LATE: &str = " (Not responding)";

#[derive(Debug)]
pub struct Answers {
    /// Those that somebody uses.
    apps: Vec<App>,
    /// Only tests have less of it.
    pub patience: Duration,
}

impl Default for Answers {
    fn default() -> Answers {
        Answers {
            apps: Vec::new(),
            patience: PATIENCE,
        }
    }
}

#[derive(Debug)]
struct App {
    id: ClientId,
    shell: ShellClient,
    /// Parcels that it hasn't said to have read.
    waiting: u32,
    /// The turn of the loop in which the last one goes out, and how many events it has.
    last: (u64, u32),
    /// It was asked and hasn't answered. This much was waiting then.
    asked: Option<u32>,
    deadline: Option<RegistrationToken>,
    silent: bool,
    /// Somebody wants to close this window of it.
    closes: Option<WindowId>,
}

impl App {
    fn ask(&mut self) {
        if self.asked.is_none() && self.shell.send_ping(SERIAL_COUNTER.next_serial()).is_ok() {
            self.asked = Some(self.waiting);
        }
    }
}

impl State {
    /// What is known about the app behind a surface. `None` for what isn't an app with windows.
    fn app_behind(&mut self, surface: &WlSurface) -> Option<&mut App> {
        let id = surface.client()?.id();
        if let Some(at) = self.answers.apps.iter().position(|app| app.id == id) {
            return self.answers.apps.get_mut(at);
        }
        let of_it = |window: &WindowId| {
            let toplevel = self.windows.toplevel(*window)?;
            (toplevel.wl_surface().client()?.id() == id).then(|| toplevel.client())
        };
        let mut windows = self.windows.wm.windows().map(|info| info.id);
        let shell = windows.find_map(|window| of_it(&window))?;
        self.answers.apps.retain(|app| app.shell.alive());
        self.answers.apps.push(App {
            id,
            shell,
            waiting: 0,
            last: (0, 0),
            asked: None,
            deadline: None,
            silent: false,
            closes: None,
        });
        self.answers.apps.last_mut()
    }

    /// Counts input that is about to go to a surface. `false` if its app has too much of it already.
    pub(crate) fn has_room(&mut self, surface: &WlSurface, moves: bool) -> bool {
        let turn = self.stats.wakeups;
        let Some(app) = self.app_behind(surface) else {
            return true;
        };
        if app.last.0 == turn && app.last.1 < IN_ONE {
            app.last.1 += 1;
            return true;
        }
        if app.waiting >= if moves { MOST_MOVES } else { MOST } {
            return false;
        }
        app.last = (turn, 1);
        app.waiting += 1;
        if app.waiting.is_multiple_of(OFTEN) {
            app.ask();
        }
        true
    }

    /// Asks the app behind a window for a sign of life, because somebody has just used the window.
    pub(crate) fn ask_for_answer(&mut self, id: WindowId) {
        let Some(surface) = self.windows.surface(id) else {
            return;
        };
        let Some(app) = self.app_behind(&surface) else {
            return;
        };
        app.ask();
        if app.asked.is_none() || app.deadline.is_some() || app.silent {
            return;
        }
        let late = app.id.clone();
        let timer = Timer::from_duration(self.answers.patience);
        let deadline = self.loop_handle.insert_source(timer, move |_, _, state| {
            state.is_late(&late);
            TimeoutAction::Drop
        });
        match (deadline, self.app_behind(&surface)) {
            (Ok(deadline), Some(app)) => app.deadline = Some(deadline),
            (Ok(deadline), None) => self.loop_handle.remove(deadline),
            (Err(error), _) => tracing::warn!("Nobody will notice if an app hangs: {error}"),
        }
    }

    /// Asks the app to close a window. If the app is late, or doesn't answer this, somebody has to end it.
    pub fn close_window(&mut self, id: WindowId) {
        if self.is_silent(id) {
            return self.tell(Notice::WantsEnd(id));
        }
        let Some(toplevel) = self.windows.toplevel(id) else {
            return;
        };
        let surface = toplevel.wl_surface().clone();
        toplevel.send_close();
        self.ask_for_answer(id);
        if let Some(app) = self.app_behind(&surface) {
            app.closes = Some(id);
        }
    }

    pub(crate) fn has_answered(&mut self, shell: &ShellClient) {
        let mut apps = self.answers.apps.iter_mut();
        let Some(app) = apps.find(|app| app.shell == *shell) else {
            return;
        };
        app.waiting -= app.asked.take().unwrap_or(0).min(app.waiting);
        app.closes = None;
        if app.waiting >= OFTEN {
            // More has come since that question.
            app.ask();
        }
        let (deadline, was_silent) = (app.deadline.take(), std::mem::take(&mut app.silent));
        let id = app.id.clone();
        if let Some(deadline) = deadline {
            self.loop_handle.remove(deadline);
        }
        if was_silent {
            self.mark(&id, false);
        }
    }

    fn is_late(&mut self, id: &ClientId) {
        let Some(app) = self.answers.apps.iter_mut().find(|app| app.id == *id) else {
            return;
        };
        (app.deadline, app.silent) = (None, true);
        let closes = app.closes.take();
        self.mark(id, true);
        if let Some(window) = closes.filter(|window| self.is_silent(*window)) {
            self.tell(Notice::WantsEnd(window));
        }
    }

    fn is_silent(&self, id: WindowId) -> bool {
        self.windows.wm.info(id).is_some_and(|info| info.silent)
    }

    /// Says so in the titles of all windows of an app.
    fn mark(&mut self, app: &ClientId, silent: bool) {
        let windows: Vec<WindowId> = self.windows.wm.windows().map(|info| info.id).collect();
        for id in windows {
            let client = self
                .windows
                .surface(id)
                .and_then(|surface| surface.client());
            if client.is_some_and(|client| client.id() == *app) {
                self.windows.wm.set_silent(id, silent);
            }
        }
        self.windows_changed();
    }
}
