//! The lock: `ext_session_lock_v1`, and what the session manager asks for.
//!
//! ```text
//!           "lock", or a program locks          the cover is on every display
//!    open ─────────────────────────────► covered ─────────────────────────► locked
//!      ▲                                    ▲                                  │
//!      │                                    │ a lock screen asks               │ the lock screen is gone
//!      │                                    └────────────── abandoned ◄────────┘
//!      └─────────────────────────────── a sign-in on the lock screen
//! ```
//!
//! While nobody is there, a session can also show only a picture, and that is `picture`:
//!
//! ```text
//!           nobody is there               time for the password, or somebody locks
//!    open ─────────────────► picture ─────────────────────────────────────────────► covered, or locked if a lock screen is there
//!      ▲                        │
//!      └────────────────────────┘
//!           somebody is there
//! ```
//!
//! **Only one thing opens a locked session: the lock screen that holds the lock unlocks it.** Not its end, not a crash, not a second
//! program, not the session manager and not a new compositor, which starts `abandoned` if the old one wasn't open.
//!
//! What the state means is in [`LockState`]. Covering is done in [`crate::cover`], and nothing of the session gets into a
//! picture from that moment on.

use std::time::Duration;

use doma_desktop::LockState;
use smithay::{
    output::Output,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
        wayland_server::{DisplayHandle, Resource, protocol::wl_output::WlOutput},
    },
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};

use crate::{clients, displays, state::State};

/// A display that can't draw, because it is switched off or being unplugged, counts as covered after this.
const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(super) struct Lock {
    protocol: Option<SessionLockManagerState>,
    pub state: LockState,
    /// The one process that may lock and unlock. Before the session manager has said which, any part of the desktop may.
    pub screen: Option<u32>,
    /// It may lock, and hears so once nothing of the session is visible any more.
    asking: Option<Asking>,
    /// Others that asked. The session manager may be about to say that one of them is the lock screen: that comes on another
    /// socket, so either can arrive first.
    waiting: Vec<SessionLocker>,
    /// The session showed only a picture and is open again, and nobody has locked it since. The lock screen that was started for
    /// the picture may just now have got as far as asking.
    picture_is_over: bool,
    /// Who can unlock.
    holder: Option<ExtSessionLockV1>,
    surfaces: Vec<(Output, LockSurface)>,
}

#[derive(Debug)]
struct Asking {
    locker: SessionLocker,
    /// Where to return to if it changes its mind.
    before: LockState,
    late: Option<RegistrationToken>,
}

pub(super) fn announce(display: &DisplayHandle, locked: bool) -> Lock {
    Lock {
        protocol: Some(SessionLockManagerState::new::<State, _>(
            display,
            clients::is_part,
        )),
        // Nobody has locked it here. The compositor before this one said that it was.
        state: if locked {
            LockState::Abandoned
        } else {
            LockState::Open
        },
        ..Lock::default()
    }
}

impl Default for Lock {
    fn default() -> Self {
        Lock {
            protocol: None,
            state: LockState::Open,
            screen: None,
            asking: None,
            waiting: Vec::new(),
            picture_is_over: false,
            holder: None,
            surfaces: Vec::new(),
        }
    }
}

fn process(lock: &ExtSessionLockV1) -> Option<u32> {
    clients::pid(&lock.client()?)?.try_into().ok()
}

impl Lock {
    /// Whether this lock has a say in what covers the session.
    fn counts(&self, lock: &ExtSessionLockV1) -> bool {
        let asking = self.asking.as_ref();
        self.holder.as_ref() == Some(lock)
            || asking.is_some_and(|asking| asking.locker.ext_session_lock() == lock)
    }
}

impl State {
    /// The one place where the state changes. Everybody hears of it at once: if this compositor dies in the next moment, the
    /// session manager must know that the session was covered.
    fn set_lock_state(&mut self, state: LockState) {
        if self.desktop.lock.state != state {
            tracing::info!("The session is {state:?} now");
            self.desktop.lock.picture_is_over =
                (self.desktop.lock.state, state) == (LockState::Picture, LockState::Open);
            self.desktop.lock.state = state;
            self.tell_lock_state();
            match state {
                LockState::Covered | LockState::Abandoned => self.expect_lock_screen(),
                LockState::Open => {
                    self.forget_lock_screen();
                    self.stop_waiting_for_lock_screen(true);
                    self.needs_no_lock_screen();
                }
                LockState::Picture | LockState::Locked | LockState::Unknown => {}
            }
        }
    }

    /// Covers every display, without waiting for a lock screen. The picture is in front, because whoever locks the session is about to
    /// go. If it is locked already, nothing changes. For the session manager.
    pub(super) fn lock_session(&mut self) {
        if self.desktop.lock.state == LockState::Picture {
            self.somebody_leaves();
            return self.lock_behind_picture();
        }
        if self.desktop.lock.state == LockState::Open {
            self.somebody_leaves();
            // Said before it is seen.
            self.set_lock_state(LockState::Covered);
            self.cover();
        } else if let Some(asking) = &mut self.desktop.lock.asking
            && asking.before == LockState::Open
        {
            asking.before = LockState::Covered;
        }
    }

