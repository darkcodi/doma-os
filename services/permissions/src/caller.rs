//! Which program of Doma a caller is. A room filters the bus. A managed
//! app and its tools can never speak for Doma, even if running its code.

use crate::places::Places;
use doma_launch_proof::{Identity, active, registered_peer};
use rustix::event::{PollFd, PollFlags, poll};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zbus::names::UniqueName;

/// Runs an app. It may start one, and ask for it.
pub const ROOM: &str = "doma-room";
/// Shows file dialogs and the like. It asks for the app that has called it.
pub const PORTAL: &str = "doma-portal";
/// Any program can run it, so it speaks for whoever did.
const COMMAND: &str = "doma";

/// Keep the bus's original process through a change of build, a question,
/// and the whole run. Opening a new pidfd by number cannot prove who sent it.
#[derive(Debug)]
pub struct Process {
    pub(crate) pid: u32,
    held: OwnedFd,
    original: bool,
    path: PathBuf,
}

impl Process {
    pub(crate) async fn of(bus: &zbus::Connection, name: &UniqueName<'_>) -> Option<Arc<Self>> {
        let dbus = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        let known = dbus
            .get_connection_credentials(name.to_owned().into())
            .await
            .ok()?;
        let pid = known.process_id()?;
        let held = known.into_process_fd().map(OwnedFd::from);
        Self::from_bus(pid, held, active(), registered_peer).map(Arc::new)
    }

