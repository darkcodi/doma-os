//! One launch path. The authorized guest uses a fresh home. Only the trusted
//! catalog can attest that a particular installed image keeps all its state
//! under XDG and accepts a changed profile path.
use super::{Broker, Live};
use crate::workflow::profile::{self, Staged};
use anyhow::{Result, ensure};
use doma_launch_proof::launch::{self, Tool, Verified, Xdg};
use doma_permissions::Verdict;
use std::{
    ffi::OsString,
    fs,
    os::fd::{AsFd, OwnedFd},
    path::Path,
};
use tokio::net::UnixDatagram;

mod remembered;

/// A one-use check by the trusted launcher, before asking the permission
/// service to start this verified image. The catalog must independently
/// know that the install is new and that the program observes XDG.
pub struct FirstXdg<'a> {
    image: &'a Verified,
    client: zbus::Connection,
    service: zbus::names::OwnedUniqueName,
}

impl<'a> FirstXdg<'a> {
    pub async fn before_start(
        service: &doma_bus::PermissionsProxy<'_>,
        app: &str,
        image: &'a Verified,
    ) -> Result<Self> {
        image.for_app(app)?;
        let destination = service
            .inner()
            .destination()
            .as_str()
            .to_owned()
            .try_into()?;
        no_record(service, app).await?;
        let client = service.inner().connection().clone();
        ensure!(!client.is_bus() || client.unique_name().is_some());
        Ok(Self {
            image,
            client,
            service: destination,
        })
    }

    pub async fn launch(
        self,
        broker: &Broker,
        live: &Live,
        gid: u32,
        args: &[OsString],
        tools: &[Tool],
    ) -> Result<(OwnedFd, UnixDatagram)> {
        let client = live.service.inner().connection();
        ensure!(
            // Clones of this connection share the exact GUID allocation.
            // A private peer has no bus-assigned name.
            std::ptr::eq(client.server_guid(), self.client.server_guid())
                && live.service.inner().destination().as_str() == self.service.as_str()
        );
        broker
            .start(live, self.image, gid, args, tools, Home::NewXdg)
            .await
    }
}

// App alone returns defaults for both a new app and a saved record with
// no choices. Apps includes old, imported and legacy records.
pub(super) async fn no_record(service: &doma_bus::PermissionsProxy<'_>, app: &str) -> Result<()> {
    let known: Vec<doma_permissions::App> =
        serde_json::from_str(&tokio::time::timeout(super::LIMIT, service.apps()).await??)?;
    ensure!(
        known
            .iter()
            .all(|old| doma_permissions::is_app(&old.app) && old.app != app)
    );
    Ok(())
}

