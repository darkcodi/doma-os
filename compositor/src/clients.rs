//! The programs that are connected.
//!
//! There are two doors, and sandboxes make more of them for their apps. Apps come through the usual one. Doma's own parts, such
//! as the taskbar and the lock screen, come through another socket and see the private protocols as well. A global that is
//! meant for them only is announced with a filter: `|client| clients::is_part(client)`.

use std::{
    collections::BTreeSet,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{Arc, Mutex, OnceLock},
};

use smithay::{
    reexports::wayland_server::{
        Client, Resource,
        backend::{ClientData, ClientId, DisconnectReason},
        protocol::wl_surface::WlSurface,
    },
    wayland::{compositor::CompositorClientState, security_context::SecurityContext},
};

use crate::state::State;
use doma_who::Sight;

/// How `doma-room` calls itself in a security context.
pub(crate) const ROOM: &str = "os.doma.Room";

/// Which door a program came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    /// A part of the desktop.
    Part,
    /// An app that came through the socket of its sandbox.
    Sandboxed,
}

/// Programs that have left and nobody has heard of yet, by their process.
pub(crate) type Left = Arc<Mutex<Vec<Option<i32>>>>;

/// What is known about a program. Smithay keeps its own notes in here, too.
#[derive(Debug)]
pub struct ClientState {
    pub kind: Kind,
    managed: Option<doma_launch_proof::Identity>,
    pub(crate) compositor: CompositorClientState,
    pid: OnceLock<i32>,
    /// It is the app proxy, which speaks for the app behind this connection.
    is_proxy: bool,
    /// What the sandbox has said about its app.
    sandbox: Option<SecurityContext>,
    /// That app's process, as the proxy says.
    behind: OnceLock<i32>,
    /// When the process was started, in the steps of the kernel's clock. A number is used again once its process is gone.
    start: OnceLock<Option<u64>>,
    /// Root has opened the connection, which the guard does for its window. See `services/guard/src/window.rs`.
    is_of_root: bool,
    /// The session has started it, or root. Every program of the owner can come through the door for the parts.
    is_real: bool,
    /// It may see everything: what somebody has copied, and what every window shows.
    may_look: bool,
    left: Left,
}

impl ClientState {
    fn process(&self) -> Option<i32> {
        self.behind.get().or(self.pid.get()).copied()
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _: ClientId) {}

    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            tracing::warn!(
                pid = self.process(),
                "A program broke the rules and was cut off: {error}"
            );
        }
        if let Ok(mut left) = self.left.lock() {
            left.push(self.process());
        }
    }
}

/// Whether it is a part of the desktop.
pub fn is_part(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.kind == Kind::Part)
}

/// The same for what types and clicks for the owner: only for a part that the session itself has started. Otherwise a program could type `sudo`
/// in Terminal.
pub fn is_real_part(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.kind == Kind::Part && state.is_real)
}

/// The same for whoever may read what somebody copies, and take pictures of every window. See `doma_who::Sight`.
pub fn may_look(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.kind == Kind::Part && state.may_look)
}

/// Whether the guard has opened this connection, for a question about root.
pub(crate) fn is_of_root(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.is_of_root)
}

/// Its process, from the kernel. A program can't lie about it. For an app behind the app proxy, the proxy has asked the
/// kernel.
pub fn pid(client: &Client) -> Option<i32> {
    client.get_data::<ClientState>()?.process()
}

/// The same, but only as long as that process runs.
pub(crate) fn living(client: &Client) -> Option<i32> {
    let state = client.get_data::<ClientState>()?;
    let start = (*state.start.get()?)?;
    state.process().filter(|pid| started(*pid) == Some(start))
}

/// The parts of `/proc/<pid>/stat` after the name, which can have anything in it. The first is the state.
fn stat(pid: i32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    Some(rest.split_whitespace().map(str::to_owned).collect())
}

pub(crate) fn started(pid: i32) -> Option<u64> {
    stat(pid)?.get(19)?.parse().ok()
}

/// Whether it is the app proxy.
pub fn is_proxy(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.is_proxy)
}

/// Whether it is an app in a sandbox, whoever made that.
pub(crate) fn is_sandboxed(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.kind == Kind::Sandboxed)
}

/// The key for clipboard decisions. Only the verified group can get a
/// managed key, even if another client supplies its own security context.
pub(crate) fn room(client: &Client) -> Option<Arc<str>> {
    let state = client.get_data::<ClientState>()?;
    if let Some(who) = &state.managed {
        return Some(who.clipboard().into());
    }
    let sandbox = state.sandbox.as_ref()?;
    if sandbox.sandbox_engine.as_deref() != Some(ROOM) {
        return None;
    }
    sandbox
        .app_id
        .as_deref()
        .filter(|id| !id.contains('/'))
        .map(Into::into)
}

/// What the sandbox of a surface says about itself: its engine, and the ID of the app.
pub fn sandbox(surface: &WlSurface) -> Option<(String, String)> {
    let client = surface.client()?;
    let state = client.get_data::<ClientState>()?;
    if let Some(who) = &state.managed {
        return Some((ROOM.into(), who.app.clone()));
    }
    let sandbox = state.sandbox.clone()?;
    Some((sandbox.sandbox_engine?, sandbox.app_id?))
}

/// The proxy says who is behind this connection. Counts once.
pub(crate) fn speaks_for(client: &Client, process: i32) -> bool {
    if let Some(state) = client.get_data::<ClientState>()
        && state.is_proxy
        && process > 0
    {
        let is_new = state.behind.set(process).is_ok();
        if is_new {
            let _ = state.start.set(started(process));
        }
        return is_new;
    }
    false
}

/// Whether a process runs the program of the app proxy.
fn is_program_proxy(pid: i32) -> bool {
    let program = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    // The kernel adds this once the file is replaced on the disk.
    name.trim_end_matches(" (deleted)") == "doma-app-proxy"
}

