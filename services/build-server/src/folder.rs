//! Install from a frozen Doma source using the computer chosen in Build server.
//! Neither an address nor a path in the snapshot can choose the builder. The
//! only job is the installed recipe, with outputs independently chosen here.

use crate::files::{self, Manifest};
use crate::history::{Record, Recorder, Side, Transfer, Watch};
use crate::state::{Server, State, computer, private};
use crate::wire::{receive, send};
use crate::{BuildMode, auth, local};
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::{Cancellation, Report, Span, Unit, Usage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod inputs;
#[cfg(test)]
pub(crate) use inputs::snapshot;
mod outputs;
mod serve;
#[cfg(test)]
mod tests;

pub const TASK: &str = "Install from a folder";

pub fn is_task(args: &[String]) -> bool {
    args == [TASK]
}

// Outside the range of a compressed or uncompressed Cargo message. An older
// server rejects this length before it receives any names or source bytes.
pub(crate) const V1: [u8; 4] = 0xffff_ff01u32.to_be_bytes();
pub(crate) const V2: [u8; 4] = 0xffff_ff02u32.to_be_bytes();
const INCOMPATIBLE: &str =
    "This build server cannot build Folder updates. Update the server and try again.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub system: String,
    pub heic: bool,
    /// Missing outputs of the local evaluation, in order of delivery.
    pub outputs: Vec<String>,
}

const MAX_OUTPUTS: usize = 1024;
pub(crate) const MAX_BUILDS: usize = 4096;

fn package_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 211
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"+-._?=".contains(&c))
}

pub(crate) fn store_parts(path: &str) -> Option<(&str, &str)> {
    let (hash, name) = path.strip_prefix("/nix/store/")?.split_once('-')?;
    (hash.len() == 32
        && hash
            .bytes()
            .all(|c| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&c))
        && package_name(name))
    .then_some((hash, name))
}

impl Plan {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.system.as_str(), "x86_64-linux" | "aarch64-linux")
                && (1..=MAX_OUTPUTS).contains(&self.outputs.len()),
            "Unsupported Folder build."
        );
        let mut seen = BTreeSet::new();
        for output in &self.outputs {
            let (hash, _) = store_parts(output).context("Invalid program path.")?;
            ensure!(seen.insert(hash), "Invalid or duplicate program path.");
        }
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
    Programs { request: String, built: Built },
    Done { digest: String, transfer: Transfer },
    Error(String),
    Cancelled,
}

#[derive(Serialize, Deserialize)]
struct Built {
    cpu_ms: Option<u64>,
    peak_kib: u64,
    reused: Vec<String>,
    processors: usize,
    queued_ms: u64,
    build_ms: u64,
    // Both older Folder protocols ignore unknown reply fields. Older servers
    // sent only totals, with no way to infer individual start times.
    #[serde(default, deserialize_with = "read_spans")]
    spans: Vec<Span>,
}

// Even an empty object decodes to a default Span. Bound the number while
// reading a peer's reply, before a small compressed array can fill memory.
fn read_spans<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Span>, D::Error> {
    struct Timings;
    impl<'de> serde::de::Visitor<'de> for Timings {
        type Value = Vec<Span>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the timings of a Folder build")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut items: A,
        ) -> Result<Self::Value, A::Error> {
            let mut spans = Vec::new();
            while let Some(span) = items.next_element()? {
                if spans.len() == MAX_BUILDS + MAX_OUTPUTS + 4 {
                    return Err(serde::de::Error::custom("Too many Folder timings."));
                }
                spans.push(span);
            }
            Ok(spans)
        }
    }
    input.deserialize_seq(Timings)
}

fn valid_step(span: &Span) -> bool {
    match span.kind.as_str() {
        "Build" => {
            package_name(&span.name) && span.cpu_ms == 0 && span.peak_kib == 0 && span.status == 0
        }
        "Nix" => {
            matches!(
                span.name.as_str(),
                "nix eval" | "nix build" | "nix path-info" | "nix store gc"
            ) || span
                .name
                .strip_prefix("nix-store --dump ")
                .is_some_and(package_name)
        }
        _ => false,
    }
}

impl Built {
    fn new(mut work: Work, processors: usize, queued_ms: u64, start: Instant) -> Self {
        let build_ms = start.elapsed().as_millis() as u64;
        // Stops can arrive out of order. Anchor each start independently to the
        // build clock, including the two waits counted by the server.
        work.spans.sort_by_key(|(at, _)| *at);
        let spans = work
            .spans
            .into_iter()
            .map(|(at, mut span)| {
                span.start_ms = queued_ms + at.duration_since(start).as_millis() as u64;
                span
            })
            .collect();
        Self {
            reused: work.reused,
            processors,
            cpu_ms: work.cpu_ms,
            peak_kib: work.peak_kib,
            queued_ms,
            build_ms,
            spans,
        }
    }

