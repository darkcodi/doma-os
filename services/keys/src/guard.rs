//! Everything about the guard: who is at a socket, what `doma-key-look` says, asking the owner, and the log.
//!
//! The guard is another service, on the system bus, and it can be replaced or start again at any time. So each call here ends after a while,
//! and whoever can't be asked says no.

use doma_guard::{Answer, Entry, Grant, Guard, Kind, Question, Verdict, Who};
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;

/// For everything that nobody has to think about.
const PATIENCE: Duration = Duration::from_secs(5);
/// While the guard starts again, such as after an update.
const COMES_BACK: Duration = Duration::from_secs(3);
/// A question is open for 5 minutes at most, and the guard says so itself.
const ASKED: Duration = Duration::from_secs(6 * 60);

/// Callers wait here, so call it from a thread and never from a task.
pub struct Asks {
    runtime: Handle,
    guard: Mutex<Option<Guard>>,
    /// The last time that somebody asked, it wasn't there.
    is_away: AtomicBool,
}

impl Asks {
    pub fn new(runtime: Handle) -> Asks {
        Asks {
            runtime,
            guard: Mutex::default(),
            is_away: AtomicBool::new(false),
        }
    }

    /// With a connection that is there already, for tests.
    pub fn of(runtime: Handle, guard: Guard) -> Asks {
        Asks {
            runtime,
            guard: Mutex::new(Some(guard)),
            is_away: AtomicBool::new(false),
        }
    }

    /// The connection, which stays open. Another one if the bus has closed it.
    pub async fn guard(&self) -> Result<Guard, String> {
        let known = {
            let known = self.guard.lock().unwrap_or_else(PoisonError::into_inner);
            known.clone()
        };
        if let Some(guard) = known {
            return Ok(guard);
        }
        let guard = Guard::system().await.map_err(|e| e.to_string())?;
        *self.guard.lock().unwrap_or_else(PoisonError::into_inner) = Some(guard.clone());
        Ok(guard)
    }

    fn ask_it<T>(
        &self,
        patience: Duration,
        call: impl AsyncFn(Guard) -> Result<T, doma_bus::Error>,
    ) -> Result<T, String> {
        let begun = std::time::Instant::now();
        let once = async || {
            let answer = call(self.guard().await?).await;
            answer.map_err(|error| {
                if let doma_bus::Error::Bus(_) = error {
                    // The next one gets a connection that works.
                    *self.guard.lock().unwrap_or_else(PoisonError::into_inner) = None;
                }
                error.to_string()
            })
        };
        let all = async {
            loop {
                match once().await {
                    Err(_) if begun.elapsed() < COMES_BACK && self.has_no_name().await => {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    answer => return answer,
                }
            }
        };
        let done = self
            .runtime
            .block_on(async { tokio::time::timeout(patience, all).await });
        done.unwrap_or_else(|_| Err("The guard doesn't answer.".into()))
    }

    /// Without it, nobody is anybody, and nobody can be asked.
    pub fn is_away(&self) -> bool {
        self.is_away.load(Ordering::Relaxed)
    }

    /// Nobody has it on the bus right now.
    async fn has_no_name(&self) -> bool {
        let Ok(guard) = self.guard().await else {
            return true;
        };
        let bus = guard.proxy().inner().connection().clone();
        let Ok(known) = zbus::fdo::DBusProxy::new(&bus).await else {
            return true;
        };
        let name = doma_bus::GUARD.bus.try_into();
        match name {
            Ok(name) => !known.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        }
    }

    /// `None` if it has ended, or nobody can tell.
    pub fn who(&self, process: &Arc<OwnedFd>) -> Option<Who> {
        let who = self.ask_it(PATIENCE, async |guard| {
            match guard.who(process.as_ref()).await {
                // It has ended. That says nothing about the guard.
                Err(doma_bus::Error::NotFound(_)) => Ok(None),
                who => who.map(Some),
            }
        });
        self.is_away.store(who.is_err(), Ordering::Relaxed);
        who.inspect_err(|e| tracing::warn!("Nobody knows who that is: {e}"))
            .ok()
            .flatten()
    }

    pub fn look(&self, process: &Arc<OwnedFd>) -> Option<String> {
        let said = self.ask_it(PATIENCE, async |guard| guard.look(process.as_ref()).await);
        said.ok()
    }

    /// Waits for the owner. The guard writes down what came of it.
    pub fn ask(&self, question: &Question, process: Option<&Arc<OwnedFd>>) -> Answer {
        let Some(process) = process else {
            return Answer::NotAllowed;
        };
        let ask = async |guard: Guard| guard.ask(question, process.as_ref()).await;
        match self.ask_it(ASKED, ask) {
            Ok(Verdict { answer, .. }) => answer,
            Err(e) => {
                tracing::warn!("The owner can't be asked: {e}");
                Answer::Nobody
            }
        }
    }

    /// Without the guard, there is no log. What was done is done.
    pub fn write(&self, line: &Entry) {
        if let Err(e) = self.ask_it(PATIENCE, async |guard| guard.write(line).await) {
            tracing::warn!("A line for the log is lost: {e}");
        }
    }

    /// What is allowed right now with a key.
    pub fn allowed(&self) -> Result<Vec<Grant>, String> {
        let mut allowed = self.ask_it(PATIENCE, async |guard| guard.allowed().await)?;
        allowed.retain(|grant| grant.kind == Kind::Key);
        Ok(allowed)
    }

    pub fn take_back(&self, id: u64) -> Result<(), String> {
        self.ask_it(PATIENCE, async |guard| guard.take_back(id).await)
    }
}
