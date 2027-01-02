//! A private socket for this user's launcher. Only this endpoint accepts
//! host paths. No network listener or pairing is involved, and the launcher
//! owns the only history entry. The engine and admission queue are shared.

use crate::cargo::Call;
use crate::client::{describe, emit, local_paths};
use crate::files::{self, Manifest};
use crate::history::{Recorder, Side, Watch};
use crate::protocol::Request;
use crate::state::{State, private, remove};
use crate::store::Store;
use crate::wire::{Wire, receive, send};
use crate::{BuildMode, Service};
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::{Cancellation, Event, Report};
use rustix::event::{PollFd, PollFlags, poll};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize)]
enum Reply {
    Refresh,
    Stage(String),
    Usage(Option<doma_build_engine::Usage>),
    Output {
        error: bool,
        bytes: Vec<u8>,
    },
    Done {
        report: Box<Report>,
        programs: Vec<PathBuf>,
        prepare_ms: u64,
    },
    Error(String),
}

impl State {
    pub(crate) fn local_path(&self) -> PathBuf {
        self.root.join("local.sock")
    }

    pub fn local_listener(&self) -> Result<UnixListener> {
        private(&self.root)?;
        let path = self.local_path();
        // The manager may have stopped the previous process without giving it
        // a chance to unlink the socket. Never displace a live server.
        if path.try_exists()? {
            match UnixStream::connect(&path) {
                Ok(_) => bail!("The local build server is already running."),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => remove(&path)?,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(UnixListener::bind(path)?)
    }
}

/// Only the owner may be at the other end. An app that is allowed everything can have PIDs of its own, and then the kernel
/// reports process 0 for whoever is outside. Rustix takes that for an error, so it can't be asked. Nobody here needs the PID.
pub(crate) fn owner(socket: &UnixStream) -> Result<()> {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the descriptor is open, and the kernel writes at most `length` bytes into a struct of that size, in which
    // every value is valid.
    let result = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &raw mut length,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error()).context("Cannot tell who is at the other end");
    }
    ensure!(
        length as usize == size_of::<libc::ucred>()
            && peer.uid == rustix::process::getuid().as_raw(),
        "The build server belongs to another user."
    );
    Ok(())
}

pub(crate) fn build(
    state: &State,
    call: &Call,
    cwd: &Path,
    record: &mut Recorder,
    stop: &Cancellation,
) -> Result<(i32, PathBuf, Vec<PathBuf>)> {
    let mut socket = UnixStream::connect(state.local_path())
        .context("Cannot reach the local build server. Check Build server in Control Panel.")?;
    owner(&socket)?;
    let _watch = Watch::start(
        state,
        &record.record.id,
        &socket,
        stop.clone(),
        Side::Laptop,
    )?;
    let (mut source, request, _) = describe(state, call, cwd, record, true, None)?;
    send(
        &mut socket,
        &(&request, &source.base, &source.target, &source.files),
    )?;
    // Once on admission and, at most, once more for a racing editor.
    let mut refreshes = 0;
    loop {
        match receive(&mut socket)? {
            Reply::Refresh => {
                ensure!(
                    refreshes < 2,
                    "Repeated source request from the build server."
                );
                let (next, update, _) =
                    describe(state, call, cwd, record, true, Some((&source, &request)))?;
                send(&mut socket, &(update, &next.files))?;
                source = next;
                refreshes += 1;
            }
            Reply::Stage(stage) => record.stage(&stage)?,
            Reply::Usage(sample) => record.usage(sample)?,
            Reply::Output { error, bytes } => match String::from_utf8(bytes) {
                Ok(text) => emit(
                    record,
                    error,
                    local_paths(text, &source.base, &source.target, error).as_bytes(),
                )?,
                Err(binary) => emit(record, error, binary.as_bytes())?,
            },
            Reply::Done {
                report,
                programs,
                prepare_ms,
            } => {
                let status = report.status;
                record.record.transfer.prepare_ms = prepare_ms;
                record.record.report = Some(*report);
                return Ok((status, source.target, programs));
            }
            Reply::Error(error) => bail!("{error}"),
        }
    }
}

