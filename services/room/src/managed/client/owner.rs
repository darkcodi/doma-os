//! No session socket crosses the privilege boundary. Bind fixes the exact
//! request before the first read. Start consumes it, even on an error.
use super::{
    Builder, Context, MODE, OwnedFd, OwnedUniqueName, PERMISSIONS, Pins, ROOM, Result, SERVICE,
    Start, UnixStream, ensure, geteuid, getuid, installed, registered_peer, watch,
};
use crate::managed::{LIMIT, start::accepted};
use doma_bus::{POINTERS, PermissionsProxy};
use doma_permissions::{App, Source, is_app};
use futures_util::StreamExt;
use rustix::{
    net::sockopt::socket_peercred,
    process::{getegid, getgid, getgroups, getppid},
};
use std::{
    io,
    os::fd::{AsFd, BorrowedFd},
    path::Path,
    sync::{Arc, OnceLock},
};
use tokio::time::timeout;
use zbus::{Guid, fdo, proxy::CacheProperties};

pub fn owner_client() -> i32 {
    i32::from(run().is_err())
}

fn parent(socket: BorrowedFd<'_>) -> Result<OwnedFd> {
    let peer = socket_peercred(socket)?;
    let parent = doma_who::other_end(socket)?;
    ensure!(
        peer.uid.is_root()
            && getppid() == Some(peer.pid)
            && registered_peer(parent.as_fd(), peer.pid.as_raw_pid().cast_unsigned())?.is_none()
    );
    Ok(parent)
}

fn run() -> Result<()> {
    ensure!(std::env::args_os().skip(1).eq([MODE]));
    let owner = getuid();
    ensure!(
        !owner.is_root()
            && owner == geteuid()
            && !getgid().is_root()
            && getgid() == getegid()
            && getgroups()?.is_empty()
            && rustix::thread::no_new_privs()?
            && doma_who::is_in_a_system(Path::new("/proc/self/exe"), ROOM)
    );
    let socket = io::stdin().as_fd().try_clone_to_owned()?;
    let parent = parent(socket.as_fd())?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let parent = watch(parent)?;
            tokio::select! {
                _ = parent.readable() => Ok(()),
                result = serve(UnixStream::from(socket), owner.as_raw()) => result,
            }
        })
}

async fn activate(daemon: &fdo::DBusProxy<'_>, name: &'static str) -> Result<()> {
    if !daemon.name_has_owner(name.try_into()?).await? {
        daemon.start_service_by_name(name.try_into()?, 0).await?;
    }
    Ok(())
}

async fn pin(
    daemon: &fdo::DBusProxy<'_>,
    owner: u32,
    name: &'static str,
    program: &str,
) -> Result<(OwnedUniqueName, u32, OwnedFd)> {
    let unique = daemon.get_name_owner(name.try_into()?).await?;
    let credentials = daemon
        .get_connection_credentials(unique.clone().into())
        .await?;
    ensure!(credentials.unix_user_id() == Some(owner));
    let pid = credentials.process_id().context("Missing service PID")?;
    let fd = OwnedFd::from(
        credentials
            .into_process_fd()
            .context("Missing service pidfd")?,
    );
    installed(&fd, pid, owner, program)?;
    Ok((unique, pid, fd))
}

