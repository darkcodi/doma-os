//! `os.doma.Sharing1`: who sees a display or a window right now.
//!
//! The Deskbar shows it for as long as it lasts, and the owner can end it there. The name on the bus is there only while
//! something is shared. So the Deskbar doesn't have to start this program to learn that nothing is.

use std::sync::Arc;

use tokio::sync::Mutex;
use zbus::object_server::SignalEmitter;

use super::screencast::{Sessions, lock};

pub struct Sharing {
    sessions: Sessions,
}

impl Sharing {
    pub(super) fn new(sessions: Sessions) -> Self {
        Sharing { sessions }
    }
}

fn shown(sessions: &Sessions) -> Vec<doma_bus::types::Shared> {
    let sessions = lock(sessions);
    let mut shown: Vec<_> = sessions.values().filter_map(|s| s.told.clone()).collect();
    shown.sort_by(|a, b| a.id.cmp(&b.id));
    shown
}

#[zbus::interface(name = "os.doma.Sharing1")]
impl Sharing {
    fn list(&self) -> String {
        serde_json::to_string(&shown(&self.sessions)).unwrap_or_else(|_| "[]".into())
    }

    /// Every program of the owner may end it. Nobody can begin anything here.
    fn stop(&self, id: &str) {
        for shared in lock(&self.sessions).values() {
            if shared.told.as_ref().is_some_and(|told| told.id == id) {
                shared.over.notify_one();
            }
        }
    }

    #[zbus(signal)]
    async fn sharing_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Says on the bus that something has changed.
#[derive(Clone)]
pub(super) struct Told {
    bus: zbus::Connection,
    sessions: Sessions,
    /// Whether the name is there. One change is told after the other.
    named: Arc<Mutex<bool>>,
}

impl Told {
    pub(super) fn new(bus: zbus::Connection, sessions: Sessions) -> Self {
        Told {
            bus,
            sessions,
            named: Arc::default(),
        }
    }

    pub(super) async fn tell(&self) {
        let mut named = self.named.lock().await;
        let shares = !shown(&self.sessions).is_empty();
        let name = doma_bus::SHARING;
        let told = async {
            if shares && !*named {
                self.bus.request_name(name.bus).await?;
            } else if !shares && *named {
                self.bus.release_name(name.bus).await?;
            }
            *named = shares;
            Sharing::sharing_changed(&SignalEmitter::new(&self.bus, name.path)?).await
        };
        if let Err(error) = told.await {
            tracing::warn!("The Deskbar doesn't learn what is shared: {error}");
        }
    }
}