    /// A shortcut was pressed. If it locks, that happens before the next key is looked at. The session manager is told as
    /// always, and finds it done.
    pub(crate) fn lock_if_it_does(&mut self, shortcut: &str) {
        if self.desktop.lines.locks(shortcut) {
            self.lock_session();
        }
    }

    /// Nobody is there, and it is time for the picture.
    pub(super) fn show_picture(&mut self) {
        if self.desktop.lock.state == LockState::Open {
            // Said before it is seen, as with the lock.
            self.set_lock_state(LockState::Picture);
            self.cover();
        }
    }

    /// From here on, the picture is that of a locked session. Nothing changes on the displays.
    fn lock_behind_picture(&mut self) {
        let lock = &mut self.desktop.lock;
        if let Some(asking) = &mut lock.asking {
            asking.before = LockState::Covered;
        }
        let state = match lock.holder {
            Some(_) => LockState::Locked,
            None => LockState::Covered,
        };
        self.set_lock_state(state);
    }

    /// Somebody is there again. Does nothing to a session that is locked.
    pub(super) fn end_picture(&mut self) {
        if self.desktop.lock.state != LockState::Picture {
            return;
        }
        let lock = &mut self.desktop.lock;
        lock.surfaces.clear();
        lock.waiting.clear();
        let (holder, asking) = (lock.holder.take(), lock.asking.take());
        // Before the lock screen hears anything, for the same reason as in `unlock`.
        self.set_lock_state(LockState::Open);
        if let Some(holder) = holder {
            holder.finished();
        }
        if let Some(asking) = asking {
            // Dropping the rest of it says that it is over.
            self.disarm(asking.late);
        }
        self.uncover();
    }

    /// From now on, only this process is the lock screen.
    pub(super) fn name_lock_screen(&mut self, pid: u32) {
        self.lock_screen_lives();
        let lock = &mut self.desktop.lock;
        lock.screen = Some(pid);
        let mut others = false;
        if let Some(holder) = lock.holder.take_if(|holder| process(holder) != Some(pid)) {
            holder.finished();
            others = true;
        }
        let is_other = |asking: &mut Asking| process(asking.locker.ext_session_lock()) != Some(pid);
        if let Some(asking) = lock.asking.take_if(is_other) {
            // Dropping the rest of it says no.
            self.disarm(asking.late);
            others = true;
        }
        if others {
            tracing::warn!("Another program had locked the session. The lock screen takes over.");
            self.show_lock_surfaces();
            self.set_lock_state(LockState::Covered);
        }
        let waiting = std::mem::take(&mut self.desktop.lock.waiting);
        for locker in waiting {
            if process(locker.ext_session_lock()) == Some(pid)
                && locker.ext_session_lock().is_alive()
                && !self.desktop.lock.picture_is_over
            {
                self.let_lock(locker);
            }
        }
        self.expect_the_lock_screen_to_lock();
    }

    /// One that only just runs, or whose connection is gone, has to ask for the lock.
    fn expect_the_lock_screen_to_lock(&mut self) {
        let lock = &self.desktop.lock;
        if lock.holder.is_none() && lock.asking.is_none() {
            self.expect_sign_of_life();
        }
    }

    /// This one is the lock screen. The session is covered at once, and it hears so once that is on every display.
    fn let_lock(&mut self, locker: SessionLocker) {
        self.lock_screen_lives();
        let before = self.desktop.lock.state;
        let timer = Timer::from_duration(PATIENCE);
        let late = self.loop_handle.insert_source(timer, |_, _, state| {
            if let Some(asking) = &mut state.desktop.lock.asking {
                asking.late = None;
            }
            state.finish_locking();
            TimeoutAction::Drop
        });
        self.desktop.lock.asking = Some(Asking {
            locker,
            before,
            late: late.ok(),
        });
        self.desktop.lock.waiting.clear();
        if before != LockState::Picture {
            self.set_lock_state(LockState::Covered);
        }
        self.cover();
        self.show_lock_surfaces();
    }

    fn disarm(&mut self, timer: Option<RegistrationToken>) {
        if let Some(timer) = timer {
            self.loop_handle.remove(timer);
        }
    }

    /// Part of the end of every turn.
    pub(super) fn settle_lock(&mut self) {
        if self.desktop.lock.asking.is_some() && self.is_cover_shown() {
            self.finish_locking();
        }
        self.look_for_lock_screen();
    }

    fn finish_locking(&mut self) {
        let Some(asking) = self.desktop.lock.asking.take() else {
            return;
        };
        self.disarm(asking.late);
        let lock = asking.locker.ext_session_lock().clone();
        // A picture that nobody needs a password for stays that, whoever draws it.
        let is_picture = self.desktop.lock.state == LockState::Picture;
        if !lock.is_alive() {
            if !is_picture {
                self.set_lock_state(LockState::Abandoned);
            }
            return;
        }
        asking.locker.lock();
        self.desktop.lock.holder = Some(lock);
        if !is_picture {
            self.set_lock_state(LockState::Locked);
        }
    }

