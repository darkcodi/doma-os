//! Only the unprivileged copy of this installed launcher speaks to the
//! owner's session bus. Its parent keeps the group, display and kernel rules.
use super::LIMIT;
use anyhow::{Context, Result, ensure};
use doma_bus::PERMISSIONS;
use doma_launch_proof::{picker, registered_peer};
use doma_permissions::Start;
use rustix::process::{Pid, PidfdFlags, geteuid, getuid, pidfd_open};
use std::{
    fs, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
};
use tokio::{io::unix::AsyncFd, time::timeout};
use zbus::{Connection, connection::Builder, names::OwnedUniqueName};

mod owner;
pub use owner::owner_client;

const MODE: &str = "--owner-client";
const ROOM: &str = "doma-room";
const SERVICE: &str = "doma-permission-service";
type Pins = (OwnedUniqueName, u32, zbus::OwnedFd, u32, zbus::OwnedFd);

fn installed(fd: &OwnedFd, pid: u32, owner: u32, name: &str) -> Result<()> {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    let users = status.lines().find_map(|line| line.strip_prefix("Uid:"));
    ensure!(
        users.is_some_and(|ids| ids
            .split_whitespace()
            .map(|id| id.parse::<u32>().ok())
            .eq([Some(owner); 4]))
            && doma_who::is_in_a_system(Path::new(&format!("/proc/{pid}/exe")), name)
            && registered_peer(fd.as_fd(), pid)?.is_none()
    );
    Ok(())
}

fn watch(fd: OwnedFd) -> Result<AsyncFd<OwnedFd>> {
    // SAFETY: the registration owns its pidfd until deregistration.
    Ok(unsafe { AsyncFd::register(fd)? })
}

struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        // This is our own unreaped child, including on failed setup or Cancel.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) struct Client {
    _helper: Helper,
    line: Connection,
    child: AsyncFd<OwnedFd>,
    permissions: AsyncFd<OwnedFd>,
    portal: AsyncFd<OwnedFd>,
}

impl Client {
    pub(super) async fn open(
        request: &Start,
        owner: u32,
        gid: u32,
    ) -> Result<(Self, Connection, OwnedUniqueName, OwnedFd)> {
        ensure!(getuid().is_root() && geteuid().is_root());
        ensure!(![0, u32::MAX].contains(&owner) && ![0, u32::MAX].contains(&gid));
        let exe = Path::new("/proc/self/exe");
        ensure!(doma_who::is_in_a_system(exe, ROOM));
        let (line, socket) = UnixStream::pair()?;
        let mut command = Command::new(exe);
        command
            .arg(MODE)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::from(OwnedFd::from(socket)))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: only syscalls between fork and exec. Drop all three IDs,
        // including the saved ones, before loading the owner-side program.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() < 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        3u32,
                        u32::MAX,
                        libc::CLOSE_RANGE_CLOEXEC,
                    ) < 0
                    || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                    || libc::setgroups(0, std::ptr::null()) < 0
                    || libc::setresgid(gid, gid, gid) < 0
                    || libc::setresuid(owner, owner, owner) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let helper = Helper(command.spawn()?);
        drop(command);
        let pid = helper.0.id();
        let child = pidfd_open(Pid::from_child(&helper.0), PidfdFlags::empty())?;
        let ours = fs::metadata(exe)?;
        let theirs = fs::metadata(format!("/proc/{pid}/exe"))?;
        ensure!((ours.dev(), ours.ino()) == (theirs.dev(), theirs.ino()));
        installed(&child, pid, owner, ROOM)?;
        let child = watch(child)?;
        let (line, (name, service_pid, permissions, portal_pid, portal)) = timeout(LIMIT, async {
            let line = Builder::unix_stream(line).p2p().build().await?;
            let pins: Pins = line
                .call_method(
                    None::<&str>,
                    PERMISSIONS.path,
                    Some(PERMISSIONS.interface),
                    "Bind",
                    &serde_json::to_string(request)?,
                )
                .await?
                .body()
                .deserialize()?;
            Ok::<_, anyhow::Error>((line, pins))
        })
        .await??;
        let permissions = OwnedFd::from(permissions);
        let portal = OwnedFd::from(portal);
        installed(&permissions, service_pid, owner, SERVICE)?;
        ensure!(registered_peer(portal.as_fd(), portal_pid)?.is_none());
        picker::verify_installed_portal(portal.as_fd(), owner)?;
        let client = Self {
            _helper: helper,
            child,
            line: line.clone(),
            permissions: watch(permissions)?,
            portal: watch(portal.try_clone()?)?,
        };
        Ok((client, line, name, portal))
    }

    pub(super) async fn lost(&self) {
        tokio::select! {
            _ = self.line.closed() => (),
            _ = self.child.readable() => (),
            _ = self.permissions.readable() => (),
            _ = self.portal.readable() => (),
        }
    }
}

// The private pair has no message bus assigning a sender to its signals.
// On a bus keep the proxy's normal sender and owner checks.
pub(super) async fn changes(
    proxy: &doma_bus::PermissionsProxy<'static>,
) -> Result<impl futures_util::Stream<Item = zbus::Result<String>>> {
    use futures_util::{StreamExt, future::Either};
    let bus = proxy.inner().connection();
    if bus.is_bus() {
        return Ok(Either::Left(
            proxy
                .receive_permissions_changed()
                .await?
                .map(|signal| Ok(signal.args()?.app)),
        ));
    }
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path(PERMISSIONS.path)
        .interface(PERMISSIONS.interface)
        .member("PermissionsChanged")
        .build()?;
    let events = zbus::MessageStream::for_match_rule(rule, bus, None).await?;
    Ok(Either::Right(
        events.map(|event| event?.body().deserialize()),
    ))
}
