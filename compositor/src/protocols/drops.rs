//! What an app in a room gets of something that is dragged over it: nothing yet. What is dropped there is for it.
//!
//! Some apps look into what is dragged as soon as it is above them, and take nothing if they can't. So whoever rests above such a
//! window for a moment has let it look. Whoever only passes by hasn't.

use std::{
    os::fd::OwnedFd,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use smithay::{
    input::dnd::{DndAction, Source, SourceMetadata},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Client, Resource},
    },
    utils::IsAlive,
};

use crate::{clients, seat::Under, state::State};

/// Resting for so long above a window is no passing by. Qt gives up reading after a second.
const RESTS: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
struct Held {
    /// The app below the pointer has to wait.
    waits: bool,
    reads: Vec<(String, OwnedFd)>,
}

/// Something dragged, whose data waits until the app below may have it.
#[derive(Debug)]
pub(super) struct Guarded<S>(Arc<Inner<S>>);

#[derive(Debug)]
struct Inner<S> {
    source: S,
    held: Mutex<Held>,
}

impl<S: Source> Guarded<S> {
    pub fn new(source: S) -> (Guarded<S>, Drag) {
        let inner = Arc::new(Inner {
            source,
            held: Mutex::default(),
        });
        let drag = Drag {
            source: inner.clone(),
            over: None,
            turn: 0,
        };
        (Guarded(inner), drag)
    }
}

trait Holds: Send + Sync {
    /// Another app is below the pointer. `waits`: it is in a room.
    fn moved(&self, waits: bool);
    /// The app may have all that it has asked for, and what it asks for later.
    fn release(&self);
}

impl<S: Source> Holds for Inner<S> {
    fn moved(&self, waits: bool) {
        // What the last one wanted to read is closed with this.
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Held {
            waits,
            reads: Vec::new(),
        };
    }

    fn release(&self) {
        let held = std::mem::take(&mut *self.held.lock().unwrap_or_else(PoisonError::into_inner));
        for (form, to) in held.reads {
            self.source.send(&form, to);
        }
    }
}

impl<S: Source> IsAlive for Guarded<S> {
    fn alive(&self) -> bool {
        self.0.source.alive()
    }
}

impl<S: Source> Source for Guarded<S> {
    fn is_client_local(&self, target: &dyn std::any::Any) -> bool {
        self.0.source.is_client_local(target)
    }
    fn metadata(&self) -> Option<SourceMetadata> {
        self.0.source.metadata()
    }
    fn accepted(&self, form: Option<String>) {
        self.0.source.accepted(form);
    }
    fn choose_action(&self, action: DndAction) {
        self.0.source.choose_action(action);
    }
    fn send(&self, form: &str, to: OwnedFd) {
        let mut held = self.0.held.lock().unwrap_or_else(PoisonError::into_inner);
        if !held.waits {
            drop(held);
            self.0.source.send(form, to);
        } else if held.reads.len() < 32 {
            held.reads.push((form.to_owned(), to));
        }
    }
    fn drop_performed(&self) {
        self.0.source.drop_performed();
        self.0.release();
    }
    fn cancel(&self) {
        self.0.moved(true);
        self.0.source.cancel();
    }
    fn finished(&self) {
        self.0.source.finished();
    }
}

/// The compositor's side of a drag.
pub(crate) struct Drag {
    source: Arc<dyn Holds>,
    /// The app below the pointer or the finger, if there is one.
    over: Option<Client>,
    /// Counts the apps that it was above.
    turn: u64,
}

impl std::fmt::Debug for Drag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drag").field("over", &self.over).finish()
    }
}

impl State {
    /// While something is dragged, looks whose window is below it now. Before the apps can answer to that.
    pub(crate) fn follow_drag(&mut self) {
        if self.protocols.drag.is_none() {
            return;
        }
        let at = match self.seat.touch().is_grabbed() {
            true => self.seat.finger_location(),
            false => self.seat.pointer_location(),
        };
        let below = match self.under(at) {
            Under::Surface { surface, .. } => surface.client(),
            _ => None,
        };
        let Some(drag) = &mut self.protocols.drag else {
            return;
        };
        if drag.over == below {
            return;
        }
        let waits = below.as_ref().is_some_and(clients::is_sandboxed);
        drag.source.moved(waits);
        drag.over = below;
        drag.turn += 1;
        if !waits {
            return;
        }
        let turn = drag.turn;
        let timer = Timer::from_duration(RESTS);
        let rests = self.loop_handle.insert_source(timer, move |_, (), state| {
            if let Some(drag) = &state.protocols.drag
                && drag.turn == turn
            {
                drag.source.release();
            }
            TimeoutAction::Drop
        });
        if let Err(error) = rests {
            tracing::warn!("An app can only look at what is dropped: {error}");
        }
    }
}
