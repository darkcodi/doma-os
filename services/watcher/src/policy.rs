//! Only the two choices in the profile. The watcher waits on the kernel even
//! while the profile service is writing a change or reading a new setup.

use crate::watch::Wish;
use doma_bus::preferences::{Section, Snapshot};
use doma_bus::types::{Noticed, Watched};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Policy {
    pub lowers: bool,
    pub left_alone: BTreeMap<String, String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            lowers: true,
            left_alone: BTreeMap::new(),
        }
    }
}

impl Policy {
    pub fn watched(&self, noticed: &[Noticed]) -> Watched {
        Watched {
            lowers: self.lowers,
            left_alone: self.left_alone.clone(),
            noticed: noticed.to_owned(),
        }
    }
}

pub(super) enum Edit {
    Lowers(bool),
    LeaveAlone { app: String, name: String, on: bool },
}

pub(super) type Reply = oneshot::Sender<Result<(), doma_bus::Error>>;

pub(super) struct Settings {
    pub policy: Policy,
    snapshot: Snapshot,
}

impl Settings {
    pub async fn read(section: &Section) -> Option<Self> {
        let snapshot = section
            .read()
            .await
            .inspect_err(|error| tracing::warn!("The priority settings can't be read: {error}"))
            .ok()?;
        let policy = serde_json::from_value(snapshot.value.clone()).ok()?;
        Some(Self { policy, snapshot })
    }

    async fn apply(&self, edit: Edit) -> zbus::Result<()> {
        let mut next = self.policy.clone();
        match edit {
            Edit::Lowers(on) => next.lowers = on,
            Edit::LeaveAlone { app, name, on } => {
                if on {
                    next.left_alone.insert(app, name);
                } else {
                    next.left_alone.remove(&app);
                }
            }
        }
        self.snapshot.apply(&self.policy, &next).await
    }
}

pub(super) fn unavailable() -> doma_bus::Error {
    doma_bus::Error::Unavailable("The profile isn't available.".into())
}

/// Each request carries the setup in which it was made. Never replay a late
/// click in another profile. Read back even a refused write to pick up a switch.
pub(super) async fn follow(
    mut section: Section,
    mut edits: mpsc::UnboundedReceiver<(std::sync::Arc<Settings>, Edit, Reply)>,
    tell: mpsc::UnboundedSender<Wish>,
) -> zbus::Result<()> {
    loop {
        let mut reply = None;
        tokio::select! {
            Some((original, change, done)) = edits.recv() => {
                match original.apply(change).await {
                    Ok(()) => reply = Some(done),
                    Err(error) => { let _ = done.send(Err(error.into())); }
                }
            }
            changed = section.changed() => changed?,
        }
        let settings = Settings::read(&section).await;
        if tell.send(Wish::Settings(settings, reply)).is_err() {
            return Ok(());
        }
    }
}
