//! The selected computer's queues. Only the upgrade reads settings back from
//! CUPS. From then on the profile changes through the owner's actions in Printers.

use crate::service::{Loaded, Now, Service};
use doma_printing::{Act, Cups, State, Trouble};
use doma_profile::{PrinterQueue, PrinterQueues};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
pub(crate) struct Printers {
    pub(crate) cups: OnceLock<Cups>,
    pub(crate) changed: Notify,
}

/// A service on a virtual screen must never fall through to the real socket.
pub fn connect(service: &Service) {
    let cups = match std::env::var_os("DOMA_SCREEN") {
        Some(_) => {
            let Some(folder) = std::env::var_os("XDG_RUNTIME_DIR") else {
                return;
            };
            Cups::at(std::path::PathBuf::from(folder).join("doma-cups.sock"))
        }
        None if service.places.system == std::path::Path::new("/run/current-system") => {
            Cups::here()
        }
        None => return,
    };
    let _ = service.printers.cups.set(cups);
}

fn selected(service: &Service) -> Option<Arc<Loaded>> {
    let Now::Good(loaded) = service.now() else {
        return None;
    };
    if loaded.setup.services.get("printing") != Some(&true)
        || !loaded.profile.computers().is_empty() && loaded.known().is_none()
        || doma_profile::local_profile(&service.places.profile, &service.places.local()).ok()?
            != loaded.profile.root()
    {
        return None;
    }
    Some(loaded)
}

/// Called once on the startup worker, before taking the profile writer lock.
/// The token is rechecked after the read. A slow CUPS cannot hold up sign-in.
pub(crate) fn legacy(service: &Service) -> Option<(u64, PrinterQueues)> {
    let cups = service.printers.cups.get()?;
    let loaded = selected(service)?;
    if !cups.is_there() || !loaded.setup.preferences.is_empty() {
        return None;
    }
    let look = tokio::runtime::Handle::try_current()
        .ok()?
        .block_on(async { tokio::time::timeout(Duration::from_secs(2), cups.look()).await })
        .ok()?
        .ok()?;
    let mut saved = PrinterQueues::default();
    for printer in look.printers {
        let Some(queue) = printer.configuration() else {
            continue;
        };
        if printer.default {
            saved.default = Some(printer.id.clone());
        }
        saved.queues.insert(printer.id, queue);
    }
    Some((loaded.preference_target, saved))
}

/// A missing table leaves CUPS alone. Removal is limited to queues this
/// service itself created for this computer, and never discards a document.
#[derive(Default)]
pub(crate) struct Managed {
    host: Option<(std::path::PathBuf, String)>,
    created: BTreeMap<String, PrinterQueue>,
}

impl Managed {
    pub(crate) async fn restore(&mut self, service: &Service, cups: &Cups) -> Result<(), Trouble> {
        let Some(loaded) = selected(service) else {
            return Ok(());
        };
        let host = (loaded.profile.root().to_owned(), loaded.computer.clone());
        if self.host.as_ref() != Some(&host) {
            self.created.clear();
            self.host = Some(host);
        }
        let preferences = loaded.setup.preferences("printers");
        let Ok(wanted) = serde_json::from_value::<PrinterQueues>(preferences) else {
            return Ok(());
        };
        if wanted.queues.is_empty() || !cups.is_there() {
            return Ok(());
        }
        let current = || {
            matches!(service.now(), Now::Good(now)
            if now.preference_target == loaded.preference_target
                && now.setup.services.get("printing") == Some(&true)
                && now.setup.printing == loaded.setup.printing
                && now.setup.preferences.get("printers") == loaded.setup.preferences.get("printers"))
        };
        let mut look = cups.look().await?;
        let mut installed = false;
        for (id, queue) in &wanted.queues {
            if !current() {
                return Ok(());
            }
            if let Some(printer) = look.printer(id) {
                let Some(actual) = printer.configuration() else {
                    continue;
                };
                if actual.address != queue.address || actual.model != queue.model {
                    self.created.remove(id);
                    continue;
                }
                if actual != *queue {
                    let describe = Act::Describe {
                        id: id.clone(),
                        name: queue.name.clone(),
                        place: queue.place.clone(),
                    };
                    if cups.act(&describe).await.is_ok() && self.created.contains_key(id) {
                        self.created.insert(id.clone(), queue.clone());
                    }
                }
            } else if cups
                .restore_queue(id, queue, &loaded.setup.printing.drivers)
                .await
                .is_ok()
            {
                self.created.insert(id.clone(), queue.clone());
                installed = true;
            }
        }
        if installed {
            look = cups.look().await?;
        }
        if let Some(id) = &wanted.default
            && let Some(queue) = wanted.queues.get(id)
            && let Some(printer) = look.printer(id)
            && !printer.default
            && printer.configuration().is_some_and(|actual| {
                actual.address == queue.address && actual.model == queue.model
            })
            && current()
        {
            cups.act(&Act::MakeDefault(id.clone())).await?;
        }
        let removed: Vec<_> = self
            .created
            .keys()
            .filter(|id| !wanted.queues.contains_key(*id))
            .cloned()
            .collect();
        for id in removed {
            let look = cups.look().await?;
            if !current() {
                break;
            }
            if let Some(printer) = look.printer(&id)
                && printer.configuration().as_ref() == self.created.get(&id)
                && printer.state == State::Ready
                && look.of(&id).next().is_none()
            {
                cups.act(&Act::Remove(id.clone())).await?;
            }
            self.created.remove(&id);
        }
        Ok(())
    }
}

/// A new setup or system activation is enough to try again after an offline printer.
pub async fn follow(service: Arc<Service>) {
    let Some(cups) = service.printers.cups.get() else {
        return;
    };
    let mut managed = Managed::default();
    loop {
        service.printers.changed.notified().await;
        if let Err(error) = managed.restore(&service, cups).await {
            tracing::warn!("The print service could not restore the printer settings: {error:?}");
        }
    }
}
