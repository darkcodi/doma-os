//! Waiting for the next desktop, while the last one is being replaced.

use std::{
    sync::{Mutex, PoisonError, mpsc},
    time::Duration,
};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{self, WlRegistry},
};

/// A desktop that takes longer than this doesn't come any more.
const PATIENCE: Duration = Duration::from_secs(60);
/// It can crash while it starts, and the session manager then starts the one before.
const ATTEMPTS: usize = 20;

/// Whoever waits hears here that this program should end.
static WAITING: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);

/// Waits until another desktop answers. False if there won't be one, because the session is over.
pub(super) fn is_there() -> bool {
    let (say, heard) = mpsc::channel();
    let waiting = |who| *WAITING.lock().unwrap_or_else(PoisonError::into_inner) = who;
    waiting(Some(say.clone()));
    // A connection waits in line until somebody takes it, and nothing can interrupt that. So another thread does it.
    std::thread::spawn(move || {
        let answered = (0..ATTEMPTS).any(|_| {
            // Without a socket, nobody listens and nobody will.
            super::connect().is_ok_and(|conn| registry_queue_init::<Nobody>(&conn).is_ok())
        });
        let _ = say.send(answered);
    });
    let answered = heard.recv_timeout(PATIENCE).unwrap_or(false);
    waiting(None);
    answered
}

/// This program was told to end.
pub(super) fn give_up() {
    if let Some(waiting) = &*WAITING.lock().unwrap_or_else(PoisonError::into_inner) {
        let _ = waiting.send(false);
    }
}

struct Nobody;

impl Dispatch<WlRegistry, GlobalListContents> for Nobody {
    fn event(
        _: &mut Nobody,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Nobody>,
    ) {
    }
}
