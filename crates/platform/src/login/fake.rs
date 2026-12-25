//! A session that exists only in memory.

use super::{Before, Event, Events, Held, Hold, Leave, Login, LoginState, words};
use crate::Result;
use crate::fake::{Script, Stage};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{broadcast, watch};

/// A session on screen, on a computer with an open lid. It never really sleeps or restarts.
#[derive(Debug)]
pub struct FakeLogin {
    stage: Stage<LoginState>,
    events: broadcast::Sender<Event>,
    /// Counts who holds the computer back.
    sleep: watch::Sender<()>,
    shutdown: watch::Sender<()>,
    more: Arc<Mutex<More>>,
}

#[derive(Debug, Default)]
struct More {
    /// A program that asks to wait, and why.
    in_the_way: Option<(String, String)>,
    cannot_sleep: bool,
    left: Option<Leave>,
}

impl Default for FakeLogin {
    fn default() -> FakeLogin {
        FakeLogin::new()
    }
}

impl FakeLogin {
    pub fn new() -> FakeLogin {
        FakeLogin {
            stage: Stage::new(LoginState {
                available: true,
                active: true,
                ..LoginState::default()
            }),
            events: broadcast::channel(64).0,
            sleep: watch::Sender::new(()),
            shutdown: watch::Sender::new(()),
            more: Arc::default(),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeLogin {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    pub fn close_lid(&self, closed: bool) {
        self.stage.change(|state| state.lid_closed = closed);
    }

    /// Something happens that Doma didn't ask for.
    pub fn event(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Another program asks the computer not to sleep, restart or shut down. `None`: not any more.
    pub fn in_the_way(&self, who_and_why: Option<(&str, &str)>) {
        self.more().in_the_way = who_and_why.map(|(who, why)| (who.to_owned(), why.to_owned()));
    }

    pub fn cannot_sleep(&self) {
        self.more().cannot_sleep = true;
    }

    /// What the computer has done: slept, restarted or shut down, once nobody held it back any more.
    pub fn left(&self) -> Option<Leave> {
        self.more().left
    }

    /// The computer wakes up.
    pub fn wake(&self) {
        self.more().left = None;
        self.event(Event::Woke);
    }

    /// The service stops. Every request fails.
    pub fn stop(&self) {
        self.stage.change(|state| *state = LoginState::default());
    }

    pub fn start(&self) {
        self.stage.change(|state| {
            state.available = true;
            state.active = true;
        });
    }

    fn more(&self) -> MutexGuard<'_, More> {
        self.more.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ready(&self) -> Result<()> {
        match self.stage.state.borrow().available {
            true => Ok(()),
            false => Err(words::missing()),
        }
    }
}

#[async_trait::async_trait]
impl Login for FakeLogin {
    fn state(&self) -> watch::Receiver<LoginState> {
        self.stage.state.subscribe()
    }

    fn events(&self) -> Events {
        Events(self.events.subscribe())
    }

    async fn hold(&self, before: Before, _why: &str) -> Result<Hold> {
        self.ready()?;
        self.stage.turn(format!("hold {before:?}")).await?;
        let held = match before {
            Before::Sleep => &self.sleep,
            Before::ShutDown => &self.shutdown,
        };
        Ok(Hold {
            _held: Held::Fake(held.subscribe()),
        })
    }

    async fn may(&self, leave: Leave) -> Result<()> {
        self.ready()?;
        let more = self.more();
        if let Some((who, why)) = &more.in_the_way {
            return Err(words::in_the_way(who, why));
        }
        match leave == Leave::Sleep && more.cannot_sleep {
            true => Err(words::cannot(leave)),
            false => Ok(()),
        }
    }

    async fn leave(&self, leave: Leave, anyway: bool) -> Result<()> {
        self.ready()?;
        if !anyway {
            self.may(leave).await?;
        }
        self.stage.turn(leave.verb().into()).await?;
        let (event, held) = match leave {
            Leave::Sleep => (Event::SleepComing, self.sleep.clone()),
            _ => (Event::ShuttingDown, self.shutdown.clone()),
        };
        self.event(event);
        let more = Arc::clone(&self.more);
        tokio::spawn(async move {
            held.closed().await;
            more.lock().unwrap_or_else(|e| e.into_inner()).left = Some(leave);
        });
        Ok(())
    }

    async fn set_locked(&self, locked: bool) -> Result<()> {
        self.ready()?;
        self.stage.turn(format!("set-locked {locked}")).await?;
        self.stage.change(|state| state.locked = locked);
        Ok(())
    }

    async fn set_idle(&self, idle: bool) -> Result<()> {
        self.ready()?;
        self.stage.turn(format!("set-idle {idle}")).await?;
        self.stage.change(|state| state.idle = idle);
        Ok(())
    }
}
