//! The profile is separate from local state. Only an explicit change of
//! choices sends an edit. Saving the session and quitting never create one.

use std::sync::Arc;

use crate::app::Waker;
use serde_json::Value;

pub(crate) struct Preferences {
    memory: Arc<Value>,
    #[cfg(feature = "shell")]
    live: Option<live::Link>,
}

impl Preferences {
    pub fn memory(value: Value) -> Self {
        Self {
            memory: Arc::new(value),
            #[cfg(feature = "shell")]
            live: None,
        }
    }

    #[cfg(feature = "shell")]
    pub fn start(app: &'static str) -> Self {
        let mut settings = Self::memory(serde_json::json!({}));
        if !app.is_empty() {
            settings.live = Some(live::Link::open(app, zbus::Connection::session()));
        }
        settings
    }

    pub fn value(&self) -> &Value {
        #[cfg(feature = "shell")]
        if let Some(link) = &self.live
            && let Some(snapshot) = &link.snapshot
        {
            return &snapshot.value;
        }
        &self.memory
    }

    pub fn set_waker(&self, _wake: &Waker) {
        #[cfg(feature = "shell")]
        if let Some(link) = &self.live {
            let _ = link.wake.set(_wake.clone());
        }
    }

    pub fn refresh(&mut self) -> bool {
        #[cfg(feature = "shell")]
        if let Some(link) = &mut self.live {
            return link.refresh();
        }
        false
    }

    pub fn write(&mut self, _before: Arc<Value>, after: Arc<Value>) {
        #[cfg(feature = "shell")]
        if let Some(link) = &mut self.live {
            link.write(_before, after);
            return;
        }
        self.memory = after;
    }
}

#[cfg(feature = "shell")]
mod live {
    use super::*;
    use crate::app::runtime;
    use doma_bus::preferences::{Section, Snapshot};
    use std::{
        sync::{OnceLock, mpsc},
        time::Duration,
    };
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    // Only at startup, before creating the app, and after the windows have
    // closed. A service that doesn't answer mustn't stop either operation.
    const PATIENCE: Duration = Duration::from_secs(2);

    struct Edit {
        target: Arc<Snapshot>,
        before: Arc<Value>,
        after: Arc<Value>,
    }

    struct Update {
        written: u64,
        snapshot: Option<Arc<Snapshot>>,
    }

    pub(super) struct Link {
        pub snapshot: Option<Arc<Snapshot>>,
        pub wake: Arc<OnceLock<Waker>>,
        updates: mpsc::Receiver<Update>,
        edits: Option<UnboundedSender<Edit>>,
        done: mpsc::Receiver<()>,
        sent: u64,
        seen: u64,
    }

    impl Link {
        pub fn open(
            app: &'static str,
            bus: impl Future<Output = zbus::Result<zbus::Connection>> + Send + 'static,
        ) -> Self {
            let (edits, inbox) = unbounded_channel();
            let (tell, updates) = mpsc::channel();
            let (end, done) = mpsc::channel();
            let wake = Arc::new(OnceLock::<Waker>::new());
            let ring = wake.clone();
            runtime().spawn(async move {
                let work = async {
                    let section = Section::subscribe(&bus.await?, app).await?;
                    follow(section, inbox, |update| {
                        let _ = tell.send(update);
                        if let Some(wake) = ring.get() {
                            wake();
                        }
                    })
                    .await
                };
                if let Err(error) = work.await {
                    tracing::warn!("The settings of {app} can't be followed: {error}");
                }
                let _ = end.send(());
            });
            let snapshot = updates.recv_timeout(PATIENCE).ok().and_then(|u| u.snapshot);
            Self {
                snapshot,
                wake,
                updates,
                edits: Some(edits),
                done,
                sent: 0,
                seen: 0,
            }
        }

        pub fn write(&mut self, before: Arc<Value>, after: Arc<Value>) {
            if let (Some(target), Some(edits)) = (&self.snapshot, &self.edits)
                && edits
                    .send(Edit {
                        target: target.clone(),
                        before,
                        after,
                    })
                    .is_ok()
            {
                self.sent += 1;
            } else {
                tracing::warn!("The profile isn't available to save the settings.");
            }
        }

        pub fn refresh(&mut self) -> bool {
            // A newer click can already be on its way when the answer to
            // the first one arrives. Only the read after the last edit counts.
            let Some(update) = self.updates.try_iter().last() else {
                return false;
            };
            let Some(snapshot) = update.snapshot else {
                return false;
            };
            if update.written != self.sent {
                return false;
            }
            let previous = self.snapshot.replace(snapshot.clone());
            let edited = self.seen != update.written;
            self.seen = update.written;
            edited || previous.is_none_or(|old| old.value != snapshot.value)
        }
    }

    impl Drop for Link {
        fn drop(&mut self) {
            self.edits.take();
            if self.seen != self.sent && self.done.recv_timeout(PATIENCE).is_err() {
                tracing::warn!("The last change of settings hasn't been confirmed.");
            }
        }
    }

    async fn follow(
        mut section: Section,
        mut inbox: UnboundedReceiver<Edit>,
        mut tell: impl FnMut(Update),
    ) -> zbus::Result<()> {
        let mut written = 0;
        loop {
            let snapshot = match section.read().await {
                Ok(snapshot) => Some(Arc::new(snapshot)),
                Err(error) => {
                    tracing::warn!("The settings can't be read: {error}");
                    None
                }
            };
            tell(Update { written, snapshot });
            tokio::select! {
                biased;
                edit = inbox.recv() => {
                    let Some(edit) = edit else { return Ok(()) };
                    if let Err(error) = edit.target.apply(&*edit.before, &*edit.after).await {
                        tracing::warn!("The settings can't be saved: {error}");
                    }
                    written += 1;
                    // Read back the result even on rejection. Another profile
                    // may be selected or another window may have edited it.
                }
                changed = section.changed() => changed?,
            }
        }
    }
}

#[cfg(test)]
mod tests;
