//! Install from a frozen Doma source using the computer chosen in Build server.
//! Neither an address nor a path in the snapshot can choose the builder. The
//! only job is the installed recipe, with outputs independently chosen here.

use crate::files::{self, Manifest};
use crate::history::{Record, Recorder, Side, Transfer, Watch};
use crate::state::{Server, State, computer, private};
use crate::wire::{receive, send};
use crate::{BuildMode, auth, local};
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::{Cancellation, Report, Usage};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod guard;
mod inputs;
#[cfg(test)]
pub(crate) use inputs::snapshot;
mod outputs;
pub(crate) mod recipe;
mod serve;
#[cfg(test)]
mod tests;

pub const TASK: &str = "Install from a folder";

pub fn is_task(args: &[String]) -> bool {
    args == [TASK]
}

// A NAR client or server cannot exchange raw programs. Reject before either
// side discloses source, and never retry on another route or with another job.
pub(crate) const V3: [u8; 4] = 0xffff_ff03u32.to_be_bytes();
const INCOMPATIBLE: &str =
    "This build server cannot build Folder updates with Cargo. Update it and try again.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub system: String,
    pub heic: bool,
    pub outputs: Vec<String>,
}

impl Plan {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.system.as_str(), "x86_64-linux" | "aarch64-linux")
                && self.heic
                && self.outputs == recipe::PROGRAMS,
            "The Folder update needs different programs. Check the build server version and try again."
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    client: String,
    plan: Plan,
    files: Manifest,
    scan_ms: u64,
}

impl Request {
    fn id(&self) -> Result<String> {
        files::digest(serde_json::to_vec(self)?.as_slice())
    }
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Ready,
    Missing(Vec<PathBuf>),
    Stage(String),
    Usage(Option<Usage>),
    Log(String),
    Report(Box<Report>),
    Programs { request: String, files: Manifest },
    Done(Transfer),
    Error(String),
    Cancelled,
}

fn record(client: String, remote: Option<&Server>) -> Record {
    Record {
        project: "Doma".into(),
        args: vec![TASK.into()],
        stage: "Connecting".into(),
        client,
        server: remote.map_or_else(computer, |s| s.name.clone()),
        server_id: remote.map_or_else(|| "local".to_string(), |s| s.key.clone()),
        ..Default::default()
    }
}

fn finish<T>(recorder: &mut Recorder, stop: &Cancellation, result: Result<T>) -> Result<T> {
    let status = if result.is_err() && stop.cancelled() {
        130
    } else if result.is_err() {
        101
    } else {
        0
    };
    if let Err(error) = &result {
        let _ = recorder.log(format!("{error:#}\n").as_bytes());
    }
    if let Some(report) = &mut recorder.record.report {
        report.status = status;
        report.cancelled = status == 130;
    }
    recorder.finish(status)?;
    ensure!(status != 130, "The Folder build was cancelled.");
    result
}

#[derive(Clone, Debug)]
pub struct Builder {
    state: State,
    remote: Option<Server>,
}

impl PartialEq for Builder {
    fn eq(&self, other: &Self) -> bool {
        self.state.root == other.state.root && self.remote == other.remote
    }
}
impl Eq for Builder {}

impl State {
    /// Off and normal use the existing Folder update. A selected, unpaired
    /// computer is an error even if its address was restored from the profile.
    pub fn folder_builder(&self) -> Result<Option<Builder>> {
        let remote = match self.mode()? {
            BuildMode::Normal => return Ok(None),
            BuildMode::Local => None,
            BuildMode::Remote => Some(
                self.remote()?
                    .context("Pair this computer with the selected build server and try again.")?,
            ),
        };
        Ok(Some(Builder {
            state: self.clone(),
            remote,
        }))
    }
}

impl Builder {
    fn check(&self) -> Result<()> {
        ensure!(
            self.state.folder_builder()?.as_ref() == Some(self),
            "The selected build server changed. Try again."
        );
        Ok(())
    }

    /// The returned file is unlinked, read-only and positioned at zero. It
    /// contains a manifest and then raw programs in plan order, each preceded by
    /// its length as a big-endian u64. The installer verifies their names and contents
    /// before allowing Nix to assemble the system.
    pub fn build(&self, source: &Path, plan: &Plan) -> Result<File> {
        self.dispatch(source, plan, None)
    }

    /// Readability or a hangup on the installer's pipe cancels this request,
    /// including a wait for admission on the other computer.
    pub fn build_cancellable(&self, source: &Path, plan: &Plan, cancel: impl AsFd) -> Result<File> {
        self.dispatch(source, plan, Some(cancel.as_fd()))
    }

    fn dispatch(&self, source: &Path, plan: &Plan, cancel: Option<BorrowedFd<'_>>) -> Result<File> {
        plan.validate()?;
        self.check()?;
        let mut job = Recorder::start(&self.state, record(computer(), self.remote.as_ref()))?;
        let stop = Cancellation::default();
        let result = self
            .request(&mut job, &stop, source, plan, cancel)
            .and_then(|file| {
                self.check()?;
                Ok(file)
            });
        finish(&mut job, &stop, result)
    }

