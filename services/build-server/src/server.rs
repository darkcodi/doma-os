//! The build server speaks only the typed protocol. A client cannot supply a
//! shell, a host path, an executable, or an environment for the server itself.

use crate::auth;
use crate::files::{self, Index, Manifest};
use crate::history::{Record, Recorder, Side, Watch};
use crate::protocol::{Message, Request};
use crate::state::{State, computer, private};
use crate::store::Store;
use crate::wire::Wire;
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::{Cancellation, Config, Engine, Event, Job, Outcome, ToolProject};
use rustix::event::{PollFd, PollFlags, poll};
use std::fs::File;
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub struct Service {
    pub(crate) state: State,
    pub(crate) engine: Engine,
    #[cfg(test)]
    pub(crate) folder_worker: crate::folder::Worker,
}

impl Service {
    pub fn new(mut state: State, config: Config) -> Result<Self> {
        private(&state.root)?;
        private(&state.cache)?;
        state.cache = state.cache.canonicalize()?;
        let engine = Engine::new(state.cache.join("engine"), config)?;
        Ok(Self {
            state,
            engine,
            #[cfg(test)]
            folder_worker: Box::new(crate::folder_worker::build),
        })
    }

    pub fn serve(self, listener: TcpListener) -> Result<()> {
        self.serve_on(Some(listener), None)
    }

    pub fn serve_on(self, network: Option<TcpListener>, local: Option<UnixListener>) -> Result<()> {
        enum Client {
            Remote(TcpStream),
            Local(UnixStream),
        }
        let mut sockets = Vec::new();
        if let Some(listener) = &local {
            sockets.push(PollFd::new(listener, PollFlags::IN));
        }
        if let Some(listener) = &network {
            sockets.push(PollFd::new(listener, PollFlags::IN));
        }
        ensure!(!sockets.is_empty(), "The build server has no listeners.");
        let server = Arc::new(self);
        let active = Arc::new(AtomicUsize::new(0));
        loop {
            rustix::io::retry_on_intr(|| poll(&mut sockets, None))?;
            let peer = if let Some(listener) = &local
                && sockets[0].revents().contains(PollFlags::IN)
            {
                Client::Local(listener.accept()?.0)
            } else {
                Client::Remote(
                    network
                        .as_ref()
                        .context("The local listener stopped.")?
                        .accept()?
                        .0,
                )
            };
            if active.fetch_add(1, Ordering::AcqRel) >= 64 {
                active.fetch_sub(1, Ordering::AcqRel);
                continue;
            }
            let service = server.clone();
            let count = active.clone();
            if let Err(error) =
                thread::Builder::new()
                    .name("build-request".into())
                    .spawn(move || {
                        let result = match peer {
                            Client::Remote(peer) => service.handle(peer),
                            Client::Local(peer) => service.handle_local(peer),
                        };
                        if let Err(error) = result {
                            eprintln!("Build Server: {error:#}");
                        }
                        count.fetch_sub(1, Ordering::AcqRel);
                    })
            {
                active.fetch_sub(1, Ordering::AcqRel);
                eprintln!("Build Server: {error}");
            }
        }
    }

    /// Handles one connection. The owner can also run a service with a bounded
    /// number of connections, for example in an isolated integration test.
    pub fn handle(&self, socket: TcpStream) -> Result<()> {
        let Some((mut wire, peer)) = auth::answer(&self.state, socket)? else {
            return Ok(());
        };
        wire.socket
            .set_read_timeout(Some(Duration::from_secs(300)))?;
        wire.socket
            .set_write_timeout(Some(Duration::from_secs(60)))?;
        let request = match crate::wire::first::<Request>(&mut wire)? {
            crate::wire::First::Cargo(request) => request,
            crate::wire::First::Folder => {
                let socket = wire.socket.try_clone()?;
                return self.serve_folder(
                    &mut wire,
                    Some(&peer),
                    &socket,
                    &Cancellation::default(),
                );
            }
            crate::wire::First::Room => {
                bail!("A room has no way to a build server on another computer.")
            }
        };
        self.answer(&mut wire, &peer, request, &self.state)
    }

