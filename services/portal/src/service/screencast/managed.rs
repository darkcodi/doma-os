//! A managed recording belongs to one launch, one bus connection and
//! one grant. Subscribe before checking each of them.
use std::{
    io,
    os::fd::{AsFd, OwnedFd},
    path::Path,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use doma_bus::{PERMISSIONS, PermissionsProxy};
use doma_permissions::{Kind, Level};
use futures_util::StreamExt;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use tokio::io::{Interest, unix::AsyncFd};
use zbus::{Connection, fdo, message::Header};

use super::{Portal, frontend_goes};
use crate::{
    rooms::{self, Caller, denied},
    service::FRONTEND,
};

pub(super) type Lifetime = Pin<Box<dyn Future<Output = ()> + Send>>;

pub(super) struct Peer {
    pub caller: Caller,
    frontend: String,
}

impl Peer {
    pub fn check(&self, header: &Header<'_>, app: &str) -> fdo::Result<()> {
        if header
            .sender()
            .is_some_and(|name| name.as_str() == self.frontend)
            && self.caller.matches(app)
            && self.caller.live()
        {
            Ok(())
        } else {
            Err(denied())
        }
    }
}

pub(super) async fn pin(
    portal: &Portal,
    bus: &Connection,
    header: &Header<'_>,
    request: &str,
    session: &str,
    app: &str,
) -> fdo::Result<(Option<Arc<Peer>>, Lifetime)> {
    if doma_launch_proof::active() {
        if !rooms::same_connection(request, session) {
            return Err(denied());
        }
        let caller = portal.caller(bus, session, app).await?;
        if let Caller::Managed(_, held) = &caller {
            let record = doma_launch_proof::registration(held.as_fd()).map_err(|_| denied())?;
            let exit = kernel(held, &record).map_err(|_| denied())?;
            let frontend = header.sender().ok_or_else(denied)?.to_string();
            let client = rooms::sender(session).ok_or_else(denied)?;
            let names = connections(bus, &frontend, &client).await?;
            if !caller.live() {
                return Err(denied());
            }
            let lifetime = Box::pin(async move {
                tokio::select! { () = exit => {}, () = names => {} }
            });
            return Ok((Some(Arc::new(Peer { caller, frontend })), lifetime));
        }
    }
    let bus = bus.clone();
    Ok((None, Box::pin(async move { frontend_goes(&bus).await })))
}

fn kernel(held: &OwnedFd, record: &Path) -> io::Result<Lifetime> {
    let changes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    // The launcher's record is immutable for this launch. Even replacing
    // it with identical bytes cannot carry an existing session across.
    let flags =
        WatchFlags::MODIFY | WatchFlags::ATTRIB | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
    inotify::add_watch(&changes, record, flags)?;
    // SAFETY: Each AsyncFd owns its descriptor until it unregisters it.
    let (peer, record) = unsafe {
        (
            AsyncFd::register_with_interest(held.try_clone()?, Interest::READABLE)?,
            AsyncFd::register_with_interest(changes, Interest::READABLE)?,
        )
    };
    Ok(Box::pin(async move {
        tokio::select! { _ = peer.readable() => {}, _ = record.readable() => {} }
    }))
}

async fn connections(bus: &Connection, frontend: &str, client: &str) -> fdo::Result<Lifetime> {
    let daemon = fdo::DBusProxy::new(bus).await?;
    let mut portal = daemon
        .receive_name_owner_changed_with_args(&[(0, FRONTEND)])
        .await?;
    let mut app = daemon
        .receive_name_owner_changed_with_args(&[(0, client)])
        .await?;
    if daemon
        .get_name_owner(FRONTEND.try_into().map_err(|_| denied())?)
        .await?
        .as_str()
        != frontend
        || !daemon
            .name_has_owner(client.try_into().map_err(|_| denied())?)
            .await?
    {
        return Err(denied());
    }
    Ok(Box::pin(async move {
        tokio::select! { _ = portal.next() => {}, _ = app.next() => {} }
    }))
}

#[derive(Clone)]
pub(super) struct Grant {
    pub service: PermissionsProxy<'static>,
    pub initial: Level,
    app: String,
    needs_yes: Arc<AtomicBool>,
}

impl Grant {
    pub async fn watch(
        bus: &Connection,
        app: &str,
        live: impl Fn() -> bool + Send + 'static,
    ) -> fdo::Result<(Self, Lifetime)> {
        let daemon = fdo::DBusProxy::new(bus).await?;
        let name = PERMISSIONS.bus;
        // The bus normally starts the permission service on the first call.
        if !daemon
            .name_has_owner(name.try_into().map_err(|_| denied())?)
            .await?
        {
            daemon
                .start_service_by_name(name.try_into().map_err(|_| denied())?, 0)
                .await?;
        }
        let mut owner = daemon
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await?;
        let unique = daemon
            .get_name_owner(name.try_into().map_err(|_| denied())?)
            .await?;
        if doma_launch_proof::active()
            && rooms::verified(&daemon, unique.clone().into())
                .await?
                .1
                .is_some()
        {
            return Err(denied());
        }
        let service = PermissionsProxy::builder(bus)
            .destination(unique)
            .build()
            .await?;
        let mut changes = service.receive_permissions_changed().await?;
        let initial = tokio::select! {
            biased;
            _ = owner.next() => return Err(denied()),
            level = rooms::read_level(&service, app, Kind::Screen, true) => level,
        };
        let grant = Self {
            service,
            initial,
            app: app.to_owned(),
            needs_yes: Arc::new(AtomicBool::new(initial == Level::Yes)),
        };
        let current = grant.clone();
        let revoked = async move {
            while let Some(change) = changes.next().await {
                let Ok(change) = change.args() else { return };
                if (change.app == current.app || change.app.is_empty())
                    && (!current.valid().await || !live())
                {
                    return;
                }
            }
        };
        // A vanished service must interrupt even an outstanding App call.
        let lost = Box::pin(async move {
            tokio::select! { _ = owner.next() => {}, () = revoked => {} }
        });
        Ok((grant, lost))
    }

    pub async fn valid(&self) -> bool {
        let level = rooms::read_level(&self.service, &self.app, Kind::Screen, true).await;
        let proxy = self.service.inner();
        let owner = async {
            let daemon = fdo::DBusProxy::new(proxy.connection()).await.ok()?;
            daemon
                .get_name_owner(PERMISSIONS.bus.try_into().ok()?)
                .await
                .ok()
        };
        if !owner
            .await
            .is_some_and(|name| name.as_str() == proxy.destination().as_str())
        {
            return false;
        }
        match level {
            Level::No => false,
            // An explicit one-time pick survives unrelated changes under
            // Ask. Returning a standing Yes to Ask withdraws that Yes.
            Level::Ask => self.initial == Level::Ask && !self.needs_yes.load(Ordering::Acquire),
            Level::Yes => {
                self.needs_yes.store(true, Ordering::Release);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests;
