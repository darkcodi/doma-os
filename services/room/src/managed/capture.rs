//! Only the trusted launcher can pair a capture listener with an app.
//! Every connection must also pass the relay's live pidfd check.
use super::{End, Group, LIMIT, Listener, Live};
use crate::sound;
use anyhow::{Result, ensure};
use rustix::{
    net::{Shutdown, shutdown, sockopt::socket_acceptconn},
    process::{Gid, Uid},
    thread,
};
use std::{cell::Cell, os::fd::OwnedFd, path::PathBuf};
use tokio::{sync::oneshot, time::timeout};

pub(super) struct Capture {
    owner: u32,
    gid: u32,
    server: PathBuf,
    listener: Listener,
    pub(super) daemon: Option<OwnedFd>,
    active: Cell<bool>,
}

impl Capture {
    pub(super) fn listener(&self, gid: u32) -> Result<&Listener> {
        ensure!(self.active.get() && gid == self.gid);
        Ok(&self.listener)
    }
}

// A duplicate of the listener stays pinned by the kernel policy. Refuse
// new connections even while the launcher is reaping the group. Dropping
// the sender also stops the owner's runtime and its active connections.
struct Running<'a> {
    endpoint: &'a Capture,
    _stop: oneshot::Sender<()>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.endpoint.active.set(false);
        let _ = shutdown(&self.endpoint.listener, Shutdown::Both);
    }
}

impl Live {
    /// The private guest's PipeWire server and a fresh, owner-accessible
    /// Unix listener. Never substitute an address supplied by the app.
    pub fn with_capture(
        mut self,
        group: &Group,
        gid: u32,
        pipewire: PathBuf,
        listener: Listener,
    ) -> Result<Self> {
        ensure!(
            self.who == *group.identity()
                && self.capture.is_none()
                && rustix::process::geteuid().is_root()
                && !matches!(group.owner(), 0 | u32::MAX)
                && !matches!(gid, 0 | u32::MAX)
                && pipewire.is_absolute()
                && pipewire.ends_with("pipewire-0")
                && socket_acceptconn(&listener)?
                && listener
                    .local_addr()?
                    .as_pathname()
                    .is_some_and(|path| { path.is_absolute() && path.ends_with("capture") })
        );
        self.capture = Some(Capture {
            owner: group.owner(),
            gid,
            server: pipewire,
            listener,
            daemon: None,
            active: Cell::new(false),
        });
        Ok(self)
    }

    /// Enable shared buffers only for this supervised private daemon.
    /// Launch checks the installed image, owner and live pidfd.
    pub fn with_native_capture(mut self, daemon: OwnedFd) -> Result<Self> {
        let Some(capture) = self.capture.as_mut() else {
            anyhow::bail!("Missing capture listener");
        };
        ensure!(capture.daemon.is_none() && !capture.active.get());
        capture.daemon = Some(daemon);
        Ok(self)
    }

    pub(super) async fn with_capture_guard(
        &self,
        work: impl Future<Output = Result<End>>,
    ) -> Result<End> {
        let Some(endpoint) = &self.capture else {
            return work.await;
        };
        let listener = endpoint.listener.try_clone()?;
        let server = endpoint.server.clone();
        let uid = Uid::from_raw(endpoint.owner);
        let gid = Gid::from_raw(endpoint.gid);
        let (who, gate, now) = (self.who.clone(), self.gate(), self.answers());
        let (stop, end) = oneshot::channel();
        let (started, ready) = oneshot::channel();
        let (done, stopped) = oneshot::channel();
        let _running = Running {
            endpoint,
            _stop: stop,
        };
        // No executor thread of the launcher ever changes its credentials.
        // PipeWire and every thread it starts run as the owner.
        std::thread::Builder::new().spawn(move || {
            let serve = || -> Result<()> {
                thread::set_thread_groups(&[])?;
                thread::set_thread_res_gid(gid, gid, gid)?;
                thread::set_thread_res_uid(uid, uid, uid)?;
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(async {
                        tokio::select! {
                            biased;
                            _ = end => Ok(()),
                            result = async {
                                let mut relay = sound::managed(Some(server), listener, who, gate, now).await?;
                                let _ = started.send(());
                                relay.stopped().await
                            } => result,
                        }
                    })
            };
            let _ = done.send(serve());
        })?;
        tokio::select! {
            biased;
            result = stopped => {
                result??;
                anyhow::bail!("The capture service stopped.")
            }
            result = async {
                timeout(LIMIT, ready).await??;
                endpoint.active.set(true);
                work.await
            } => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn capture_is_available_only_during_its_own_watch() -> Result<()> {
        let home = tempfile::tempdir()?;
        let path = home.path().join("capture");
        let endpoint = Capture {
            owner: 2000,
            gid: 2001,
            server: home.path().join("pipewire-0"),
            listener: Listener::bind(&path)?,
            daemon: None,
            active: Cell::new(false),
        };
        let pin = endpoint.listener.try_clone()?;
        let (stop, mut end) = oneshot::channel();
        let running = Running {
            endpoint: &endpoint,
            _stop: stop,
        };
        ensure!(endpoint.listener(2001).is_err());
        endpoint.active.set(true);
        ensure!(endpoint.listener(2000).is_err());
        let _client = UnixStream::connect(&path)?;
        let _accepted = endpoint.listener(2001)?.accept()?;
        drop(running);
        ensure!(endpoint.listener(2001).is_err());
        ensure!(matches!(
            end.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        ensure!(UnixStream::connect(&path).is_err());
        drop(pin);
        Ok(())
    }
}