    fn from_bus(
        pid: u32,
        held: Option<OwnedFd>,
        managed: bool,
        lookup: impl FnOnce(BorrowedFd<'_>, u32) -> std::io::Result<Option<Identity>>,
    ) -> Option<Self> {
        let original = held.is_some();
        let held = match held {
            Some(held) => held,
            None if !managed => doma_who::hold(pid.try_into().ok()?)?,
            None => return None,
        };
        let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        let process = Self {
            pid,
            held,
            original,
            path,
        };
        process.verified(managed, lookup).then_some(process)
    }

    fn verified(
        &self,
        managed: bool,
        lookup: impl FnOnce(BorrowedFd<'_>, u32) -> std::io::Result<Option<Identity>>,
    ) -> bool {
        if managed {
            return self.original && matches!(lookup(self.held.as_fd(), self.pid), Ok(None));
        }
        let mut exit = [PollFd::new(&self.held, PollFlags::IN)];
        poll(&mut exit, Some(&rustix::time::Timespec::default())) == Ok(0)
    }

    pub(crate) fn live(&self) -> bool {
        std::fs::read_link(format!("/proc/{}/exe", self.pid)).is_ok_and(|now| now == self.path)
            && self.verified(active(), registered_peer)
    }

    /// The connection itself can outlive its creator.
    pub(crate) async fn exited(&self) {
        // SAFETY: The immutable borrow keeps the same pidfd open until this watch is dropped.
        if let Ok(exit) = unsafe { tokio::io::unix::AsyncFd::register(self.held.as_fd()) } {
            let _ = exit.readable().await;
        }
    }
}

/// The program behind a name on the bus, such as `doma-settings`. `None` if it isn't one of this Doma.
pub async fn program(
    bus: &zbus::Connection,
    places: &Places,
    name: &UniqueName<'_>,
) -> Option<(String, Arc<Process>)> {
    let process = Process::of(bus, name).await?;
    if let Some(name) = ours(&places.programs, &process.path) {
        return Some((name, process));
    }
    // After an update in the middle of a session, this may be the service from before, and the windows are new.
    let session = doma_bus::SessionProxy::builder(bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let build = PathBuf::from(session.build().await.ok()?);
    if !build.is_absolute() {
        return None;
    }
    let name = ours(&build.join("bin"), &process.path)?;
    process.live().then_some((name, process))
}

/// Whether the owner changes answers in it: Control Panel, and the tab **Apps** of a folder. No other program of Doma has a reason to, and
/// some of them do what others tell them.
pub fn is_window(program: &str) -> bool {
    ["doma-settings", "doma-explorer"].contains(&program)
}

/// The name of a program if it is one of those in `programs`, which can also have links to them. A program that runs is known by where
/// it really is.
fn ours(programs: &Path, program: &Path) -> Option<String> {
    let name = program.file_name()?.to_str()?;
    // Nix can put a small starter in front of a program, which then is `.doma-explorer-wrapped`.
    let inner = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix("-wrapped"));
    let name = inner.unwrap_or(name);
    if name == COMMAND || !name.starts_with("doma-") {
        return None;
    }
    let linked = programs.join(name).canonicalize().ok();
    let is_ours = program.parent() == Some(programs)
        || linked.is_some_and(|linked| linked.parent() == program.parent());
    is_ours.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_original_unmanaged_peer_can_speak_for_doma() {
        let pid = std::process::id();
        let held = || doma_who::hold(pid.cast_signed());
        let legacy = Process::from_bus(pid, None, false, registered_peer).unwrap();
        assert!(!legacy.verified(true, registered_peer));
        assert!(Process::from_bus(pid, None, true, registered_peer).is_none());
        assert!(Process::from_bus(pid, held(), true, registered_peer).is_some());
        let tool = Identity {
            app: "app.one".into(),
            group: 15,
        };
        assert!(Process::from_bus(pid, held(), true, |_, _| Ok(Some(tool))).is_none());
        assert!(
            Process::from_bus(pid, held(), true, |_, _| Err(
                std::io::ErrorKind::PermissionDenied.into()
            ))
            .is_none()
        );
        let file = std::fs::File::open("/dev/null").unwrap();
        assert!(Process::from_bus(pid, Some(file.into()), true, registered_peer).is_none());
    }

    #[tokio::test]
    async fn a_question_cannot_outlive_the_original_process() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let pid = child.id();
        let held = doma_who::hold(pid.cast_signed());
        let peer = Process::from_bus(pid, held, true, registered_peer).unwrap();
        assert!(peer.live());
        drop(child.stdin.take());
        tokio::time::timeout(std::time::Duration::from_secs(5), peer.exited())
            .await
            .unwrap();
        assert!(child.wait().unwrap().success());
        assert!(!peer.live());
    }

    #[test]
    fn only_programs_of_this_build_are_known() {
        let ours = |path: &str| ours(Path::new("/nix/store/x-doma/bin"), Path::new(path));
        let settings = Some("doma-settings".to_owned());
        assert_eq!(ours("/nix/store/x-doma/bin/doma-settings"), settings);
        assert_eq!(
            ours("/nix/store/x-doma/bin/.doma-settings-wrapped"),
            settings
        );
        for other in [
            "/nix/store/x-doma/bin/doma",
            "/nix/store/y-doma/bin/doma-settings",
            "/nix/store/x-doma/bin/sub/doma-settings",
            "/nix/store/x-doma/bin/settings",
            "/usr/bin/bash",
        ] {
            assert_eq!(ours(other), None, "{other}");
        }
    }

    #[test]
    fn a_link_in_the_build_leads_to_a_program() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().canonicalize().unwrap();
        for bin in ["doma/bin", "room/bin", "other/bin"] {
            std::fs::create_dir_all(store.join(bin)).unwrap();
        }
        for program in ["room/bin/doma-room", "other/bin/doma-room"] {
            std::fs::write(store.join(program), "").unwrap();
        }
        let link = store.join("doma/bin/doma-room");
        std::os::unix::fs::symlink(store.join("room/bin/doma-room"), link).unwrap();
        let ours = |path: &str| ours(&store.join("doma/bin"), &store.join(path));
        assert_eq!(ours("room/bin/doma-room").as_deref(), Some(ROOM));
        assert_eq!(ours("other/bin/doma-room"), None);
    }
}