enum Home<'a> {
    Fresh,
    SignIn(&'a launch::Callback),
    NewXdg,
    XdgSignIn(&'a launch::Callback),
    Xdg(Option<&'a launch::Startup>),
}

fn fresh(home: &Path) -> Result<()> {
    for entry in fs::read_dir(home)? {
        ensure!(
            !entry?.file_name().as_encoded_bytes().starts_with(b"."),
            "This home still needs its room."
        );
    }
    Ok(())
}

/// The caller can choose an ID only. Pin the system guard's unique
/// connection and use that one connection for the complete answer.
async fn installed_image(app: &str) -> Result<Verified> {
    let bus = zbus::connection::Builder::address("unix:path=/run/dbus/system_bus_socket")
        .build()
        .await?;
    let daemon = zbus::fdo::DBusProxy::new(&bus).await?;
    let owner = daemon
        .get_name_owner(doma_bus::GUARD.bus.try_into()?)
        .await?;
    ensure!(
        daemon
            .get_connection_unix_user(owner.inner().to_owned().into())
            .await?
            == 0
    );
    let guard = doma_bus::GuardFilesProxy::builder(&bus)
        .destination(owner)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let (id, path, digest) = guard.installed(app).await?;
    check_install(app, &id, Path::new(&path))?;
    Ok(
        tokio::task::spawn_blocking(move || Verified::open(&id, Path::new(&path), &digest))
            .await??,
    )
}

fn check_install(app: &str, id: &str, path: &Path) -> Result<()> {
    ensure!(id == app && doma_permissions::Source::of(app) == doma_permissions::Source::Nixpkgs);
    ensure!(
        path.parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "bin")
            && path.ancestors().nth(3) == Some(Path::new("/nix/store"))
            && doma_guard::files::InStore::of(path).is_some()
    );
    Ok(())
}

impl Broker {
    /// Before creating the group, pin a verified direct Nix app for an
    /// ordinary open. Any missing evidence leaves it in its room.
    pub async fn installed(app: &str) -> Result<Verified> {
        ensure!(rustix::process::geteuid().is_root() && doma_permissions::is_app(app));
        tokio::time::timeout(super::LIMIT, installed_image(app)).await?
    }

    /// The dispatcher and supervised guest use only this entry.
    pub async fn launch(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        tools: &[Tool],
    ) -> Result<(OwnedFd, UnixDatagram)> {
        self.start(live, image, gid, args, tools, Home::Fresh).await
    }

    /// Only a paired caller can receive the reserved loopback listener.
    pub async fn launch_sign_in(
        &self,
        live: &Live,
        handoff: &crate::workflow::sign_in::Handoff<'_>,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        slot: &launch::Callback,
    ) -> Result<(OwnedFd, UnixDatagram)> {
        ensure!(!self.browser && std::ptr::eq(handoff.caller, &live.who));
        self.start(live, image, gid, args, &[], Home::SignIn(slot))
            .await
    }

    /// As for launch_xdg, the trusted launcher has checked this image and
    /// its existing session. The browser never receives the callback slot.
    pub async fn launch_sign_in_xdg(
        &self,
        live: &Live,
        handoff: &crate::workflow::sign_in::Handoff<'_>,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        slot: &launch::Callback,
    ) -> Result<(OwnedFd, UnixDatagram)> {
        ensure!(!self.browser && std::ptr::eq(handoff.caller, &live.who));
        self.start(live, image, gid, args, &[], Home::XdgSignIn(slot))
            .await
    }

    /// A trusted launcher has established XDG support for this exact image.
    /// Never select this from app arguments, an environment flag or the picker.
    pub async fn launch_xdg(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        tools: &[Tool],
    ) -> Result<(OwnedFd, UnixDatagram)> {
        self.start(live, image, gid, args, tools, Home::Xdg(None))
            .await
    }

    /// Only for the disposable GTK guest. The low-level launcher checks
    /// the driver path and permits its private pipe only with the display.
    pub async fn launch_calculator_check(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
    ) -> Result<(OwnedFd, UnixDatagram, launch::Startup)> {
        ensure!(live.who.app == "galculator");
        let sample = launch::Startup::new()?;
        let (exit, line) = self
            .start(live, image, gid, &[], &[], Home::Xdg(Some(&sample)))
            .await?;
        Ok((exit, line, sample))
    }

    /// Only for the disposable signed guest, without arguments or tools.
    #[cfg(feature = "downloaded-proof")]
    pub async fn launch_signed_check(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
    ) -> Result<(OwnedFd, UnixDatagram, launch::Startup)> {
        let sample = launch::Startup::new()?;
        let (exit, line) = self
            .start(live, image, gid, &[], &[], Home::Xdg(Some(&sample)))
            .await?;
        Ok((exit, line, sample))
    }

    /// A dedicated thread drops all root credentials. Never do this on an
    /// executor thread that will later serve a different owner or app.
    async fn stage(&self, live: &Live, gid: u32, first: bool) -> Result<Staged> {
        use rustix::{
            process::{Gid, Uid},
            thread,
        };
        let uid = Uid::from_raw(self.group.owner());
        let gid = Gid::from_raw(gid);
        let home = self.home.clone();
        let who = self.group.identity().clone();
        let answers = live.answers().borrow().0.clone();
        let (send, receive) = tokio::sync::oneshot::channel();
        std::thread::Builder::new().spawn(move || {
            let inspect = || -> std::io::Result<_> {
                thread::set_thread_groups(&[])?;
                thread::set_thread_res_gid(gid, gid, gid)?;
                thread::set_thread_res_uid(uid, uid, uid)?;
                use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
                let home = openat2(
                    CWD,
                    home,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS,
                )?;
                if first {
                    profile::initialize(&who, home.as_fd(), &answers)
                } else {
                    profile::reopen(&who, home.as_fd(), &answers)
                }
            };
            let _ = send.send(inspect());
        })?;
        let staged = receive.await??;
        ensure!(staged.who == live.who && self.group.identity() == &staged.who);
        Ok(staged)
    }

    /// Call once, inside run after subscription. A refusal leaves that
    /// executable blocked, independent of the app's file or link rights.
    async fn start(
        &self,
        live: &Live,
        image: &Verified,
        gid: u32,
        args: &[OsString],
        tools: &[Tool],
        home: Home<'_>,
    ) -> Result<(OwnedFd, UnixDatagram)> {
        ensure!(
            self.group.identity() == &live.who
                && gid != 0
                && gid != u32::MAX
                && self.group.owner() != u32::MAX
        );
        let program = image.for_app(&live.who.app)?;
        let downloaded = live.who.app.starts_with("download.debian.");
        #[cfg(not(feature = "downloaded-proof"))]
        let resources = {
            ensure!(!downloaded, "This download still needs its room.");
            None
        };
        #[cfg(feature = "downloaded-proof")]
        let resources = if downloaded {
            let package = self
                .package
                .get()
                .ok_or_else(|| anyhow::anyhow!("Missing signed package."))?;
            // Neither an independently selected ELF nor an argument can
            // replace the app that came with the bundled runtime.
            ensure!(std::ptr::eq(image, &package.image) && args.is_empty());
            Some(&package.resources)
        } else {
            None
        };
        if let Home::Fresh | Home::SignIn(_) = home {
            fresh(&self.home)?;
        }
        let mut allowed = Vec::new();
        for tool in tools {
            let request = tool.request();
            if live.gate.may(request.clone()).await == Verdict::Yes {
                match live.gate.peek(&request) {
                    Verdict::Yes => allowed.push((tool, false)),
                    Verdict::Ask => allowed.push((tool, true)),
                    _ => {}
                }
            }
        }
        let profile = match home {
            Home::Fresh | Home::SignIn(_) => None,
            Home::NewXdg | Home::Xdg(_) | Home::XdgSignIn(_) => {
                let staged = self.stage(live, gid, matches!(home, Home::NewXdg)).await?;
                ensure!(self.profile.set(staged).is_ok());
                self.profile.get()
            }
        };
        let xdg = profile.map(|profile| Xdg {
            who: &profile.who,
            machine: profile.machine.as_fd(),
            roots: &profile.roots,
        });
        let (exit, line) = self.projects.with(|projects| -> Result<_> {
            projects.runtime()?;
            projects.executable(program, false)?;
            for &(tool, once) in &allowed {
                projects.executable(tool.file(), once)?;
            }
            if let Some(profile) = &xdg {
                projects.profile(
                    profile.who.group,
                    self.group.owner(),
                    profile.roots,
                    profile.machine,
                )?;
            }
            if let Some(display) = &live.display {
                let [_, compositor] = display.processes();
                projects.display(live.who.group, compositor)?;
            }
            remembered::restore(live, projects, &self.home, self.group.owner())?;
            #[cfg(feature = "push-proof")]
            let push = live.ssh.as_ref().and_then(|_| {
                let tool = |name: &str| {
                    allowed.iter().find_map(|&(tool, once)| {
                        (!once && tool.is_installed_as(name)).then_some(tool)
                    })
                };
                Some([tool("git")?, tool("ssh")?])
            });
            Ok(launch::start(
                &self.group,
                image,
                gid,
                &self.home,
                args,
                xdg,
                launch::Channels {
                    callback: match home {
                        Home::SignIn(slot) | Home::XdgSignIn(slot) => Some(slot),
                        _ => None,
                    },
                    startup: match home {
                        Home::Fresh | Home::SignIn(_) | Home::XdgSignIn(_) | Home::NewXdg => None,
                        Home::Xdg(sample) => sample,
                    },
                    display: live.display.as_ref(),
                    projects: Some(projects),
                    build: live.build.as_ref(),
                    ssh: live.ssh.as_ref(),
                    capture_daemon: live
                        .capture
                        .as_ref()
                        .and_then(|endpoint| endpoint.daemon.as_ref()),
                    capture: live
                        .capture
                        .as_ref()
                        .map(|endpoint| endpoint.listener(gid))
                        .transpose()?,
                    #[cfg(feature = "push-proof")]
                    push,
                    #[cfg(not(feature = "push-proof"))]
                    push: None,
                    cargo: allowed
                        .iter()
                        .find_map(|&(tool, _)| tool.is_guest_cargo().then_some(tool)),
                    package: resources,
                },
            )?)
        })?;
        line.set_nonblocking(true)?;
        Ok((exit, UnixDatagram::from_std(line)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_reply_must_name_the_requested_nix_app_and_direct_image() {
        let file = Path::new("/nix/store/01234567890123456789012345678901-paint-2.0/bin/paint");
        assert!(check_install("org.Paint", "org.Paint", file).is_ok());
        assert!(check_install("org.Paint", "paint", file).is_err());
        assert!(check_install("download.paint", "download.paint", file).is_err());
        assert!(check_install("paint", "paint", Path::new("/usr/bin/paint")).is_err());
        assert!(check_install("paint", "paint", &file.join("bin/paint")).is_err());
    }

    #[test]
    fn an_existing_profile_keeps_its_room() -> Result<()> {
        let home = tempfile::tempdir()?;
        fs::create_dir(home.path().join("project"))?;
        fresh(home.path())?;
        for hidden in [".local/share/doma/rooms/one/home", ".mozilla"] {
            let home = tempfile::tempdir()?;
            fs::create_dir_all(home.path().join(hidden))?;
            ensure!(fresh(home.path()).is_err());
        }
        Ok(())
    }
}