impl Service {
    pub(crate) fn handle_local(&self, mut socket: UnixStream) -> Result<()> {
        owner(&socket)?;
        socket.set_read_timeout(Some(Duration::from_secs(300)))?;
        socket.set_write_timeout(Some(Duration::from_secs(60)))?;
        let job = crate::wire::first::<(Request, PathBuf, PathBuf, Manifest)>(&mut socket)?;
        let stop = Cancellation::default();
        let watch = socket.try_clone()?;
        let peer = socket.try_clone()?;
        thread::scope(|scope| {
            // Only watch for a hangup. Reading a byte here would consume
            // the first byte of the refreshed file list.
            let cancel = stop.clone();
            scope.spawn(move || {
                let mut fds = [PollFd::new(&watch, PollFlags::RDHUP)];
                let _ = rustix::io::retry_on_intr(|| poll(&mut fds, None));
                cancel.cancel();
            });
            let result = match job {
                crate::wire::First::Cargo((request, base, target, names)) => {
                    let result = self.run_local(&mut socket, request, base, target, names, &stop);
                    if let Err(error) = &result {
                        let _ = send(&mut socket, &Reply::Error(format!("{error:#}")));
                    }
                    result
                }
                crate::wire::First::Folder => self.serve_folder(&mut socket, None, &peer, &stop),
                crate::wire::First::Room => self.serve_room(&socket),
            };
            let _ = socket.shutdown(Shutdown::Read);
            result
        })
    }

    /// A build from the room of an app. It has no path of this computer, so its files come over the line as from another computer.
    /// The process on the other side has the report (`channel.rs`), and the one from here goes with its folder.
    fn serve_room(&self, socket: &UnixStream) -> Result<()> {
        ensure!(
            self.state.mode()? == BuildMode::Local,
            "Local builds are disabled."
        );
        let mut wire = Wire::plain(socket.try_clone()?);
        let request = wire.receive()?;
        let own = tempfile::tempdir()?;
        let history = State::new(own.path().join("state"), own.path().join("cache"));
        self.answer(&mut wire, &files::digest(&b"room"[..])?, request, &history)
    }

