//! A task of `doma dev` has neither the user's keys nor a network. Its Cargo
//! launcher reads and writes its own files and runs the resulting programs *in*
//! that sandbox. It asks the coordinator outside for a single kind of connection:
//! one authenticated job on the already chosen PC. There is no host pathname,
//! server address or program in this interface.
//!
//! The coordinator rewrites the working copy key, keeps the report and handles
//! cancellation. Between typed requests and replies the compressed file streams
//! pass through in bounded pieces without another round of compression.
//!
//! The room of an app has the same line (`services/room/src/builds.rs`). There, each build has a process of its own outside,
//! `doma-build-server for-room`, which looks up what the owner has chosen in Build server. Everything from the room is hostile.

use crate::auth;
use crate::files;
use crate::history::{Record, Recorder, Side, Watch};
use crate::protocol::{Message, Request};
use crate::state::{Server, State, computer};
use crate::wire::{self, Wire};
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::Cancellation;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs::Permissions;
use std::io::{self, BufRead, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tempfile::TempDir;

pub const TASK_CHANNEL: &str = "DOMA_BUILD_CHANNEL";

const SEND: u8 = 1;
const READ: u8 = 2;
const REPLY: u8 = 3;
const LIMIT: usize = 16;
/// How a build from a room begins at the private socket. As a length it is too long, so an older server refuses it.
pub(crate) const ROOM: [u8; 4] = 0xffff_ff04u32.to_be_bytes();
/// Where the line shows in a room.
const ROOM_SOCKET: &str = "/run/doma-room/build.sock";
/// The first byte of an answer. Anything else is a no.
const NORMAL: u8 = 0;
const READY: u8 = 1;
const READY_OFFLINE: u8 = 3;

/// The server selected by the owner, fixed for the duration of one task.
#[derive(Clone, Debug)]
pub struct Destination {
    state: State,
    server: Server,
    source: Option<Source>,
    room: Option<Room>,
}

/// The app that builds from its room.
#[derive(Clone, Debug)]
struct Room {
    /// What people call it.
    name: String,
    /// The server is on this computer.
    local: bool,
    /// A build may name any address as the place of a dependency, and the server gets it. So this is for apps that may not go everywhere.
    offline: bool,
}

#[derive(Clone, Debug)]
struct Source {
    project: String,
    branch: String,
    commit: String,
}

impl Destination {
    pub fn configured() -> Result<Option<Self>> {
        if std::env::var_os("DOMA_BUILD_LOCAL").is_some_and(|v| v == "1") {
            return Ok(None);
        }
        let state = State::discover()?;
        let Some(server) = state.selected_remote()? else {
            ensure!(
                std::env::var_os("DOMA_BUILD_REMOTE").is_none_or(|v| v != "1"),
                "Add a remote build server first."
            );
            return Ok(None);
        };
        Ok(Some(Self {
            state,
            server,
            source: None,
            room: None,
        }))
    }

    /// A check on the laptop or another PC isn't the same check.
    pub fn identity(&self) -> &str {
        &self.server.key
    }

    /// A frozen checkout has no Git data. Show the original project, task
    /// branch and base commit in both monitors without mounting .git.
    pub fn frozen(&mut self, project: String, branch: String, commit: String) {
        self.source = Some(Source {
            project,
            branch,
            commit,
        });
    }

    /// One endpoint per sandbox. A private folder prevents other users from
    /// connecting. Only the socket itself is mounted inside a task.
    pub fn channel(&self, worktree: &Path, interactive: bool) -> Result<TaskChannel> {
        if self.source.is_some() {
            crate::source::check_frozen(worktree)?;
        }
        let folder = tempfile::Builder::new()
            .prefix("doma-build-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let listener = UnixListener::bind(folder.path().join("socket"))?;
        let (stop, end) = UnixStream::pair()?;
        let server = self.clone();
        let namespace = files::digest(worktree.as_os_str().as_encoded_bytes())?;
        let thread = thread::Builder::new()
            .name("task-builds".into())
            .spawn(move || {
                let active = AtomicUsize::new(0);
                thread::scope(|scope| {
                    while ready(&end, &listener) {
                        let Ok((socket, _)) = listener.accept() else {
                            break;
                        };
                        if active.load(Ordering::Relaxed) >= LIMIT {
                            continue;
                        }
                        active.fetch_add(1, Ordering::Relaxed);
                        let (server, namespace, end, active) = (&server, &namespace, &end, &active);
                        scope.spawn(move || {
                            let _ = server.handle(socket, namespace, interactive, end);
                            active.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                });
            })?;
        Ok(TaskChannel {
            folder,
            stop,
            thread: Some(thread),
        })
    }

    fn handle(
        &self,
        mut guest: UnixStream,
        namespace: &str,
        interactive: bool,
        end: &UnixStream,
    ) -> Result<()> {
        let abort = guest.try_clone()?;
        // Closing the task interrupts even an unfinished description or a
        // compiler that is silent. Only this connection is stopped.
        let peer = Mutex::new(None::<TcpStream>);
        let stop = Cancellation::default();
        thread::scope(|scope| {
            let watch = &peer;
            let cancel = stop.clone();
            scope.spawn(move || {
                let mut fds = [
                    PollFd::new(end, PollFlags::IN),
                    PollFd::new(&abort, PollFlags::RDHUP),
                ];
                while let Err(rustix::io::Errno::INTR) = poll(&mut fds, None) {}
                cancel.cancel();
                let _ = abort.shutdown(Shutdown::Both);
                if let Some(socket) = watch.lock().unwrap().as_ref() {
                    let _ = socket.shutdown(Shutdown::Both);
                }
            });
            let result = self.forward(&mut guest, namespace, interactive, &peer, &stop);
            let _ = guest.shutdown(Shutdown::Both);
            result
        })
    }

    fn connect(&self) -> Result<Wire> {
        if self.room.as_ref().is_some_and(|room| room.local) {
            let mut socket = UnixStream::connect(self.state.local_path()).context(
                "Cannot reach the local build server. Check Build server in Control Panel.",
            )?;
            crate::local::owner(&socket)?;
            socket.write_all(&ROOM)?;
            return Ok(Wire::plain(socket));
        }
        auth::connect(&self.state, &self.server)
            .context("Cannot reach the build server for this task")
    }

    /// What the sandbox has no say in.
    fn assign(&self, request: &mut Request, namespace: &str, interactive: bool) -> Result<()> {
        if let Some(source) = &self.source {
            request.project.clone_from(&source.project);
            request.branch.clone_from(&source.branch);
            request.commit.clone_from(&source.commit);
        }
        request.validate()?;
        request.key = files::digest(format!("task/{namespace}/{}", request.key).as_bytes())?;
        request.workspace_key.clone_from(&request.key);
        request.tools_key.clear();
        request.place = Default::default();
        request.client = computer();
        request.interactive = interactive;
        if let Some(room) = &self.room {
            // A room doesn't see the rule of this computer, and an app could send another one.
            request.young = crate::young::rule();
            if room.offline {
                request
                    .env
                    .insert("CARGO_NET_OFFLINE".into(), "true".into());
            }
        }
        Ok(())
    }

    fn forward(
        &self,
        guest: &mut UnixStream,
        namespace: &str,
        interactive: bool,
        peer: &Mutex<Option<TcpStream>>,
        stop: &Cancellation,
    ) -> Result<()> {
        // In a room, the launcher looks through the project only now.
        let patience = if self.room.is_some() { 600 } else { 60 };
        guest.set_read_timeout(Some(Duration::from_secs(patience)))?;
        guest.set_write_timeout(Some(Duration::from_secs(60)))?;
        let mut request: Request = wire::receive(guest)?;
        // Wait for the first reply request even if the PC is offline, so an
        // immediate error cannot overtake the guest's first write.
        let mut first = [0];
        guest.read_exact(&mut first)?;
        ensure!(first[0] == REPLY, "Missing build channel handshake.");
        guest.set_read_timeout(Some(Duration::from_secs(60)))?;
        let prepare = |request: &mut Request| self.assign(request, namespace, interactive);
        prepare(&mut request)?;
        let mut record = Recorder::start(
            &self.state,
            Record {
                project: request.project.clone(),
                branch: request.branch.clone(),
                commit: request.commit.clone(),
                client: request.client.clone(),
                server: self.server.name.clone(),
                server_id: self.server.key.clone(),
                args: request.display.clone(),
                by: self
                    .room
                    .as_ref()
                    .map(|room| room.name.clone())
                    .unwrap_or_default(),
                stage: "Connecting".into(),
                ..Record::default()
            },
        )?;
        record.record.transfer.scan_ms = request.scan_ms;
        let result = (|| -> Result<i32> {
            let mut server = self.connect()?;
            server.socket.set_read_timeout(None)?;
            server
                .socket
                .set_write_timeout(Some(Duration::from_secs(60)))?;
            *peer.lock().unwrap() = Some(server.socket.try_clone()?);
            // The task can end during authentication, while the watcher
            // cannot yet interrupt this connection.
            ensure!(!stop.cancelled(), "The task has ended.");
            let _watch = Watch::start(
                &self.state,
                &record.record.id,
                &server.socket,
                stop.clone(),
                Side::Laptop,
            )?;
            server.send(&request)?;
            request.changes = Default::default();
            record.stage("Sending changes")?;
            relay(guest, &mut server, &mut record, |next| {
                prepare(next)?;
                request.check_refresh(next)
            })
        })();
        match result {
            Ok(status) => record.finish(status),
            Err(error) => {
                // A lost connection to the PC is a failed job. Only an
                // explicit stop or a departed task means cancellation.
                let mut fds = [PollFd::new(&*guest, PollFlags::RDHUP)];
                let stopped = stop.cancelled()
                    || poll(&mut fds, Some(&Timespec::default())).is_ok_and(|n| n > 0);
                let message = if stopped {
                    record.finish(130)?;
                    Message::Cancelled(None)
                } else {
                    let _ = record.log(format!("{error:#}\n").as_bytes());
                    record.finish(101)?;
                    // The whole of it has the address of the other computer, which no room may learn.
                    Message::Error(match self.room {
                        Some(_) => error.to_string(),
                        None => format!("{error:#}"),
                    })
                };
                wire::send(guest, &message)
            }
        }
    }
}

/// One build of an app in a room, whose launcher is at the other end of `socket`. The owner has allowed the app to start Cargo.
pub fn for_room(mut socket: UnixStream, app: &str, name: String, offline: bool) -> Result<()> {
    let state = State::discover()?;
    state.settle()?;
    let (server, local) = match state.mode()? {
        crate::BuildMode::Normal => return Ok(socket.write_all(&[NORMAL])?),
        crate::BuildMode::Local => {
            let here = Server {
                name: computer(),
                address: ([127, 0, 0, 1], crate::PORT).into(),
                key: "local".into(),
                tailscale: false,
            };
            (here, true)
        }
        crate::BuildMode::Remote => (
            state
                .selected_remote()?
                .context("Add a remote build server first.")?,
            false,
        ),
    };
    socket.write_all(&[if offline { READY_OFFLINE } else { READY }])?;
    let destination = Destination {
        state,
        server,
        source: None,
        room: Some(Room {
            name,
            local,
            offline,
        }),
    };
    // With the room, its end of the socket goes, and that stops the build.
    let (_stop, end) = UnixStream::pair()?;
    let namespace = files::digest(format!("room/{app}").as_bytes())?;
    destination.handle(socket, &namespace, false, &end)
}

/// The way out of the room that this launcher is in.
pub(crate) enum Way {
    /// It isn't in one, or an older Doma has made it.
    None,
    /// The owner uses ordinary Cargo.
    Normal,
    Ready {
        socket: UnixStream,
        offline: bool,
    },
}

fn room_socket() -> PathBuf {
    // For tests, which have no room.
    std::env::var_os("DOMA_ROOM_BUILDS").map_or_else(|| ROOM_SOCKET.into(), PathBuf::from)
}

pub(crate) fn has_way_out() -> bool {
    room_socket().exists()
}

/// Waits while the owner is asked. Without an answer there is no build, and never another one in its place.
pub(crate) fn way_out() -> Result<Way> {
    if !has_way_out() {
        return Ok(Way::None);
    }
    const LOST: &str = "The build server can't be reached from the room of this app.";
    let mut socket = UnixStream::connect(room_socket()).context(LOST)?;
    let mut answer = [0];
    socket.read_exact(&mut answer).context(LOST)?;
    match answer[0] {
        NORMAL => Ok(Way::Normal),
        READY | READY_OFFLINE => Ok(Way::Ready {
            socket,
            offline: answer[0] == READY_OFFLINE,
        }),
        _ => bail!(
            "This app may not use the build server. App Permissions in Control Panel has the answer about cargo."
        ),
    }
}

fn ready(end: &UnixStream, listener: &UnixListener) -> bool {
    let mut fds = [
        PollFd::new(end, PollFlags::IN),
        PollFd::new(listener, PollFlags::IN),
    ];
    loop {
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            Ok(_) => return fds[0].revents().is_empty(),
            Err(_) => return false,
        }
    }
}

#[derive(Debug)]
pub struct TaskChannel {
    folder: TempDir,
    stop: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl TaskChannel {
    pub fn path(&self) -> PathBuf {
        self.folder.path().join("socket")
    }
}

impl Drop for TaskChannel {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn relay(
    guest: &mut UnixStream,
    server: &mut Wire,
    record: &mut Recorder,
    prepare: impl Fn(&mut Request) -> Result<()>,
) -> Result<i32> {
    let mut data = vec![0u8; u16::MAX as usize];
    let mut op = [REPLY];
    loop {
        match op[0] {
            SEND => {
                let size = wire::frame(guest, &mut data)?;
                server.write_all(&data[..size])?;
            }
            READ => {
                let bytes = server.fill_buf()?;
                let size = bytes.len();
                wire::put_frame(guest, bytes)?;
                server.consume(size);
            }
            REPLY => {
                let message: Message = server
                    .receive()
                    .context("Lost contact with the build server.")?;
                let status = match &message {
                    Message::Refresh | Message::Full | Message::Missing(_) => None,
                    Message::Ready(transfer) => {
                        record.record.transfer = transfer.clone();
                        record.stage("Waiting for the build server")?;
                        None
                    }
                    Message::Stage(text) => {
                        record.stage(text)?;
                        None
                    }
                    Message::Usage(sample) => {
                        record.usage(*sample)?;
                        None
                    }
                    Message::Output { text, .. } => {
                        record.log(text.as_bytes())?;
                        None
                    }
                    Message::Bytes { data, .. } => {
                        record.log(data)?;
                        None
                    }
                    Message::Artifacts { .. } => {
                        record.stage("Saving the results")?;
                        None
                    }
                    Message::Done(report, transfer) => {
                        record.record.report = Some(*report.clone());
                        record.record.transfer = transfer.clone();
                        Some(report.status)
                    }
                    Message::Cancelled(report) => {
                        record.record.report = report.clone().map(|r| *r);
                        Some(130)
                    }
                    Message::Error(message) => {
                        record.log(message.as_bytes())?;
                        Some(101)
                    }
                };
                wire::send(guest, &message)?;
                if matches!(message, Message::Refresh) {
                    // A fresh description crosses the same boundary as the
                    // first. The task may never choose a host worktree key.
                    let mut next: Request = wire::receive(guest)?;
                    prepare(&mut next)?;
                    record.record.branch.clone_from(&next.branch);
                    record.record.commit.clone_from(&next.commit);
                    record.record.transfer.scan_ms = next.scan_ms;
                    record.stage("Sending changes")?;
                    server.send(&next)?;
                }
                if let Some(code) = status {
                    return Ok(code);
                }
            }
            _ => bail!("Unknown build channel command."),
        }
        guest.read_exact(&mut op)?;
    }
}

/// A control message and a file stream share the same ordered connection.
pub(crate) trait Link: Write + BufRead + Sized {
    fn begin(&mut self, request: &Request) -> Result<()> {
        wire::send(self, request)
    }
    fn reply(&mut self) -> Result<Message> {
        wire::receive(self)
    }
}
impl Link for Wire {}

pub(crate) struct Guest {
    socket: UnixStream,
    data: Vec<u8>,
    start: usize,
    end: usize,
}

impl Guest {
    pub(crate) fn connect(path: &Path) -> Result<Self> {
        let socket =
            UnixStream::connect(path).context("The task's build channel is no longer available")?;
        Ok(Self::new(socket))
    }

    pub(crate) fn new(socket: UnixStream) -> Self {
        Self {
            socket,
            data: vec![0; u16::MAX as usize],
            start: 0,
            end: 0,
        }
    }
}

impl Link for Guest {
    fn begin(&mut self, request: &Request) -> Result<()> {
        wire::send(&mut self.socket, request)
    }
    fn reply(&mut self) -> Result<Message> {
        self.socket.write_all(&[REPLY])?;
        wire::receive(&mut self.socket)
    }
}

impl Write for Guest {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let size = buf.len().min(u16::MAX as usize);
        if size > 0 {
            self.socket.write_all(&[SEND])?;
            wire::put_frame(&mut self.socket, &buf[..size])?;
        }
        Ok(size)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

impl Read for Guest {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let data = self.fill_buf()?;
        let count = buf.len().min(data.len());
        buf[..count].copy_from_slice(&data[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl BufRead for Guest {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.start == self.end {
            self.socket.write_all(&[READ])?;
            self.end = wire::frame(&mut self.socket, &mut self.data)?;
            self.start = 0;
        }
        Ok(&self.data[self.start..self.end])
    }

    fn consume(&mut self, amount: usize) {
        self.start += amount.min(self.end - self.start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Changes;
    use std::net::TcpListener;

    fn request() -> Request {
        Request {
            live_usage: true,
            refresh: true,
            project: "example".into(),
            branch: "task/test".into(),
            commit: String::new(),
            client: "guest".into(),
            key: "0".repeat(64),
            workspace_key: "1".repeat(64),
            tools_key: "2".repeat(64),
            place: Default::default(),
            cwd: PathBuf::new(),
            scan_ms: 0,
            args: vec!["check".into()],
            display: vec!["check".into()],
            env: Default::default(),
            young: Default::default(),
            toolchain: None,
            explicit_toolchain: false,
            interactive: true,
            changes: Changes::new(Path::new("/no-previous-manifest"), &Default::default()).unwrap(),
        }
    }

    fn pair(home: &Path, listener: &TcpListener) -> Result<(Destination, State)> {
        let state = State::new(home.join("laptop"), home.join("cache"));
        let pc = State::new(home.join("pc"), home.join("pc-cache"));
        let code = pc.pairing_code()?;
        let server = thread::scope(|scope| -> Result<_> {
            let task = scope.spawn(|| auth::answer(&pc, listener.accept()?.0));
            let paired = state.connect(&listener.local_addr()?.to_string(), Some(&code))?;
            assert!(task.join().unwrap()?.is_none());
            Ok(paired)
        })?;
        Ok((
            Destination {
                state,
                server,
                source: None,
                room: None,
            },
            pc,
        ))
    }

    fn film(state: State) -> Destination {
        Destination {
            state,
            server: Server {
                name: "here".into(),
                address: ([127, 0, 0, 1], crate::PORT).into(),
                key: "local".into(),
                tailscale: false,
            },
            source: None,
            room: Some(Room {
                name: "Film".into(),
                local: true,
                offline: true,
            }),
        }
    }

    #[test]
    fn a_room_cannot_choose_its_worktree_rule_or_way_to_the_network() -> Result<()> {
        let home = tempfile::tempdir()?;
        let state = State::new(home.path().join("state"), home.path().join("cache"));
        let lies = || {
            let mut request = request();
            request.young.insert("CARGO_MADE_UP".into(), "0".into());
            request
                .env
                .insert("CARGO_NET_OFFLINE".into(), "false".into());
            request.place.home = "/home/owner/other".into();
            request
        };
        let mut first = lies();
        let film = film(state);
        film.assign(&mut first, &"a".repeat(64), false)?;
        assert_ne!(first.key, request().key);
        assert_eq!(first.workspace_key, first.key);
        assert!(first.tools_key.is_empty() && !first.interactive);
        assert_eq!(first.place.home, PathBuf::new());
        assert!(!first.young.contains_key("CARGO_MADE_UP"));
        assert_eq!(first.env["CARGO_NET_OFFLINE"], "true");
        // The same project of another app.
        let mut other = lies();
        film.assign(&mut other, &"b".repeat(64), false)?;
        assert_ne!(first.key, other.key);
        Ok(())
    }

    #[test]
    fn a_room_reaches_the_local_server_and_leaves_one_report() -> Result<()> {
        let home = tempfile::tempdir()?;
        let state = State::new(home.path().join("state"), home.path().join("cache"));
        let service = crate::Service::new(state.clone(), Default::default())?;
        let listener = state.local_listener()?;
        std::fs::write(
            state.settings_path(),
            serde_json::to_vec(&crate::Settings {
                enabled: true,
                ..Default::default()
            })?,
        )?;
        let film = film(state.clone());
        let (socket, app) = UnixStream::pair()?;
        let (_stop, end) = UnixStream::pair()?;
        let namespace = "a".repeat(64);
        thread::scope(|scope| -> Result<()> {
            let server = scope.spawn(|| service.handle_local(listener.accept()?.0));
            let outside = scope.spawn(|| film.handle(socket, &namespace, false, &end));
            app.set_read_timeout(Some(Duration::from_secs(10)))?;
            let mut guest = Guest::new(app);
            guest.begin(&request())?;
            assert!(matches!(guest.reply()?, Message::Missing(paths) if paths.is_empty()));
            // The app is closed, and its build goes.
            drop(guest);
            outside.join().unwrap().ok();
            server.join().unwrap().ok();
            Ok(())
        })?;
        let history = state.history()?;
        assert_eq!(history.len(), 1);
        assert_eq!(
            (history[0].by.as_str(), history[0].status),
            ("Film", Some(130))
        );
        assert!(state.running()?.is_empty());
        Ok(())
    }

    #[test]
    fn a_refresh_cannot_redirect_a_queued_command() -> Result<()> {
        let first = request();
        let mut revision = request();
        revision.commit = "new".into();
        first.check_refresh(&revision)?;
        let mut legacy = serde_json::to_value(&first)?;
        legacy.as_object_mut().unwrap().remove("refresh");
        let legacy: Request = serde_json::from_value(legacy)?;
        assert!(!legacy.refresh);
        assert!(legacy.check_refresh(&revision).is_err());
        for change in [
            |next: &mut Request| next.key = "a".repeat(64),
            |next: &mut Request| next.workspace_key = "a".repeat(64),
            |next: &mut Request| next.tools_key = "a".repeat(64),
            |next: &mut Request| next.args.push("--release".into()),
            |next: &mut Request| next.cwd = "..".into(),
            |next: &mut Request| drop(next.young.insert("A".into(), "0".into())),
        ] {
            let mut next = request();
            change(&mut next);
            assert!(first.check_refresh(&next).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_queued_task_keeps_its_assigned_worktree_and_commit() -> Result<()> {
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (mut destination, pc) = pair(home.path(), &listener)?;
        destination.frozen("original".into(), "task".into(), "trusted".into());
        thread::scope(|scope| -> Result<()> {
            let job = scope.spawn(|| -> Result<()> {
                let (mut wire, _) = auth::answer(&pc, listener.accept()?.0)?.unwrap();
                let first: Request = wire.receive()?;
                wire.send(&Message::Refresh)?;
                let next = wire.receive()?;
                first.check_refresh(&next)?;
                assert_ne!(next.key, request().key);
                assert_eq!(next.workspace_key, next.key);
                assert!(next.tools_key.is_empty());
                assert_eq!(next.commit, "trusted");
                wire.send(&Message::Cancelled(None))
            });
            let channel = destination.channel(home.path(), false)?;
            let mut guest = Guest::connect(&channel.path())?;
            guest
                .socket
                .set_read_timeout(Some(Duration::from_secs(5)))?;
            guest.begin(&request())?;
            assert!(matches!(guest.reply()?, Message::Refresh));
            let mut edit = request();
            edit.commit = "untrusted".into();
            guest.begin(&edit)?;
            assert!(matches!(guest.reply()?, Message::Cancelled(None)));
            drop(channel);
            job.join().unwrap()
        })?;
        assert_eq!(destination.state.history()?[0].commit, "trusted");
        Ok(())
    }

    #[test]
    fn live_usage_reaches_the_task_and_its_recorder_over_the_paired_connection() -> Result<()> {
        let mut legacy = serde_json::to_value(request())?;
        legacy.as_object_mut().unwrap().remove("live_usage");
        assert!(!serde_json::from_value::<Request>(legacy)?.live_usage);
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (destination, pc) = pair(home.path(), &listener)?;
        let sample = Some(crate::Usage {
            cpu_hundredths: Some(16_789),
            memory_bytes: Some(123_456),
        });
        thread::scope(|scope| -> Result<()> {
            let job = scope.spawn(|| -> Result<()> {
                let (mut wire, _) = auth::answer(&pc, listener.accept()?.0)?.unwrap();
                let input: Request = wire.receive()?;
                assert!(input.live_usage);
                wire.send(&Message::Stage("Building".into()))?;
                wire.send(&Message::Usage(sample))?;
                wire.send(&Message::Usage(None))?;
                wire.send(&Message::Cancelled(None))
            });
            let channel = destination.channel(home.path(), false)?;
            let mut guest = Guest::connect(&channel.path())?;
            guest
                .socket
                .set_read_timeout(Some(Duration::from_secs(5)))?;
            guest.begin(&request())?;
            assert!(matches!(guest.reply()?, Message::Stage(_)));
            assert!(matches!(guest.reply()?, Message::Usage(value) if value == sample));
            let active = destination.state.running()?;
            assert_eq!(active[0].server_id, destination.identity());
            assert_eq!(active[0].current_usage(), sample);
            assert!(matches!(guest.reply()?, Message::Usage(None)));
            assert_eq!(destination.state.running()?[0].current_usage(), None);
            assert!(matches!(guest.reply()?, Message::Cancelled(None)));
            drop(channel);
            job.join().unwrap()
        })?;
        assert!(destination.state.running()?.is_empty());
        Ok(())
    }

    #[test]
    fn a_project_on_another_computer_never_inherits_local_permissions() -> Result<()> {
        let request = request();
        assert_eq!(request.project_key("local")?, request.workspace_key);
        assert_eq!(request.tool_project_key("local")?, request.tools_key);
        assert_ne!(request.project_key("pc")?, request.tool_project_key("pc")?);
        assert_ne!(request.project_key("local")?, request.project_key("pc")?);
        assert_ne!(request.project_key("pc")?, request.project_key("laptop")?);
        Ok(())
    }

    #[test]
    fn an_unavailable_pc_and_a_partial_request_leave_no_live_job() -> Result<()> {
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (destination, _) = pair(home.path(), &listener)?;
        drop(listener);
        let channel = destination.channel(home.path(), false)?;
        assert_eq!(
            channel.folder.path().metadata()?.permissions().mode() & 0o777,
            0o700
        );
        let mut guest = Guest::connect(&channel.path())?;
        guest.begin(&request())?;
        assert!(matches!(guest.reply()?, Message::Error(e) if e.contains("Cannot reach")));
        let mut unfinished = UnixStream::connect(channel.path())?;
        unfinished.write_all(&[0, 0, 1])?;
        drop(channel);
        let history = destination.state.history()?;
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].status, Some(101));
        Ok(())
    }

    #[test]
    fn losing_contact_with_the_pc_does_not_look_like_a_cancelled_task() -> Result<()> {
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (destination, pc) = pair(home.path(), &listener)?;
        thread::scope(|scope| -> Result<()> {
            let job = scope.spawn(|| -> Result<()> {
                let (mut wire, _) = auth::answer(&pc, listener.accept()?.0)?.unwrap();
                let _: Request = wire.receive()?;
                Ok(())
            });
            let channel = destination.channel(home.path(), false)?;
            let mut guest = Guest::connect(&channel.path())?;
            guest.begin(&request())?;
            assert!(matches!(guest.reply()?, Message::Error(e) if e.contains("Lost contact")));
            job.join().unwrap()?;
            Ok(())
        })?;
        assert_eq!(destination.state.history()?[0].status, Some(101));
        Ok(())
    }

    #[test]
    fn ending_a_task_or_stopping_a_job_interrupts_even_a_silent_pc() -> Result<()> {
        let home = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (destination, pc) = pair(home.path(), &listener)?;
        for monitor in [false, true] {
            thread::scope(|scope| -> Result<()> {
                let job = scope.spawn(|| -> Result<()> {
                    let (mut wire, _) = auth::answer(&pc, listener.accept()?.0)?.unwrap();
                    let input: Request = wire.receive()?;
                    assert_ne!(input.key, request().key);
                    assert_eq!(input.client, computer());
                    assert!(!input.interactive);
                    wire.send(&Message::Stage("Testing".into()))?;
                    let stopped: io::Result<()> = wire.read_exact(&mut [0u8]);
                    assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
                    Ok(())
                });
                let channel = destination.channel(home.path(), false)?;
                let mut guest = Guest::connect(&channel.path())?;
                guest.begin(&request())?;
                assert!(matches!(guest.reply()?, Message::Stage(_)));
                guest.socket.write_all(&[REPLY])?;
                if monitor {
                    let active = destination
                        .state
                        .history()?
                        .into_iter()
                        .find(|r| r.status.is_none())
                        .unwrap();
                    destination.state.cancel(&active.id)?;
                    assert!(matches!(
                        wire::receive(&mut guest.socket)?,
                        Message::Cancelled(None)
                    ));
                }
                drop(channel);
                job.join().unwrap()?;
                Ok(())
            })?;
        }
        let history = destination.state.history()?;
        assert_eq!(history.len(), 2);
        assert!(history.iter().all(|r| r.status == Some(130)), "{history:?}");
        Ok(())
    }
}