    fn report(&self, plan: &Plan) -> Result<Report> {
        let reused: BTreeSet<_> = self.reused.iter().collect();
        ensure!(
            reused.len() == self.reused.len() && reused.iter().all(|p| plan.outputs.contains(p)),
            "The server reported unrelated programs."
        );
        // One dump per output, plus eval, build, path-info and store gc.
        let elapsed_ms = self.queued_ms.saturating_add(self.build_ms);
        ensure!(
            self.spans.len() <= MAX_BUILDS + plan.outputs.len() + 4
                && self.spans.iter().all(|span| {
                    span.start_ms >= self.queued_ms
                        && span
                            .start_ms
                            .checked_add(span.elapsed_ms)
                            .is_some_and(|end| end <= elapsed_ms)
                        && valid_step(span)
                }),
            "The server reported invalid Folder timings."
        );
        let units = plan
            .outputs
            .iter()
            .map(|path| {
                let name = path.split_once('-').unwrap().1.to_string();
                Unit {
                    package: name.clone(),
                    name,
                    kind: "Program".into(),
                    fresh: reused.contains(path),
                    ..Default::default()
                }
            })
            .collect();
        Ok(Report {
            units,
            spans: self.spans.clone(),
            processors: self.processors,
            queued_ms: self.queued_ms,
            build_ms: self.build_ms,
            elapsed_ms,
            cpu_incomplete: self.cpu_ms.is_none(),
            cpu_ms: self.cpu_ms.unwrap_or_default(),
            peak_kib: self.peak_kib,
            ..Default::default()
        })
    }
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
    /// contains paths.json and then the NARs in plan order, each preceded by
    /// its length as a big-endian u64. The installer verifies their contents
    /// and references against its own evaluation before importing them.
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
            let (mut wire, _watch) = connect(stop, || {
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
            let (mut socket, _watch) = connect(stop, || {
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

// V1 rejects extra request fields and cannot decode Usage replies. It closes
// the connection on the V2 header, before receiving a request or any files.
// Only the handshake can fall back. Never submit a build a second time.
fn connect<W: Read + Write + AsFd, Guard>(
    stop: &Cancellation,
    mut open: impl FnMut() -> Result<(W, Guard)>,
) -> Result<(W, Guard)> {
    use rustix::net::{RecvFlags, recv};
    let (mut wire, mut watch) = open()?;
    wire.write_all(&V2).context(INCOMPATIBLE)?;
    // Check for a clean close before the first byte of a reply. A timeout,
    // a reset or even a partial reply must fail the original connection.
    let (_, bytes) = rustix::io::retry_on_intr(|| recv(&wire, &mut [0; 1], RecvFlags::PEEK))
        .context(INCOMPATIBLE)?;
    if bytes == 0 {
        drop(watch);
        drop(wire);
        ensure!(!stop.cancelled(), "The Folder build was cancelled.");
        (wire, watch) = open()?;
        wire.write_all(&V1).context(INCOMPATIBLE)?;
    }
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
            Reply::Programs {
                request: answer,
                built,
            } if uploaded => {
                ensure!(answer == id, "The server built a different Folder update.");
                job.record.report = Some(built.report(&request.plan)?);
                job.stage("Returning files")?;
                private(cache)?;
                let (file, digest) = outputs::read(wire, &request.plan, cache)?;
                send(wire, &true)?;
                let Reply::Done {
                    digest: saved,
                    transfer,
                } = receive(wire)?
                else {
                    bail!("The build server did not finish sending the programs. Try again.");
                };
                ensure!(
                    saved == digest,
                    "The returned programs changed during transfer."
                );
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

pub(crate) enum WorkerEvent {
    Stage(&'static str),
    Usage(Option<Usage>),
    Progress { done: u64, total: u64 },
}

pub(crate) struct Work {
    pub reused: Vec<String>,
    pub cpu_ms: Option<u64>,
    pub peak_kib: u64,
    /// Preserve the monotonic start until the server supplies the queue offset.
    pub spans: Vec<(Instant, Span)>,
}

#[cfg(test)]
pub(crate) type Worker = Box<
    dyn Fn(
            &Path,
            &Path,
            &Plan,
            &Path,
            usize,
            &Cancellation,
            &mut dyn FnMut(WorkerEvent) -> Result<()>,
        ) -> Result<Work>
        + Send
        + Sync,
>;
