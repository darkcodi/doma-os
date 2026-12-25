//! `ext_idle_notify_v1` and `zwp_idle_inhibit_manager_v1`: when nobody touches the computer, and videos that keep it awake.
//!
//! Whoever wants to dim or lock the screen says how long to wait. That is the only timer, and it exists only while somebody
//! asked for it. A window that keeps the computer awake counts for as long as it shows.

use smithay::{
    reexports::{
        calloop::LoopHandle,
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::IsAlive,
    wayland::{
        compositor::get_parent,
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
    },
};

use crate::state::State;

pub struct Idle {
    notifier: IdleNotifierState<State>,
    _inhibit: IdleInhibitManagerState,
    /// Surfaces that keep the computer awake, whether they show or not.
    awake: Vec<WlSurface>,
}

impl std::fmt::Debug for Idle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Idle")
            .field("awake", &self.awake)
            .finish_non_exhaustive()
    }
}

impl Idle {
    pub(super) fn new(display: &DisplayHandle, event_loop: &LoopHandle<'static, State>) -> Self {
        Idle {
            notifier: IdleNotifierState::new(display, event_loop.clone()),
            _inhibit: IdleInhibitManagerState::new::<State>(display),
            awake: Vec::new(),
        }
    }
}

impl State {
    pub(super) fn somebody_is_here(&mut self) {
        let seat = self.seat.handle().clone();
        self.thirdparty.idle.notifier.notify_activity(&seat);
    }

    /// Whether something on the screen keeps the computer awake, such as a video.
    pub fn is_kept_awake(&mut self) -> bool {
        self.thirdparty.idle.notifier.is_inhibited()
    }

    /// Windows come and go, and so does what they ask for.
    pub(super) fn review_idle(&mut self) {
        let idle = &mut self.thirdparty.idle;
        idle.awake.retain(IsAlive::alive);
        let awake = if self.thirdparty.idle.awake.is_empty() || self.is_covered() {
            false
        } else {
            let shown: Vec<WlSurface> = self
                .items()
                .iter()
                .flat_map(|item| {
                    let popups = item.popups();
                    let popups = popups.iter().map(|(popup, _)| popup.wl_surface().clone());
                    popups
                        .chain(item.root().map(|(root, _)| root))
                        .collect::<Vec<_>>()
                })
                .collect();
            self.thirdparty.idle.awake.iter().any(|surface| {
                let mut root = surface.clone();
                while let Some(parent) = get_parent(&root) {
                    root = parent;
                }
                shown.contains(&root)
            })
        };
        self.thirdparty.idle.notifier.set_is_inhibited(awake);
    }
}

impl IdleNotifierHandler for State {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.thirdparty.idle.notifier
    }
}

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        self.thirdparty.idle.awake.push(surface);
        self.review_idle();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        // Only one of them, because a surface can have several.
        let awake = &mut self.thirdparty.idle.awake;
        if let Some(index) = awake.iter().position(|other| *other == surface) {
            awake.remove(index);
        }
        self.review_idle();
    }
}