    /// One job. `history` has its report.
    pub(crate) fn answer(
        &self,
        wire: &mut Wire,
        peer: &str,
        request: Request,
        history: &State,
    ) -> Result<()> {
        request.validate()?;
        let mut record = Recorder::start(
            history,
            Record {
                project: request.project.clone(),
                project_key: request.project_key(peer)?,
                branch: request.branch.clone(),
                commit: request.commit.clone(),
                client: request.client.clone(),
                server: computer(),
                server_id: "local".into(),
                args: request.display.clone(),
                stage: "Waiting for the worktree".to_owned(),
                ..Record::default()
            },
        )?;
        let stop = Cancellation::default();
        let _watch = Watch::start(
            history,
            &record.record.id,
            &wire.socket,
            stop.clone(),
            Side::Server,
        )?;
        match self.build(wire, peer, request, &mut record, &stop) {
            Ok(status) => record.finish(status),
            Err(_) if stop.cancelled() => {
                let _ = wire.send(&Message::Cancelled(
                    record.record.report.clone().map(Box::new),
                ));
                record.finish(130)
            }
            Err(error) => {
                let message = format!("{error:#}");
                let _ = wire.send(&Message::Error(message.clone()));
                let _ = record.log(format!("{message}\n").as_bytes());
                record.finish(101)?;
                Err(error)
            }
        }
    }

    pub(crate) fn job(
        &self,
        peer: &str,
        request: Request,
        source: PathBuf,
        target: PathBuf,
        local_root: Option<PathBuf>,
    ) -> Result<Job> {
        let project_key = request.project_key(peer)?;
        let local = peer == "local";
        let seen = ToolProject {
            key: project_key.clone(),
            tools: request.tool_project_key(peer)?,
            name: match request.place.name.as_str() {
                "" => request.project.clone(),
                name => name.to_owned(),
            },
            home: Some(request.place.home.clone()).filter(|home| local && home.is_absolute()),
            repository: request.place.repository,
            computer: if local {
                String::new()
            } else {
                peer.to_owned()
            },
            client: if local {
                String::new()
            } else {
                request.client.clone()
            },
            ..ToolProject::default()
        };
        let mut job = Job {
            permissions: self
                .state
                .settings()?
                .projects
                .get(&project_key)
                .copied()
                .unwrap_or_default(),
            project_key,
            tools: Default::default(),
            workspace: source,
            target,
            cwd: request.cwd,
            args: request.args,
            env: request.env,
            young: crate::young::for_job(request.young),
            toolchain: request.toolchain,
            explicit_toolchain: request.explicit_toolchain,
            interactive: request.interactive,
        };
        job.tools = self.state.job_tools(&job, seen, local_root.as_deref())?;
        Ok(job)
    }