    fn request(
        &self,
        job: &mut Recorder,
        stop: &Cancellation,
        source: &Path,
        plan: &Plan,
        cancel: Option<BorrowedFd<'_>>,
    ) -> Result<File> {
        job.stage("Finding changes")?;
        let start = Instant::now();
        let request = Request {
            client: computer(),
            plan: plan.clone(),
            files: inputs::snapshot(source)?,
            scan_ms: start.elapsed().as_millis() as u64,
        };
        let id = request.id()?;
        job.stage("Connecting")?;
        let watch = |socket: &dyn AsFd| {
            Watch::cancellable(
                &self.state,
                &job.record.id,
                &socket,
                stop.clone(),
                Side::Laptop,
                cancel,
            )
        };
        self.check()?;
        if let Some(server) = &self.remote {
            let (mut wire, _watch) = connect(|| {
                let wire = auth::connect(&self.state, server)?;
                let watch = watch(&wire.socket)?;
                Ok((wire, watch))
            })?;
            wire.socket.set_read_timeout(None)?;
            wire.socket
                .set_write_timeout(Some(Duration::from_secs(60)))?;
            exchange(
                &mut wire,
                job,
                stop,
                source,
                &request,
                &id,
                &self.state.cache,
            )
        } else {
            let (mut socket, _watch) = connect(|| {
                let socket = UnixStream::connect(self.state.local_path()).context(
                    "Cannot reach the local build server. Check Build server and try again.",
                )?;
                local::owner(&socket)?;
                let watch = watch(&socket)?;
                socket.set_read_timeout(Some(Duration::from_secs(3)))?;
                socket.set_write_timeout(Some(Duration::from_secs(60)))?;
                Ok((socket, watch))
            })?;
            socket.set_read_timeout(None)?;
            exchange(
                &mut socket,
                job,
                stop,
                source,
                &request,
                &id,
                &self.state.cache,
            )
        }
    }
}

fn connect<W: Read + Write, Guard>(
    open: impl FnOnce() -> Result<(W, Guard)>,
) -> Result<(W, Guard)> {
    let (mut wire, watch) = open()?;
    wire.write_all(&V3).context(INCOMPATIBLE)?;
    ensure!(
        matches!(receive(&mut wire).context(INCOMPATIBLE)?, Reply::Ready),
        INCOMPATIBLE
    );
    Ok((wire, watch))
}

fn exchange(
    wire: &mut (impl Read + Write),
    job: &mut Recorder,
    stop: &Cancellation,
    source: &Path,
    request: &Request,
    id: &str,
    cache: &Path,
) -> Result<File> {
    send(wire, request)?;
    let mut uploaded = false;
    loop {
        match receive(wire)
            .context("The Folder build stopped before all programs arrived. Try again.")?
        {
            Reply::Missing(paths) if !uploaded => {
                job.stage("Sending source files")?;
                files::send(wire, source, &request.files, &paths)?;
                uploaded = true;
            }
            Reply::Stage(stage) if stage.len() <= 512 && !stage.chars().any(char::is_control) => {
                job.stage(&stage)?;
            }
            Reply::Usage(sample) if uploaded => job.usage(sample)?,
            Reply::Log(text) if uploaded => job.log(text.as_bytes())?,
            Reply::Report(report) if uploaded && job.record.report.is_none() => {
                ensure!(
                    report.units.len() <= 32_768
                        && report.spans.len() <= 100_000
                        && report.tests.is_empty()
                        && report.suites.is_empty()
                        && report.queued_ms <= report.elapsed_ms,
                    "The server reported invalid Cargo measurements."
                );
                job.record.report = Some(*report);
            }
            Reply::Programs {
                request: answer,
                files,
            } if uploaded
                && job
                    .record
                    .report
                    .as_ref()
                    .is_some_and(|r| r.status == 0 && !r.cancelled) =>
            {
                ensure!(answer == id, "The server built a different Folder update.");
                job.stage("Returning files")?;
                let file = outputs::read(wire, &request.plan, &files, cache, stop)?;
                send(wire, &true)?;
                let Reply::Done(transfer) = receive(wire)? else {
                    bail!("The build server did not finish sending the programs. Try again.");
                };
                job.record.transfer = transfer;
                return Ok(file);
            }
            Reply::Cancelled => {
                stop.cancel();
                bail!("The Folder build was cancelled.");
            }
            Reply::Error(error) => bail!("{error}"),
            _ => bail!("Unexpected reply from the build server."),
        }
    }
}

#[cfg(test)]
pub(crate) type Worker = Box<
    dyn Fn(
            &crate::Service,
            &crate::store::Store,
            &str,
            &Plan,
            &Cancellation,
            &mut dyn FnMut(doma_build_engine::Event) -> Result<()>,
        ) -> Result<doma_build_engine::Outcome>
        + Send
        + Sync,
>;
