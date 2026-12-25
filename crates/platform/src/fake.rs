//! What all fakes have in common: they can answer late, refuse, or never answer at all.
//!
//! A fake keeps its state in memory and never touches the computer. It isn't only for tests: a virtual screen shows it, too.

use crate::client::PATIENCE;
use crate::{Error, Result};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;

/// Decides about the next requests to a fake. Each instruction counts for one request, in the order they were given.
/// Without any, the fake does what it is asked to.
#[derive(Debug, Clone, Default)]
pub struct Script(Arc<Mutex<Lines>>);

#[derive(Debug, Default)]
struct Lines {
    next: VecDeque<Next>,
    calls: Vec<String>,
}

#[derive(Debug)]
enum Next {
    Fail(Error),
    Wait(watch::Receiver<bool>),
    Never,
}

/// Holds back one answer until it is opened or dropped.
#[derive(Debug)]
pub struct Gate(watch::Sender<bool>);

impl Gate {
    /// Lets the request go on.
    pub fn open(self) {}
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

impl Script {
    /// The next request fails, because the account isn't allowed to do this.
    pub fn deny(&self) {
        self.fail(Error::Denied(
            "Your account isn't allowed to do this.".into(),
        ));
    }

    /// The next request fails with this.
    pub fn fail(&self, error: Error) {
        self.lines().next.push_back(Next::Fail(error));
    }

    /// The next request waits until the gate is opened.
    pub fn hold(&self) -> Gate {
        let (gate, waiting) = watch::channel(false);
        self.lines().next.push_back(Next::Wait(waiting));
        Gate(gate)
    }

    /// The next request gets no answer. It ends when its deadline has passed.
    pub fn never(&self) {
        self.lines().next.push_back(Next::Never);
    }

    /// Every request so far, such as `join password:Home`.
    pub fn calls(&self) -> Vec<String> {
        self.lines().calls.clone()
    }

    fn lines(&self) -> MutexGuard<'_, Lines> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The state of a fake and its script.
#[derive(Debug)]
pub(crate) struct Stage<S> {
    pub state: watch::Sender<S>,
    pub script: Script,
    pub patience: Duration,
}

impl<S: Default + PartialEq> Stage<S> {
    pub fn new(state: S) -> Stage<S> {
        Stage {
            state: watch::Sender::new(state),
            script: Script::default(),
            patience: PATIENCE,
        }
    }

    /// Changes the state. Nobody is woken if it stays the same.
    pub fn change(&self, change: impl FnOnce(&mut S))
    where
        S: Clone,
    {
        self.state.send_if_modified(|state| {
            let before = state.clone();
            change(state);
            *state != before
        });
    }

    /// Notes a request and does what the script says.
    pub async fn turn(&self, call: String) -> Result<()> {
        let next = {
            let mut lines = self.script.lines();
            lines.calls.push(call);
            lines.next.pop_front()
        };
        match next {
            None => Ok(()),
            Some(Next::Fail(error)) => Err(error),
            Some(Next::Wait(mut gate)) => {
                // An error means that the gate is gone, which opens it, too.
                let _ = gate.wait_for(|open| *open).await;
                Ok(())
            }
            Some(Next::Never) => {
                tokio::time::sleep(self.patience).await;
                Err(Error::Timeout("The fake gave no answer.".into()))
            }
        }
    }
}
