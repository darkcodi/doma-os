//! What stands between everything in a room and the owner: a copy of the answers, and the way to the service with a question.

use doma_bus::PermissionsProxy;
use doma_permissions::{App, Asking, Everywhere, Gate, Request, Verdict};
use futures_util::StreamExt;
use futures_util::future::{BoxFuture, FutureExt, Shared};
use rustix::time::{ClockId, clock_gettime};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::watch;

/// So many used rights are told to the service at once, at the latest.
const MANY: usize = 200;

/// The real [`Gate`].
pub struct RoomGate {
    run: String,
    service: PermissionsProxy<'static>,
    /// As they are now. Whoever has something open that may have lost its right hears of every change.
    answers: watch::Sender<(App, Everywhere)>,
    open: Mutex<HashMap<Request, Shared<BoxFuture<'static, Verdict>>>>,
    /// Since the service was told last. Nobody waits for it, so it goes with the next question, or at the end.
    used: Mutex<Vec<Request>>,
    /// What the service has heard of already. It tells the owner about an old no, and once is enough.
    refused: Mutex<HashSet<Request>>,
    /// Questions are asked in here, whoever waits for them.
    runtime: Handle,
}

impl RoomGate {
    /// `app` and `everywhere` are from the service, see [`doma_permissions::Started`]. They are kept up to date from here on. Call it
    /// in a runtime that stays.
    pub async fn new(
        service: PermissionsProxy<'static>,
        run: String,
        app: App,
        everywhere: Everywhere,
    ) -> zbus::Result<Arc<RoomGate>> {
        // Before anybody looks, so that no change is missed.
        let mut news = service.receive_permissions_changed().await?;
        let gate = Self::snapshot(service, run, app, everywhere);
        let weak = Arc::downgrade(&gate);
        tokio::spawn(async move {
            while let Some(news) = news.next().await {
                let Some(gate) = weak.upgrade() else { break };
                let Ok(about) = news.args() else { continue };
                let id = gate.answers.borrow().0.app.clone();
                if about.app.is_empty() || about.app == id {
                    gate.read_again(&id).await;
                }
            }
        });
        Ok(gate)
    }

    pub(crate) fn snapshot(
        service: PermissionsProxy<'static>,
        run: String,
        app: App,
        everywhere: Everywhere,
    ) -> Arc<Self> {
        Arc::new(RoomGate {
            run,
            service,
            answers: watch::Sender::new((app, everywhere)),
            open: Mutex::default(),
            used: Mutex::default(),
            refused: Mutex::default(),
            runtime: Handle::current(),
        })
    }

    pub(crate) async fn read_again(&self, id: &str) -> bool {
        let (app, everywhere) =
            futures_util::join!(self.service.app(id), self.service.everywhere());
        let app = app.map(|text| serde_json::from_str::<App>(&text));
        let everywhere = everywhere.map(|text| serde_json::from_str::<Everywhere>(&text));
        match (app, everywhere) {
            (Ok(Ok(app)), Ok(Ok(everywhere))) if app.app == id => {
                self.refused.lock().unwrap().clear();
                self.answers.send_replace((app, everywhere));
                true
            }
            // The old answers count on. Somebody who takes a right away is told to start the app again.
            (app, everywhere) => {
                tracing::warn!("the new answers can't be read: {app:?}, {everywhere:?}");
                false
            }
        }
    }

    /// The answers as they are now, and each time that they change.
    pub fn answers(&self) -> watch::Receiver<(App, Everywhere)> {
        self.answers.subscribe()
    }

    /// Tells the service what was used. The last thing before the end.
    pub async fn tell_used(&self) {
        let used = std::mem::take(&mut *self.used.lock().unwrap());
        if used.is_empty() {
            return;
        }
        let list = serde_json::to_string(&used).unwrap_or_default();
        // Only a column in a window depends on it.
        let telling = self.service.used(&self.run, &list);
        match tokio::time::timeout(Duration::from_secs(5), telling).await {
            Ok(Ok(())) => {}
            Ok(Err(why)) => tracing::debug!("what was used isn't noted: {why}"),
            Err(_) => tracing::debug!("what was used isn't noted, because nobody answers"),
        }
    }