    fn build(
        &self,
        wire: &mut Wire,
        peer: &str,
        mut request: Request,
        record: &mut Recorder,
        stop: &Cancellation,
    ) -> Result<i32> {
        let wait = Instant::now();
        let store = Store::acquire(
            &self.state,
            peer,
            &request.key,
            &wire.socket.try_clone()?,
            || {
                if request.refresh {
                    wire.send(&Message::Stage("Waiting for the worktree".into()))?;
                }
                Ok(())
            },
        )?;
        let worktree_ms = wait.elapsed().as_millis() as u64;
        ensure!(!stop.cancelled(), "The build was cancelled.");
        if store.waited && request.refresh {
            record.stage("Finding changes")?;
            wire.send(&Message::Refresh)?;
            let next = wire.receive()?;
            request.check_refresh(&next)?;
            request = next;
            record.record.branch.clone_from(&request.branch);
            record.record.commit.clone_from(&request.commit);
        }
        record.stage("Receiving source files")?;
        let start = Instant::now();
        let names = std::mem::take(&mut request.changes).apply(store.previous(), || {
            wire.send(&Message::Full)?;
            wire.receive()
        })?;
        let transfer = &mut record.record.transfer;
        transfer.scan_ms = request.scan_ms;
        transfer.files = names.len() as u64;
        transfer.source_bytes = files::validate(&names, true)?;
        let missing = Message::Missing(store.missing(&names)?);
        wire.send(&missing)?;
        let Message::Missing(paths) = missing else {
            unreachable!()
        };
        let before = wire.received;
        store.receive(wire, &names, &paths)?;
        transfer.upload_ms = start.elapsed().as_millis() as u64;
        transfer.uploaded_files = paths.len() as u64;
        transfer.uploaded_bytes = wire.received - before;
        record.stage("Preparing the worktree")?;
        let start = Instant::now();
        store.prepare(&names)?;
        record.record.transfer.prepare_ms = start.elapsed().as_millis() as u64;
        wire.send(&Message::Ready(record.record.transfer.clone()))?;
        let live_usage = request.live_usage;
        let job = self.job(
            peer,
            request,
            store.source.clone(),
            store.target.clone(),
            None,
        )?;
        let mut outcome = self.engine.run(&job, stop, |event| {
            let message = match event {
                Event::Stage(name) => {
                    record.stage(&name)?;
                    Message::Stage(name)
                }
                Event::Usage(sample) => {
                    record.usage(sample)?;
                    if !live_usage {
                        return Ok(());
                    }
                    Message::Usage(sample)
                }
                Event::Stdout(data) => output(record, false, data)?,
                Event::Stderr(data) => output(record, true, data)?,
            };
            wire.send(&message)
        })?;
        // Time waiting for a different command in the same worktree is part
        // of the queue. Keep the timeline relative to that earlier start.
        outcome.report.queued_ms += worktree_ms;
        outcome.report.elapsed_ms += worktree_ms;
        for span in &mut outcome.report.spans {
            span.start_ms += worktree_ms;
        }
        record.record.report = Some(outcome.report.clone());
        if stop.cancelled() {
            let _ = wire.send(&Message::Cancelled(Some(Box::new(outcome.report))));
            return Ok(130);
        }
        record.stage("Returning files")?;
        let code = outcome.report.status;
        self.send_outputs(wire, &store, outcome, record)?;
        Ok(code)
    }

    fn send_outputs(
        &self,
        wire: &mut Wire,
        store: &Store,
        outcome: Outcome,
        record: &mut Recorder,
    ) -> Result<()> {
        let start = Instant::now();
        let mut index = Index::load(&self.state.cache.join("outputs"), &store.target)?;
        let root = File::open(&store.target)?;
        let mut files = Manifest::new();
        let mut bins = Vec::new();
        for artifact in outcome.artifacts {
            let path = artifact.relative;
            if let Some(source) = artifact.source {
                files::install_local(&root, &path, files::open(&root, &source)?)?;
            }
            let item = index.file(&root, &path)?;
            if artifact.executable {
                bins.push(path.clone());
            }
            files.insert(path, item);
        }
        index.save()?;
        files::validate(&files, false)?;
        let locks = outcome
            .locks
            .into_iter()
            .map(|lock| -> Result<_> {
                Ok((
                    lock.relative,
                    String::from_utf8(lock.contents).context("Cargo.lock is not text.")?,
                ))
            })
            .collect::<Result<_>>()?;
        let description = Message::Artifacts { files, bins, locks };
        wire.send(&description)?;
        let Message::Artifacts { files, .. } = description else {
            unreachable!()
        };
        let wanted: Vec<PathBuf> = wire.receive()?;
        let before = wire.sent;
        files::send(wire, &store.target, &files, &wanted)?;
        let saved: bool = wire.receive()?;
        ensure!(saved, "The other computer could not save the build.");
        let transfer = &mut record.record.transfer;
        transfer.downloaded_files = wanted.len() as u64;
        transfer.downloaded_bytes = wire.sent - before;
        transfer.download_ms = start.elapsed().as_millis() as u64;
        wire.send(&Message::Done(Box::new(outcome.report), transfer.clone()))
    }
}

fn output(record: &mut Recorder, stderr: bool, data: Vec<u8>) -> Result<Message> {
    record.log(&data)?;
    Ok(match String::from_utf8(data) {
        Ok(text) => Message::Output { stderr, text },
        Err(binary) => Message::Bytes {
            stderr,
            data: binary.into_bytes(),
        },
    })
}
