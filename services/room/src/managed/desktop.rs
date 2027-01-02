//! A verified launch never reconnects after a desktop replacement. Both
//! processes, the control channel and the app must belong to this run.
use super::{End, Group, LIMIT, Live};
use crate::wayland;
use anyhow::{Result, bail, ensure};
use doma_launch_proof::launch::Display;
use std::os::fd::OwnedFd;
use tokio::{io::unix::AsyncFd, sync::oneshot, time::timeout};

impl Live {
    /// Only the trusted session can supply the pidfds and both O_PATH
    /// descriptors it pinned when it bound the direct and desktop sockets.
    pub fn with_display(
        mut self,
        group: &Group,
        compositor: OwnedFd,
        manager: Option<OwnedFd>,
        wayland: OwnedFd,
        desktop: OwnedFd,
    ) -> Result<Self> {
        ensure!(group.identity() == &self.who && rustix::process::geteuid().is_root());
        self.display = Some(Display::pin(group, compositor, manager, wayland, desktop)?);
        Ok(self)
    }

    pub(super) async fn with_clipboard(
        &self,
        work: impl Future<Output = Result<End>>,
    ) -> Result<End> {
        let Some(display) = &self.display else {
            return work.await;
        };
        let [manager, compositor] = display.processes().map(|fd| -> Result<_> {
            // SAFETY: each registration owns its duplicate. Only readiness
            // is used, which for a pidfd means the process has exited.
            Ok(unsafe { AsyncFd::register(fd.try_clone_to_owned()?) }?)
        });
        let (manager, compositor) = (manager?, compositor?);
        let (ready, registered) = oneshot::channel();
        let guard = wayland::managed_clipboard(display.clipboard()?, &self.who, self.gate(), ready);
        tokio::select! {
            biased;
            _ = manager.readable() => bail!("The desktop listener stopped."),
            _ = compositor.readable() => bail!("The compositor stopped."),
            result = guard => {
                result?;
                bail!("The clipboard broker stopped.")
            }
            result = async {
                timeout(LIMIT, registered).await??;
                work.await
            } => result,
        }
    }
}
