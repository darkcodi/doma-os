//! A verified launch never reconnects after a desktop replacement. Both
//! processes, the control channel and the app must belong to this run.
use super::{End, Group, LIMIT, Live};
use crate::wayland;
use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::launch::Display;
use doma_who::display;
use rustix::{
    fs::{OFlags, fcntl_getfl, fstat},
    net::{
        SocketAddrUnix, SocketType, getsockname,
        sockopt::{socket_acceptconn, socket_type},
    },
};
use std::{
    ffi::OsStr,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::oneshot,
    time::timeout,
};

// Opening the path immediately after bind still leaves a race with another
// process of the owner. Ask Linux for the node of the actual listener. This
// needs CAP_NET_ADMIN in its network namespace. Without it, keep the room.
fn check_listener(listener: OwnedFd, pin: &OwnedFd, name: &str) -> Result<()> {
    let address = SocketAddrUnix::try_from(getsockname(&listener)?)?;
    let path = Path::new(OsStr::from_bytes(
        address.path_bytes().context("Unnamed display socket")?,
    ));
    ensure!(
        path.is_absolute()
            && path.ends_with(name)
            && socket_type(&listener)? == SocketType::STREAM
            && socket_acceptconn(&listener)?
    );
    // Linux <linux/un.h>: SIOCUNIXFILE = SIOCPROTOPRIVATE + 0.
    const SIOCUNIXFILE: libc::c_ulong = 0x89e0;
    // SAFETY: this AF_UNIX ioctl takes no pointer and returns a fresh fd.
    let raw = unsafe { libc::ioctl(listener.as_raw_fd(), SIOCUNIXFILE, 0) };
    if raw < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: the ioctl returned ownership of an O_PATH descriptor.
    let bound = unsafe { OwnedFd::from_raw_fd(raw) };
    rustix::io::fcntl_setfd(&bound, rustix::io::FdFlags::CLOEXEC)?;
    same_node(&bound, pin)
}

fn same_node(bound: &OwnedFd, pin: &OwnedFd) -> Result<()> {
    let file = fstat(bound)?;
    let given = fstat(pin)?;
    ensure!(
        fcntl_getfl(pin)?.contains(OFlags::PATH)
            && given.st_mode & libc::S_IFMT == libc::S_IFSOCK
            && given.st_nlink == 1
            && (file.st_dev, file.st_ino) == (given.st_dev, given.st_ino)
    );
    Ok(())
}

/// The abstract connection and both listening sockets stay behind. Only
/// these four descriptors can cross into the launcher's network namespace.
pub struct SessionDisplay {
    manager: OwnedFd,
    compositor: OwnedFd,
    wayland: OwnedFd,
    desktop: OwnedFd,
}

impl SessionDisplay {
    /// Consume once. Prove the processes and owner again for this group.
    pub fn attach(self, live: Live, group: &Group) -> Result<Live> {
        let Self {
            manager,
            compositor,
            wayland,
            desktop,
        } = self;
        let reader = doma_who::Reader::default();
        let session = reader
            .of_pidfd(manager.as_fd())
            .context("The session ended.")?;
        let child = reader
            .of_pidfd(compositor.as_fd())
            .context("The compositor ended.")?;
        ensure!(
            session.is_the_session()
                && matches!(child.programs.as_slice(), [_, parent] if parent.key() == session.first().key())
        );
        live.with_display(group, compositor, Some(manager), wayland, desktop)
    }
}

impl Live {
    /// For a trusted root launcher holding the login manager's independent
    /// pidfd. No session path, process number or app-supplied descriptor.
    pub async fn with_session_display(self, group: &Group, manager: OwnedFd) -> Result<Self> {
        ensure!(group.identity() == &self.who);
        Self::session_display(manager, group.owner())
            .await?
            .attach(self, group)
    }

