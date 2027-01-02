//! The launcher pins this exact portal for the file picker. It must not
//! time out while the app has no questions. A hold grants no operation.
use std::{
    collections::HashSet,
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use futures_util::StreamExt;
use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::watch,
};
use zbus::{Connection, fdo, names::UniqueName};

use crate::{
    rooms::denied,
    service::{Busy, NAME, Portal},
};

#[derive(Default)]
pub(super) struct Holds {
    clients: Arc<Mutex<HashSet<String>>>,
    // Removing the interface also ends all its watches.
    ended: watch::Sender<()>,
}

impl Holds {
    pub(super) async fn hold(
        &self,
        portal: &Portal,
        bus: &Connection,
        sender: &UniqueName<'_>,
    ) -> fdo::Result<()> {
        let daemon = fdo::DBusProxy::new(bus).await?;
        let credentials = daemon
            .get_connection_credentials(sender.clone().into())
            .await?;
        let pid = credentials.process_id().ok_or_else(denied)?;
        if credentials.unix_user_id() != Some(rustix::process::geteuid().as_raw()) {
            return Err(denied());
        }
        let process = OwnedFd::from(credentials.into_process_fd().ok_or_else(denied)?);
        // Check the original handle after looking up the executable by number,
        // so an exit and reuse of that number cannot pass the check.
        if !doma_who::is_in_a_system(Path::new(&format!("/proc/{pid}/exe")), "doma-room")
            || !matches!(
                doma_launch_proof::registered_peer(process.as_fd(), pid),
                Ok(None)
            )
        {
            return Err(denied());
        }
        self.watch(portal.busy(), &daemon, sender, process).await
    }

    async fn watch(
        &self,
        busy: Busy,
        daemon: &fdo::DBusProxy<'_>,
        sender: &UniqueName<'_>,
        process: OwnedFd,
    ) -> fdo::Result<()> {
        // Subscribe first, then close the gap since the credentials lookup.
        let mut client = daemon
            .receive_name_owner_changed_with_args(&[(0, sender.as_str())])
            .await?;
        let mut service = daemon
            .receive_name_owner_changed_with_args(&[(0, NAME)])
            .await?;
        let owner = daemon
            .get_name_owner(NAME.try_into().map_err(|_| denied())?)
            .await?;
        if Some(&owner) != daemon.inner().connection().unique_name()
            || !daemon.name_has_owner(sender.clone().into()).await?
        {
            return Err(denied());
        }
        // SAFETY: the watch owns the original pidfd until it unregisters it.
        let process = unsafe { AsyncFd::register_with_interest(process, Interest::READABLE) }
            .map_err(|_| denied())?;
        let sender = sender.to_string();
        let clients = self.clients.clone();
        if !clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sender.clone())
        {
            return Ok(());
        }
        let mut ended = self.ended.subscribe();
        tokio::spawn(async move {
            let _busy = busy;
            tokio::select! {
                _ = client.next() => {},
                _ = service.next() => {},
                _ = process.readable() => {},
                _ = ended.changed() => {},
            }
            clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&sender);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