    /// Lays the pictures of the lock screen over the displays they were made for, and takes those of others away.
    fn show_lock_surfaces(&mut self) {
        let lock = &mut self.desktop.lock;
        lock.surfaces.retain(|(_, surface)| surface.alive());
        let own: Vec<_> = lock
            .surfaces
            .iter()
            .filter(|(_, surface)| lock.counts(surface.ext_session_lock()))
            .map(|(output, surface)| (output.clone(), surface.wl_surface().clone()))
            .collect();
        self.clear_cover();
        for (output, surface) in own {
            self.set_cover_surface(&output, surface);
        }
    }

    /// The displays are different, and so is the size of what lies over them.
    pub(super) fn fit_lock_surfaces(&mut self) {
        let displays = &self.displays;
        self.desktop
            .lock
            .surfaces
            .retain(|(output, _)| displays.outputs().any(|other| other == output));
        for (output, surface) in &self.desktop.lock.surfaces {
            fit(output, surface);
            surface.send_configure();
        }
    }

    /// A program is gone. If it was the lock screen, the session stays covered, whatever it was before.
    pub(super) fn lock_screen_may_be_gone(&mut self) {
        let lock = &mut self.desktop.lock;
        lock.waiting
            .retain(|locker| locker.ext_session_lock().is_alive());
        let gone = |asking: &mut Asking| !asking.locker.ext_session_lock().is_alive();
        let asking = lock.asking.take_if(gone);
        let holder = lock.holder.take_if(|holder| !holder.is_alive());
        if asking.is_none() && holder.is_none() {
            return;
        }
        if let Some(asking) = asking {
            self.disarm(asking.late);
        }
        tracing::warn!("The lock screen is gone. The session stays covered.");
        self.desktop
            .lock
            .surfaces
            .retain(|(_, surface)| surface.alive());
        // Without the program there is no picture, but the first touch still ends it.
        if self.desktop.lock.state != LockState::Picture {
            self.set_lock_state(LockState::Abandoned);
        }
        // The session manager starts another one if it has ended. It may also just have stopped reading.
        self.lock_screen_lives();
        self.expect_the_lock_screen_to_lock();
    }
}

fn fit(output: &Output, surface: &LockSurface) {
    let size = displays::geometry(output).size;
    displays::set_scale(surface.wl_surface(), output);
    surface.with_pending_state(|state| {
        state.size = Some((size.w.max(0) as u32, size.h.max(0) as u32).into());
    });
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        let protocol = &mut self.desktop.lock.protocol;
        // Only a program that has seen the announcement can get here.
        protocol.as_mut().expect("announced at the start")
    }

    fn lock(&mut self, locker: SessionLocker) {
        // One that has died is noticed at the end of the turn, and this can be the next one already.
        self.lock_screen_may_be_gone();
        let pid = process(locker.ext_session_lock());
        let lock = &mut self.desktop.lock;
        if lock.holder.is_some() || lock.asking.is_some() {
            // Dropping it says no.
            tracing::warn!("The session is locked already.");
        } else if lock.picture_is_over && (lock.screen.is_none() || lock.screen == pid) {
            // It was started to draw a picture that is gone. Nobody wants to be asked for a password because of that.
            tracing::info!("The lock screen came too late for the picture.");
        } else if lock.screen.is_none() || lock.screen == pid {
            self.let_lock(locker);
        } else {
            lock.waiting.push(locker);
        }
    }

    fn unlock(&mut self) {
        // The protocol lets only the program that locked last get here. It needn't be the lock screen any more.
        if self.desktop.lock.holder.take().is_none() {
            return tracing::warn!("A program that isn't the lock screen tried to unlock.");
        }
        self.desktop.lock.surfaces.clear();
        self.desktop.lock.waiting.clear();
        // Before the lock screen hears anything. Otherwise it could be gone first, and be taken for crashed.
        self.set_lock_state(LockState::Open);
        self.uncover();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(output) = Output::from_resource(&output)
            .filter(|output| self.displays.outputs().any(|other| other == output))
        else {
            return;
        };
        // Smithay sends the size when this returns.
        fit(&output, &surface);
        let own = self.desktop.lock.counts(surface.ext_session_lock());
        let root = surface.wl_surface().clone();
        self.desktop.lock.surfaces.push((output.clone(), surface));
        if own {
            self.set_cover_surface(&output, root);
        }
    }

    /// It gave up before it heard that the session is locked.
    fn lock_destroyed(&mut self, gone: &ExtSessionLockV1) {
        let lock = &mut self.desktop.lock;
        lock.waiting
            .retain(|locker| locker.ext_session_lock() != gone);
        let Some(asking) = lock
            .asking
            .take_if(|asking| asking.locker.ext_session_lock() == gone)
        else {
            return;
        };
        self.disarm(asking.late);
        // Not simply open: that would let any part of the desktop open a session whose lock screen has crashed.
        self.set_lock_state(asking.before);
        if asking.before == LockState::Open {
            self.uncover();
        } else {
            self.show_lock_surfaces();
        }
    }
}