    /// Use in the session network namespace. A broker that moves to a new
    /// one can take the result with it and attach it there.
    pub async fn session_display(manager: OwnedFd, owner: u32) -> Result<SessionDisplay> {
        ensure!(rustix::process::geteuid().is_root());
        let socket = display::connect(manager.as_fd(), owner)?;
        // SAFETY: a new nonblocking socket owned only by this registration.
        let socket = unsafe { AsyncFd::register(socket) }?;
        let [
            compositor,
            wayland,
            desktop,
            direct_listener,
            desktop_listener,
        ] = timeout(
            LIMIT,
            socket.async_io(Interest::READABLE, |fd| display::receive(fd.as_fd())),
        )
        .await??;
        drop(socket);
        check_listener(direct_listener, &wayland, "doma/wayland-direct")?;
        check_listener(desktop_listener, &desktop, "doma/desktop.sock")?;
        Ok(SessionDisplay {
            manager,
            compositor,
            wayland,
            desktop,
        })
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::{Mode, open};
    use std::os::unix::net::{UnixListener, UnixStream};

    #[test]
    fn no_replaced_node_swapped_listener_or_connected_socket() {
        let folder = tempfile::tempdir().unwrap();
        let direct = folder.path().join("doma/wayland-direct");
        let desktop = folder.path().join("doma/desktop.sock");
        std::fs::create_dir(folder.path().join("doma")).unwrap();
        let hold = |path: &Path| open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).unwrap();
        let listener = UnixListener::bind(&direct).unwrap();
        let _control = UnixListener::bind(&desktop).unwrap();
        let pin = hold(&direct);
        same_node(&hold(&direct), &pin).unwrap();
        assert!(same_node(&hold(&desktop), &pin).is_err());
        let client = UnixStream::connect(&direct).unwrap();
        assert!(check_listener(client.into(), &pin, "doma/wayland-direct").is_err());
        assert!(
            check_listener(
                listener.try_clone().unwrap().into(),
                &pin,
                "doma/desktop.sock"
            )
            .is_err()
        );
        std::fs::remove_file(&direct).unwrap();
        let _replacement = UnixListener::bind(&direct).unwrap();
        assert!(same_node(&hold(&direct), &pin).is_err());
        assert!(same_node(&pin, &pin).is_err());
        assert!(check_listener(listener.into(), &hold(&direct), "doma/wayland-direct").is_err());
    }

    #[test]
    #[ignore = "run only with unshare --user --map-root-user --net"]
    fn the_verified_nodes_work_in_another_network_namespace() -> Result<()> {
        use rustix::{
            net::{AddressFamily, socketpair, sockopt::set_socket_passcred},
            thread::{UnshareFlags, unshare_unsafe},
        };
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("doma");
        std::fs::create_dir(&path)?;
        let bind = |name| -> Result<_> {
            let path = path.join(name);
            let listener = UnixListener::bind(&path)?;
            listener.set_nonblocking(true)?;
            let pin = open(&path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?;
            Ok((listener, pin))
        };
        let (direct, wayland) = bind("wayland-direct")?;
        let (control, desktop) = bind("desktop.sock")?;
        let (server, client) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            display::FLAGS,
            None,
        )?;
        set_socket_passcred(&client, true)?;
        let own = doma_who::other_end(client.as_fd())?;
        display::to_root(
            server.as_fd(),
            [
                own.as_fd(),
                wayland.as_fd(),
                desktop.as_fd(),
                direct.as_fd(),
                control.as_fd(),
            ],
        )?;
        let [_, wayland, desktop, a, b] = display::receive(client.as_fd())?;
        drop((server, client));
        assert!(check_listener(a.try_clone()?, &desktop, "doma/wayland-direct").is_err());
        check_listener(a, &wayland, "doma/wayland-direct")?;
        check_listener(b, &desktop, "doma/desktop.sock")?;
        // SAFETY: change only this test thread's network namespace. It
        // continues to use the same file descriptor table.
        unsafe { unshare_unsafe(UnshareFlags::NEWNET)? };
        for (pin, listener) in [(wayland, direct), (desktop, control)] {
            let _app = UnixStream::connect(format!("/proc/self/fd/{}", pin.as_raw_fd()))?;
            listener.accept()?;
        }
        Ok(())
    }
}