/// Whether a process is the app proxy: it runs that program, and the session manager started it, as it did this compositor.
/// The proxy may come from another build than this one, so its folder doesn't count.
fn runs_proxy(pid: i32) -> bool {
    if !is_program_proxy(pid) {
        return false;
    }
    let parent = stat(pid).and_then(|parts| parts.get(1)?.parse().ok());
    let own = rustix::process::getppid().map(|pid| pid.as_raw_nonzero().get());
    own.is_some() && parent == own
}

impl State {
    /// The processes of all programs that are connected, each one once.
    pub fn connected_processes(&self) -> BTreeSet<i32> {
        let backend = self.display_handle.backend_handle();
        let mut clients = Vec::new();
        // The list is locked meanwhile, so nothing else can be asked in there.
        backend.with_all_clients(|client| clients.push(client));
        clients
            .into_iter()
            .filter_map(|client| {
                let data = backend.get_client_data(client).ok()?;
                let state = data.downcast_arc::<ClientState>().ok()?;
                state.process()
            })
            .collect()
    }

    /// Takes in a program that has just connected.
    pub fn add_client(&mut self, stream: UnixStream, kind: Kind) -> Option<Client> {
        self.add(stream, kind, None, false)
    }

    /// The same for the portal, which has proven that this connection is its own, see `doma_desktop::sight`.
    pub(crate) fn add_proven(&mut self, stream: UnixStream) -> Option<Client> {
        self.add(stream, Kind::Part, None, true)
    }

    /// The same for an app that comes through the socket of its sandbox.
    pub(crate) fn add_sandboxed(&mut self, stream: UnixStream, sandbox: SecurityContext) {
        self.add(stream, Kind::Sandboxed, Some(sandbox), false);
    }

    /// Whether everything is there for this process over any connection.
    fn may_look(&self, pid: i32) -> bool {
        match (self.sight)(pid) {
            Sight::Everything => true,
            Sight::Proven => {
                // For its own dialogs, that is enough. One from before an update can't do more until it starts again, and is gone 30 seconds
                // after its last question.
                tracing::info!(
                    pid,
                    "The portal has connected without a proof, so this connection sees no windows and nothing that is copied."
                );
                false
            }
            Sight::Nothing => false,
        }
    }

    fn add(
        &mut self,
        stream: UnixStream,
        kind: Kind,
        sandbox: Option<SecurityContext>,
        is_proven: bool,
    ) -> Option<Client> {
        // Before any privileged globals are announced. A managed process
        // cannot speak for another app or come through the desktop door.
        let managed = doma_launch_proof::peer(stream.as_fd()).ok()?;
        let kind = admitted(kind, managed.is_some())?;
        let peer = rustix::net::sockopt::socket_peercred(&stream).ok();
        let pid = peer.map(|peer| peer.pid.as_raw_nonzero().get());
        let is_of_root = peer.is_some_and(|peer| peer.uid.is_root());
        let is_room = sandbox
            .as_ref()
            .is_some_and(|sandbox| sandbox.sandbox_engine.as_deref() == Some(ROOM));
        let state = Arc::new(ClientState {
            kind,
            managed,
            is_proxy: pid.is_some_and(|pid| match kind {
                Kind::App => self.app_proxy == Some(pid) || runs_proxy(pid),
                // Each room has a proxy of its own, and lets its app through to nothing else.
                Kind::Sandboxed => {
                    is_room && (self.app_proxy == Some(pid) || is_program_proxy(pid))
                }
                Kind::Part => false,
            }),
            is_of_root,
            is_real: is_of_root
                || kind == Kind::Part && pid.is_some_and(|pid| doma_who::is_fellow_part(pid, None)),
            may_look: is_proven || kind == Kind::Part && pid.is_some_and(|pid| self.may_look(pid)),
            sandbox,
            behind: OnceLock::new(),
            start: OnceLock::new(),
            compositor: CompositorClientState::default(),
            pid: OnceLock::new(),
            left: self.left.clone(),
        });
        // An app that is busy for a moment reads the rest later, see [`crate::answers`]. The kernel gives as much as it allows.
        let _ = rustix::net::sockopt::set_socket_send_buffer_size(&stream, 1 << 20);
        match self.display_handle.insert_client(stream, state.clone()) {
            Ok(client) => {
                if let Ok(credentials) = client.get_credentials(&self.display_handle) {
                    let _ = state.pid.set(credentials.pid);
                    if !state.is_proxy {
                        let _ = state.start.set(started(credentials.pid));
                    }
                    if kind == Kind::App && !state.is_proxy {
                        self.recognize_clipboard_helper(&client);
                    }
                }
                Some(client)
            }
            Err(error) => {
                tracing::warn!("A program couldn't connect: {error}");
                None
            }
        }
    }
}

fn admitted(kind: Kind, managed: bool) -> Option<Kind> {
    match (managed, kind) {
        (false, _) => Some(kind),
        (true, Kind::App) => Some(Kind::Sandboxed),
        (true, Kind::Part | Kind::Sandboxed) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_managed_peer_cannot_choose_another_identity_or_the_desktop_door() {
        assert_eq!(admitted(Kind::Part, true), None);
        assert_eq!(admitted(Kind::Sandboxed, true), None);
        assert_eq!(admitted(Kind::App, true), Some(Kind::Sandboxed));
        assert_eq!(admitted(Kind::Part, false), Some(Kind::Part));
        let mut peer = doma_launch_proof::Identity {
            group: 7,
            app: "a".into(),
        };
        let first = peer.clipboard();
        peer.group += 1;
        assert_ne!(first, peer.clipboard());
        assert!(first.contains('/'));
    }
}