    fn note_refused(self: &Arc<Self>, request: &Request) {
        let mut refused = self.refused.lock().unwrap();
        // An app that tries names all day long doesn't get all of our memory.
        if refused.len() >= MANY || !refused.insert(request.clone()) {
            return;
        }
        self.used.lock().unwrap().push(request.clone());
        let gate = self.clone();
        self.runtime.spawn(async move { gate.tell_used().await });
    }

    fn note(self: &Arc<Self>, request: &Request) {
        let mut used = self.used.lock().unwrap();
        // The service only writes down when something was used last.
        if used.contains(request) {
            return;
        }
        used.push(request.clone());
        if used.len() >= MANY {
            let gate = self.clone();
            self.runtime.spawn(async move { gate.tell_used().await });
        }
    }
}

/// What the parts of a room hold. The gate itself can't get an `Arc` of itself out of `&self`.
pub struct Held(pub Arc<RoomGate>);

impl Gate for Held {
    fn look(&self, request: &Request) -> Verdict {
        let verdict = self.peek(request);
        match verdict {
            Verdict::Yes | Verdict::EmptyFolder => self.0.note(request),
            Verdict::No => self.0.note_refused(request),
            Verdict::Ask => {}
        }
        verdict
    }

    fn peek(&self, request: &Request) -> Verdict {
        let answers = self.0.answers.borrow();
        answers.0.verdict(&answers.1, request)
    }

    fn has_line(&self, path: &str) -> bool {
        self.0.answers.borrow().0.has_line(path)
    }

    fn closed_inside(&self, folder: &str) -> Option<bool> {
        let answers = self.0.answers.borrow();
        Some(answers.0.has_closed_inside(&answers.1, folder))
    }

    fn ask(&self, request: Request) -> Asking {
        let gate = self.0.clone();
        let mut open = gate.open.lock().unwrap();
        if let Some(asked) = open.get(&request) {
            return Box::pin(asked.clone());
        }
        let (asking, wanted) = (gate.clone(), request.clone());
        // In a task of its own: it goes on if whoever asked first doesn't wait any more, but another one does.
        let task = gate.runtime.spawn(async move {
            asking.tell_used().await;
            let text = serde_json::to_string(&wanted).unwrap_or_default();
            let answer = asking.service.ask(&asking.run, &text).await;
            asking.open.lock().unwrap().remove(&wanted);
            let verdict = answer.map(|text| serde_json::from_str::<Verdict>(&text));
            match verdict {
                Ok(Ok(verdict)) if verdict != Verdict::Ask => verdict,
                other => {
                    tracing::warn!("nobody has answered, so it is a no: {other:?}");
                    Verdict::No
                }
            }
        });
        let asked = async move { task.await.unwrap_or(Verdict::No) }
            .boxed()
            .shared();
        open.insert(request, asked.clone());
        Box::pin(asked)
    }

    fn ask_until(&self, request: Request, deadline: Instant) -> Asking {
        // Only the service combines these. Each caller has its own deadline,
        // even when an ordinary question for the same thing is already open.
        let gate = self.0.clone();
        Box::pin(async move {
            let ask = async {
                gate.tell_used().await;
                let text = serde_json::to_string(&request).ok()?;
                // Sample the shared clock first. Time spent converting the
                // deadline can shorten the wait, never extend it.
                let now = Duration::try_from(clock_gettime(ClockId::Monotonic)).ok()?;
                let left = deadline.checked_duration_since(Instant::now())?;
                let ns = now.checked_add(left)?.as_nanos().try_into().ok()?;
                let answer = gate.service.ask_until(&gate.run, &text, ns).await.ok()?;
                serde_json::from_str::<Verdict>(&answer).ok()
            };
            match tokio::time::timeout_at(deadline.into(), ask).await {
                Ok(Some(answer)) if answer != Verdict::Ask && Instant::now() < deadline => answer,
                _ => Verdict::No,
            }
        })
    }
}