async fn serve(line: UnixStream, owner: u32) -> Result<()> {
    let socket = tokio::net::UnixStream::connect(format!("/run/user/{owner}/bus"))
        .await?
        .into_std()?;
    ensure!(socket_peercred(&socket)?.uid.as_raw() == owner);
    let bus = Builder::unix_stream(socket).build().await?;
    let daemon = fdo::DBusProxy::new(&bus).await?;
    activate(&daemon, PERMISSIONS.bus).await?;
    activate(&daemon, POINTERS.bus).await?;
    let mut names = daemon
        .receive_name_owner_changed_with_args(&[(0, PERMISSIONS.bus)])
        .await?;
    let mut portals = daemon
        .receive_name_owner_changed_with_args(&[(0, POINTERS.bus)])
        .await?;
    let (name, pid, service_fd) = pin(&daemon, owner, PERMISSIONS.bus, SERVICE).await?;
    let (portal, portal_pid, portal_fd) = pin(&daemon, owner, POINTERS.bus, "doma-portal").await?;
    ensure!(pid != portal_pid && ![pid, portal_pid].contains(&std::process::id()));
    let service = PermissionsProxy::builder(&bus)
        .destination(name.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut changes = service.receive_permissions_changed().await?;
    let scope = Arc::new(OnceLock::new());
    let bridge = Bridge {
        service,
        pins: Some((
            name,
            pid,
            service_fd.try_clone()?.into(),
            portal_pid,
            portal_fd.try_clone()?.into(),
        )),
        scope: scope.clone(),
        started: false,
        run: None,
    };
    let permissions = watch(service_fd)?;
    let picker = watch(portal_fd)?;
    tokio::select! {
        biased;
        _ = names.next() => Ok(()),
        _ = portals.next() => Ok(()),
        _ = permissions.readable() => Ok(()),
        _ = picker.readable() => Ok(()),
        _ = bus.closed() => Ok(()),
        result = async {
            // The portal normally exits after thirty seconds without a dialog.
            bus.call_method(Some(portal), POINTERS.path, Some(POINTERS.interface),
                "HoldForLaunch", &()).await?.body().deserialize::<()>()?;
            let private = Builder::unix_stream(line).p2p().server(Guid::generate())
                .serve_at(PERMISSIONS.path, bridge).build().await?;
            loop {
                let change = tokio::select! {
                    _ = private.closed() => break,
                    event = changes.next() => event.context("Lost permission changes")?,
                };
                let app = change.args()?.app;
                if scope.get().is_some_and(|request| app.is_empty() || app == request.app) {
                    timeout(LIMIT, private.emit_signal(None::<&str>, PERMISSIONS.path,
                        PERMISSIONS.interface, "PermissionsChanged", &app)).await??;
                }
            }
            Ok(())
        } => result,
    }
}

struct Bridge {
    service: PermissionsProxy<'static>,
    pins: Option<Pins>,
    scope: Arc<OnceLock<Start>>,
    started: bool,
    run: Option<String>,
}

fn denied() -> fdo::Error {
    fdo::Error::AccessDenied("Not this launch.".into())
}

impl Bridge {
    fn request(&self) -> fdo::Result<&Start> {
        self.scope.get().ok_or_else(denied)
    }

    fn running(&self, run: &str) -> fdo::Result<()> {
        self.run
            .as_deref()
            .filter(|id| *id == run)
            .map(|_| ())
            .ok_or_else(denied)
    }
}

#[zbus::interface(name = "os.doma.Permissions1")]
impl Bridge {
    fn bind(&mut self, text: &str) -> fdo::Result<Pins> {
        let request: Start = serde_json::from_str(text).map_err(|_| denied())?;
        if !is_app(&request.app)
            || Source::of(&request.app) != Source::Nixpkgs
            || ![false, true].into_iter().any(|browser| {
                request
                    == Start {
                        app: request.app.clone(),
                        source: Source::Nixpkgs,
                        at_first: crate::run::nix_at_first(browser),
                        ..Start::default()
                    }
            })
        {
            return Err(denied());
        }
        self.scope.set(request).map_err(|_| denied())?;
        self.pins.take().ok_or_else(denied)
    }

    async fn apps(&self) -> fdo::Result<String> {
        let request = self.request()?;
        if self.started {
            return Err(denied());
        }
        let mut records: Vec<App> =
            serde_json::from_str(&self.service.apps().await?).map_err(|_| denied())?;
        if records.iter().any(|record| !is_app(&record.app)) {
            return Err(denied());
        }
        records.retain(|record| record.app == request.app);
        serde_json::to_string(&records).map_err(|_| denied())
    }

    async fn start(&mut self, text: &str) -> fdo::Result<String> {
        if std::mem::replace(&mut self.started, true) {
            return Err(denied());
        }
        let request = self.request()?;
        if serde_json::from_str::<Start>(text).as_ref().ok() != Some(request) {
            return Err(denied());
        }
        let reply = self
            .service
            .start(&serde_json::to_string(request).map_err(|_| denied())?)
            .await?;
        self.run = accepted(&request.app, &reply)
            .map_err(|_| denied())?
            .map(|start| start.run);
        Ok(reply)
    }

    async fn app(&self, app: &str) -> fdo::Result<String> {
        if self.run.is_none() || self.request()?.app != app {
            return Err(denied());
        }
        Ok(self.service.app(app).await?)
    }

    async fn everywhere(&self) -> fdo::Result<String> {
        if self.run.is_none() {
            return Err(denied());
        }
        Ok(self.service.everywhere().await?)
    }

    async fn ask(&self, run: &str, request: &str) -> fdo::Result<String> {
        self.running(run)?;
        Ok(self.service.ask(run, request).await?)
    }

    async fn ask_until(&self, run: &str, request: &str, deadline: u64) -> fdo::Result<String> {
        self.running(run)?;
        Ok(self.service.ask_until(run, request, deadline).await?)
    }

    async fn used(&self, run: &str, requests: &str) -> fdo::Result<()> {
        self.running(run)?;
        Ok(self.service.used(run, requests).await?)
    }
}

#[cfg(test)]
mod tests;