    fn run_local(
        &self,
        socket: &mut UnixStream,
        mut request: Request,
        base: PathBuf,
        target: PathBuf,
        mut names: Manifest,
        stop: &Cancellation,
    ) -> Result<()> {
        ensure!(
            self.state.mode()? == BuildMode::Local,
            "Local builds are disabled."
        );
        request.validate()?;
        files::validate(&names, true)?;
        ensure!(
            base.is_absolute() && target.is_absolute() && !base.starts_with(&target),
            "Invalid local build directories."
        );
        let wait = Instant::now();
        let store = Store::acquire(
            &self.state,
            &files::digest(&b"local"[..])?,
            &request.key,
            &socket.try_clone()?,
            || send(socket, &Reply::Stage("Waiting for the worktree".to_owned())),
        )?;
        let worktree_ms = wait.elapsed().as_millis() as u64;
        let root = File::open(&base)?;
        let mut prepare_time = Duration::ZERO;
        let can_refresh = request.refresh;
        let mut refresh = store.waited && can_refresh;
        let mut prepare = || -> Result<()> {
            ensure!(!stop.cancelled(), "The build was cancelled.");
            if refresh {
                send(socket, &Reply::Refresh)?;
                let (next, files) = receive(socket)?;
                request.check_refresh(&next)?;
                request = next;
                names = files;
            }
            refresh = true;
            let start = Instant::now();
            send(socket, &Reply::Stage("Preparing the worktree".to_owned()))?;
            let copied = store.prepare_view(&names, Some(&root));
            prepare_time += start.elapsed();
            copied
        };
        if can_refresh {
            files::retry_changed(prepare)?;
        } else {
            prepare()?;
        }
        let prepare_ms = prepare_time.as_millis() as u64;
        let live_usage = request.live_usage;
        let job = self.job(
            "local",
            request,
            store.source.clone(),
            store.target.clone(),
            Some(base),
        )?;
        let mut outcome = self.engine.run(&job, stop, |event| {
            let reply = match event {
                Event::Stage(name) => Reply::Stage(name),
                Event::Usage(sample) if live_usage => Reply::Usage(sample),
                Event::Usage(_) => return Ok(()),
                Event::Stdout(bytes) => Reply::Output {
                    error: false,
                    bytes,
                },
                Event::Stderr(bytes) => Reply::Output { error: true, bytes },
            };
            send(socket, &reply)
        })?;
        outcome.report.queued_ms += worktree_ms;
        outcome.report.elapsed_ms += worktree_ms;
        for span in &mut outcome.report.spans {
            span.start_ms += worktree_ms;
        }
        let mut programs = Vec::new();
        if !stop.cancelled() {
            for lock in outcome.locks {
                files::install_lock(&root, &names, &lock.relative, &lock.contents)?;
            }
            if !outcome.artifacts.is_empty() {
                send(socket, &Reply::Stage("Saving the results".to_owned()))?;
                let new = !target.try_exists()?;
                private(&target)?;
                if new && let Ok(mut file) = File::create_new(target.join("CACHEDIR.TAG")) {
                    file.write_all(crate::source::CACHE_TAG)?;
                }
                let destination = File::open(&target)?;
                let built = File::open(&store.target)?;
                for artifact in outcome.artifacts {
                    let path = artifact.relative;
                    let source = artifact.source.as_ref().unwrap_or(&path);
                    files::install_local(&destination, &path, files::open(&built, source)?)?;
                    if artifact.executable {
                        programs.push(path);
                    }
                }
            }
        }
        send(
            socket,
            &Reply::Done {
                report: Box::new(outcome.report),
                programs,
                prepare_ms,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Record;
    use std::io::Read;
    use std::process::Command;

    /// An app that is allowed everything can have PIDs of its own. It builds, and somebody outside cancels.
    #[test]
    fn the_owner_is_the_same_with_other_pids() -> Result<()> {
        const FOLDER: &str = "DOMA_TEST_OTHER_PIDS";
        const PATIENCE: Option<Duration> = Some(Duration::from_secs(20));
        let state_in = |folder: &Path| State::new(folder.join("state"), folder.join("cache"));

        if let Some(folder) = std::env::var_os(FOLDER) {
            let state = state_in(Path::new(&folder));
            let mut socket = UnixStream::connect(state.local_path())?;
            socket.set_read_timeout(PATIENCE)?;
            owner(&socket)?;
            let record = Recorder::start(&state, Record::default())?;
            let id = &record.record.id;
            let stop = Cancellation::default();
            let _watch = Watch::start(&state, id, &socket, stop.clone(), Side::Laptop)?;
            socket.write_all(id.as_bytes())?;
            // The watch hangs up once it has accepted the one who cancels.
            assert_eq!(socket.read(&mut [0])?, 0);
            assert!(stop.cancelled());
            return Ok(());
        }

        let args: &[&str] = [
            &[
                "--map-current-user",
                "--mount",
                "--propagation",
                "unchanged",
                "--pid",
                "--mount-proc",
                "--kill-child",
                "--fork",
            ][..],
            &["--map-current-user", "--pid", "--kill-child", "--fork"][..],
        ]
        .into_iter()
        .find(|args| {
            Command::new("unshare")
                .args(*args)
                .arg("true")
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
        .unwrap_or(&[]);
        if args.is_empty() {
            eprintln!("skipped: no user namespaces here");
            return Ok(());
        }
        let other_pids = || {
            let mut command = Command::new("unshare");
            command.args(args);
            command
        };
        let folder = tempfile::tempdir()?;
        let state = state_in(folder.path());
        let listener = state.local_listener()?;
        struct Cleanup(std::process::Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut app = Cleanup(
            other_pids()
                .arg(std::env::current_exe()?)
                .args([
                    "--exact",
                    "local::tests::the_owner_is_the_same_with_other_pids",
                ])
                .env(FOLDER, folder.path())
                .spawn()?,
        );
        let mut ready = [PollFd::new(&listener, PollFlags::IN)];
        let wait = rustix::event::Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        assert_eq!(poll(&mut ready, Some(&wait))?, 1, "the app never connected");
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(PATIENCE)?;
        owner(&socket)?;
        let mut id = [0; 32];
        let told = socket.read_exact(&mut id);
        if told.is_ok() {
            let id = std::str::from_utf8(&id)?;
            assert!(state.record(id)?.unwrap().status.is_none());
            assert_eq!(state.running()?.len(), 1);
            state.cancel(id)?;
        }
        assert!(app.0.wait()?.success());
        told?;
        Ok(())
    }
}
