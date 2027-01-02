//! One supervised XDG open. A trusted catalog must recognize the exact
//! executable the guard pinned. Neither absence of a profile nor the package
//! name is evidence that an app understands XDG.
use super::{Admitted, Broker, FirstXdg, Group, Launcher, Live, Service};
use crate::managed::{End, SessionDisplay, network::SessionRoutes};
use anyhow::{Context, Result, bail, ensure};
use doma_room_net::shared::Routes;
use rustix::process::{PidfdFlags, WaitIdStatus, getpid, pidfd_open};
use std::{
    ffi::OsString,
    fs::File,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};
use tokio::{io::unix::AsyncFd, net::UnixDatagram};

pub struct Session {
    pub owner: u32,
    pub slot: usize,
    pub home: PathBuf,
    pub gid: u32,
    pub display: SessionDisplay,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum XdgProfile {
    NewInstallation,
    Existing,
}

#[derive(Debug)]
pub enum Outcome {
    Cancelled,
    Revoked,
    Exited(WaitIdStatus),
}

impl Launcher {
    /// Call inside network::Installed::during. Only the desktop ID can come
    /// from the open request. The session supplies every handle and checks
    /// XDG support and installation history against the pinned file.
    pub async fn run_installed(
        app: &str,
        session: Session,
        routes: SessionRoutes<'_>,
        eligible: impl FnOnce(&File) -> Result<XdgProfile>,
    ) -> Result<Outcome> {
        let Session {
            owner,
            slot,
            home,
            gid,
            display,
        } = session;
        ensure!(home.is_absolute() && gid != 0 && gid != u32::MAX);
        let image = Broker::installed(app).await?;
        let first = eligible(image.for_app(app)?)? == XdgProfile::NewInstallation;
        let (launcher, service, portal) = Self::for_owner(app, &image, owner, gid, slot).await?;
        let Some(open) = launcher.admit(app, &image, service, first).await? else {
            return Ok(Outcome::Cancelled);
        };
        open.run(
            Target { home, gid, portal },
            routes.0,
            &[],
            |group, live| display.attach(live, group),
            async |broker, _, pid, _line| broker.wait_for_exit(pid).await,
        )
        .await
    }

    /// Only the fixed worker of the disposable driver. Its compositor owns
    /// both listeners and the driver stands in for the portal.
    pub async fn run_profile_guest(
        self,
        digest: &str,
        profile: XdgProfile,
        home: &Path,
        routes: &Routes,
        attach: impl FnOnce(&Group, Live) -> Result<Live>,
        wait: impl AsyncFnOnce(&Broker, &Live, OwnedFd, UnixDatagram) -> Result<WaitIdStatus>,
    ) -> Result<Outcome> {
        let app = format!("proof.new.{digest}");
        let image = Self::guest_image(&app, digest)?;
        let first = profile == XdgProfile::NewInstallation;
        let gid = self.owner;
        let Some(open) = self.admit(&app, &image, Service::Fixture, first).await? else {
            return Ok(Outcome::Cancelled);
        };
        ensure!(
            FirstXdg::before_start(&open.live.service, &app, &image)
                .await
                .is_err()
        );
        let args = [
            "--profile-worker".into(),
            app.into(),
            if first { "save" } else { "read" }.into(),
        ];
        let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
        open.run(
            Target {
                home: home.into(),
                gid,
                portal,
            },
            routes,
            &args,
            attach,
            wait,
        )
        .await
    }
}

struct Target {
    home: PathBuf,
    gid: u32,
    portal: OwnedFd,
}

impl Admitted<'_> {
    async fn run(
        self,
        target: Target,
        routes: &Routes,
        args: &[OsString],
        attach: impl FnOnce(&Group, Live) -> Result<Live>,
        wait: impl AsyncFnOnce(&Broker, &Live, OwnedFd, UnixDatagram) -> Result<WaitIdStatus>,
    ) -> Result<Outcome> {
        let Self {
            group,
            live,
            first,
            image,
            ..
        } = self;
        let live = attach(&group, live)?;
        ensure!(live.display.is_some());
        let Target { home, gid, portal } = target;
        // SAFETY: the registration owns the duplicate until deregistration.
        let picker = unsafe { AsyncFd::register(portal.try_clone()?)? };
        let mut closing = Closing(Some(Broker::install(group, portal, home)?));
        let broker = closing.0.as_ref().unwrap();
        let mut status = None;
        let work = async {
            let (pid, line) = match first {
                Some(first) => first.launch(broker, &live, gid, args, &[]).await?,
                None => broker.launch_xdg(&live, image, gid, args, &[]).await?,
            };
            status = Some(wait(broker, &live, pid, line).await?);
            Ok(())
        };
        let watched = async {
            tokio::select! {
                biased;
                _ = picker.readable() => bail!("The portal stopped."),
                result = work => result,
            }
        };
        let result = broker.run_in(&live, routes, Box::pin(watched)).await;
        closing.finish()?;
        match result? {
            End::Revoked => Ok(Outcome::Revoked),
            End::Finished => Ok(Outcome::Exited(status.context("Missing child status")?)),
        }
    }
}

// A queue failure can drop the whole future. Running closes admission and
// kills the group first. Keep the lock and policies until the group empties.
struct Closing(Option<Broker>);

impl Closing {
    fn finish(&mut self) -> Result<()> {
        if let Some(broker) = self.0.take() {
            broker.group().wait_until_empty()?;
            broker.finish()?;
        }
        Ok(())
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            tracing::error!("Could not retire the managed launch: {error}");
        }
    }
}
