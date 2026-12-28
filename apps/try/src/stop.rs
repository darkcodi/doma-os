//! A way to stop something that takes a while, from another thread.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

type Then = Box<dyn FnOnce() + Send>;

/// Clones belong to the same one.
#[derive(Clone, Default)]
pub struct Stop(Arc<(Mutex<State>, Condvar)>);

#[derive(Default)]
struct State {
    stopped: bool,
    then: Vec<Then>,
}

impl Stop {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn now(&self) {
        let then = {
            let mut state = self.state();
            state.stopped = true;
            std::mem::take(&mut state.then)
        };
        self.0.1.notify_all();
        then.into_iter().for_each(|then| then());
    }

    pub fn is_stopped(&self) -> bool {
        self.state().stopped
    }

    /// Does this once it is stopped, on the thread that stops it.
    pub fn then(&self, then: impl FnOnce() + Send + 'static) {
        let mut state = self.state();
        if !state.stopped {
            state.then.push(Box::new(then));
            return;
        }
        drop(state);
        then();
    }

    /// Waits so long. `false`, and at once, if it was stopped.
    pub fn pause(&self, time: Duration) -> bool {
        let waited = self
            .0
            .1
            .wait_timeout_while(self.state(), time, |state| !state.stopped);
        !waited.unwrap_or_else(PoisonError::into_inner).0.stopped
    }
}
