//! The execution side of a build server. The caller authenticates the client, freezes its
//! inputs and holds a private lease on the workspace and target until delivery is complete.
//! Paths sent back to the client refer to /workspace and /target inside the sandbox.

mod process;
pub use process::run_folder_command;
mod schedule;
pub use schedule::Cancellation;

mod automatic;
mod broker;
mod cache;
mod cold;
mod config;
mod downloads;
mod output;
mod policy;
pub use policy::{Backend, Linker, ToolChoice, ToolPackage, ToolPreferences, ToolProject};
mod request;
mod sandbox;
mod seed;
mod selection;
mod skeleton;
mod tools;
mod usage;
mod worker;
pub use usage::Usage;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Choices of the machine doing the work. Clients cannot replace the server's programs.
#[derive(Clone, Debug)]
pub struct Config {
    /// Zero chooses a limit from the memory and processors on this machine.
    pub parallel: usize,
    /// Zero lets the scheduler divide this machine's processors between jobs.
    pub processors: usize,
    /// For tests and installations outside Doma's bin directory.
    pub worker: Option<PathBuf>,
    /// Use an installed mold for development builds without a specified linker.
    pub mold: bool,
    /// Upper bound for shared compiler entries, zero turns reuse off.
    pub cache_gib: u32,
    /// The installed service enforces this on the entire build cgroup.
    pub memory_percent: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            parallel: 0,
            processors: 0,
            worker: None,
            mold: true,
            cache_gib: 16,
            memory_percent: 55,
        }
    }
}

/// Server-owned exceptions. These are never parsed from a job on the wire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub network: bool,
    pub kvm: bool,
    pub fuse: bool,
}

#[derive(Debug, Default)]
pub struct Job {
    /// Workspace identity assigned by the server, scoped to the authenticated client.
    pub project_key: String,
    pub tools: ToolPreferences,
    pub workspace: PathBuf,
    pub target: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub toolchain: Option<String>,
    pub explicit_toolchain: bool,
    pub interactive: bool,
    pub permissions: Permissions,
}

#[derive(Clone, Debug)]
pub enum Event {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Stage(String),
    /// Present only while a job sandbox runs. Each metric may be unavailable.
    Usage(Option<Usage>),
}

#[derive(Debug)]
pub struct Outcome {
    pub report: Report,
    pub artifacts: Vec<Artifact>,
    pub locks: Vec<Lockfile>,
}

#[derive(Debug)]
pub struct Artifact {
    pub relative: PathBuf,
    /// When a Cargo version only produced a private, hashed library, use it
    /// as the source for the public name requested by the client.
    pub source: Option<PathBuf>,
    pub executable: bool,
}

#[derive(Debug)]
pub struct Lockfile {
    pub relative: PathBuf,
    pub contents: Vec<u8>,
}

/// All elapsed times refer to the server. Spans overlap (in particular rustc waits for
/// its linker), so adding durations would overcount the time the user waited.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub backend: String,
    pub llvm_version: String,
    pub backend_source: String,
    pub linker_source: String,
    pub linker_version: String,
    pub package_backends: BTreeMap<String, Backend>,
    pub status: i32,
    pub elapsed_ms: u64,
    pub queued_ms: u64,
    /// Checking the graph and copying public files already on the PC.
    pub dependency_check_ms: Option<u64>,
    /// Time in Cargo fetch, including version resolution.
    pub fetch_ms: u64,
    pub fetch_reused: bool,
    pub seeded_bytes: u64,
    pub build_ms: u64,
    /// CPU time of the Cargo invocations and their reaped descendants.
    pub cpu_ms: u64,
    /// A cancelled job or a cache daemon that didn't exit can leave partial counts.
    pub cpu_incomplete: bool,
    pub peak_kib: u64,
    pub processors: usize,
    pub toolchain: String,
    pub linker: String,
    pub downloads: Vec<String>,
    pub units: Vec<Unit>,
    pub spans: Vec<Span>,
    pub tests: Vec<Test>,
    pub suites: Vec<Suite>,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cache_bypasses: u64,
    pub cancelled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Unit {
    pub package: String,
    pub name: String,
    pub kind: String,
    pub features: Vec<String>,
    pub fresh: bool,
}

/// Measures of a compiler, linker or test executable. The start is relative to the
/// beginning of the request, including the queue time.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub kind: String,
    pub name: String,
    pub start_ms: u64,
    pub elapsed_ms: u64,
    pub cpu_ms: u64,
    pub peak_kib: u64,
    pub status: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Test {
    pub suite: String,
    pub name: String,
    pub result: String,
    /// Individual times are optional. Stable libtest can omit them in parallel runs.
    pub elapsed_ms: Option<u64>,
    /// True when timed between the serial harness name and result writes. Otherwise the runner reported this duration.
    pub observed: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Suite {
    pub name: String,
    pub passed: u64,
    pub failed: u64,
    pub ignored: u64,
    pub measured: u64,
    pub filtered: u64,
    pub elapsed_ms: Option<u64>,
}

/// Share one engine between all accepted connections.
pub struct Engine {
    state: PathBuf,
    config: Config,
    queue: schedule::Queue,
    downloads: downloads::Downloads,
}

fn restore_dependencies(
    permit: &mut schedule::Permit<'_>,
    seed: Option<seed::Seed>,
    target: &Path,
    stop: &Cancellation,
) {
    // Only this command's index proves that preparation succeeded. A failed
    // attempt can still borrow unrelated units from the same external graph.
    let ready = seed.as_ref().is_some_and(seed::Seed::ready);
    if ready {
        permit.prepared(true);
    }
    if let Some(seed) = seed
        && !stop.cancelled()
    {
        seed.restore(target, stop);
    }
    if !ready {
        // Drop the failed attempt's claim before admitting its replacement.
        permit.prepared(false);
    }
}

impl Engine {
    pub fn new(state_dir: PathBuf, config: Config) -> Result<Self> {
        std::fs::create_dir_all(&state_dir)?;
        let state = state_dir.canonicalize()?;
        cache::prepare(&state, config.cache_gib)?;
        let queue = schedule::Queue::new(&config, &state.join("slots"))?;
        Ok(Self {
            state,
            config,
            queue,
            downloads: downloads::Downloads::default(),
        })
    }

    /// Hold the same admission slot as Cargo while the installed Folder worker
    /// runs. Only the build computer chooses the number of compiler threads.
    pub fn run_folder<T>(
        &self,
        stop: &Cancellation,
        work: impl FnOnce(usize) -> Result<T>,
    ) -> Result<T> {
        let Some(permit) = self.queue.enter(true, None, stop)? else {
            anyhow::bail!("The build was cancelled.");
        };
        work(permit.threads)
    }

    pub fn run(
        &self,
        job: &Job,
        stop: &Cancellation,
        mut emit: impl FnMut(Event) -> Result<()>,
    ) -> Result<Outcome> {
        let zero = process::clock_ms();
        let start = std::time::Instant::now();
        let request = request::Request::parse(job)?;
        emit(Event::Stage("Waiting for the build server".into()))?;
        let cold = if self.config.cache_gib > 0 {
            cold::key(job, &request)
        } else {
            None
        };
        let permit = self.queue.enter(job.interactive, cold, stop)?;
        let mut output = output::Output::default();
        output.report.queued_ms = process::elapsed_ms(start);
        let Some(mut permit) = permit else {
            output.report.cancelled = true;
            output.report.status = 130;
            output.report.elapsed_ms = output.report.queued_ms;
            return Ok(Outcome {
                report: output.report,
                artifacts: vec![],
                locks: vec![],
            });
        };
        output.report.processors = permit.threads;
        std::fs::create_dir_all(&job.target)?;
        let target = job.target.canonicalize()?;
        let source = job.workspace.canonicalize()?;
        ensure!(
            target == job.target
                && source == job.workspace
                && !target.starts_with(&source)
                && !source.starts_with(&target),
            "Build folders must be distinct and free of links."
        );
        let inspected;
        let project = if let Some(project) = &job.tools.catalog {
            project
        } else {
            inspected = ToolProject::inspect(job, "", "", false)?;
            &inspected
        };
        let mut selection = selection::Selection::new(job, &request, project, self.config.mold)?;
        let tools = selection.resolve(&request, &mut output.report, &mut emit)?;
        emit(selection.describe(&request, &output.report, &tools)?)?;
        if request.overrides.query {
            output.report.elapsed_ms = process::elapsed_ms(start);
            return Ok(Outcome {
                report: output.report,
                artifacts: Vec::new(),
                locks: Vec::new(),
            });
        }
        let sandbox = sandbox::Sandbox::new(
            &self.state,
            &self.config,
            job,
            &request,
            &tools,
            &selection,
            &output.report,
        )?;
        let span = |kind: &str, name: &str| Span {
            kind: kind.into(),
            name: name.into(),
            start_ms: process::elapsed_ms(start),
            ..Span::default()
        };
        let measurements = sandbox.scratch.path().join("measure");
        let checking = std::time::Instant::now();
        let plan = (!request.custom_sources)
            .then(|| self.downloads.plan(&self.state, &source, &request, &tools));
        if let Some(plan) = &plan {
            output.report.dependency_check_ms = Some(process::elapsed_ms(checking));
            output.report.fetch_reused = plan.ready;
            output.report.seeded_bytes = plan.copied;
        }
        if plan.as_ref().is_some_and(|plan| !plan.ready) {
            emit(Event::Stage("Getting dependencies".into()))?;
            let got = process::run(
                &mut sandbox.fetch()?,
                stop,
                span("fetch", "cargo fetch"),
                |update| output.update(&request, false, update, &mut emit),
            )?;
            output.report.fetch_ms = got.elapsed_ms;
            output.account(got, &measurements);
        }
        let mut locks = request.locks(&sandbox.scratch.path().join("changed"));
        let seed = if output.report.status == 0
            && !stop.cancelled()
            && locks.is_empty()
            && self.config.cache_gib > 0
        {
            seed::Seed::new(
                &self.state,
                job,
                &request,
                plan.as_ref(),
                &selection,
                &output.report,
                self.config.cache_gib,
            )
        } else {
            None
        };
        // Only a separate, source-free sandbox can populate the shared
        // target. On a cache failure the original request still runs.
        if let Some(seed) = &seed
            && !seed.ready()
            && let Some(dependencies) = seed.job(job, stop)
            && let Ok(args) = request::Request::parse(&dependencies)
            && let Ok(builder) = sandbox::Sandbox::new(
                &self.state,
                &self.config,
                &dependencies,
                &args,
                &tools,
                &selection,
                &output.report,
            )
            && let Ok(command) = builder.build(self.queue.processors, permit.threads, zero)
        {
            let published = builder.warm_up(
                command,
                stop,
                span("cargo", "Building dependencies"),
                seed,
                &mut output,
                &mut emit,
            )?;
            // Only the exact download plan can skip another fetch.
            // A matching external graph alone says nothing about it.
            if published && let Some(plan) = &plan {
                self.downloads.completed(plan.clone(), true);
            }
        }
        restore_dependencies(&mut permit, seed, &target, stop);
        if output.report.status == 0 && !stop.cancelled() {
            emit(Event::Stage(
                if request.tests {
                    "Building and running tests"
                } else {
                    "Building"
                }
                .into(),
            ))?;
            let mut command = sandbox.build(self.queue.processors, permit.threads, zero)?;
            let serial = request.serial.unwrap_or(permit.threads == 1);
            let built = process::run(&mut command, stop, span("cargo", "Cargo"), |update| {
                output.update(&request, serial, update, &mut emit)
            })?;
            output.report.build_ms += built.elapsed_ms;
            output.account(built, &measurements);
            output.telemetry(&measurements);
            if request.custom_sources {
                locks = request.locks(&sandbox.scratch.path().join("changed"));
            }
            if sandbox.cache && output.report.status == 0 && !stop.cancelled() {
                cache::publish(
                    &sandbox.scratch.path().join("entries"),
                    &self.state.join("cache"),
                    self.config.cache_gib,
                );
            }
        }
        let artifacts = if stop.cancelled() {
            output.report.cancelled = true;
            output.report.status = 130;
            locks.clear();
            Vec::new()
        } else {
            output.artifacts(&target, request.timings)
        };
        if let Some(plan) = plan {
            self.downloads
                .completed(plan, output.report.status == 0 && locks.is_empty());
        }
        output.report.elapsed_ms = process::elapsed_ms(start);
        Ok(Outcome {
            report: output.report,
            artifacts,
            locks,
        })
    }
}

/// Entry point of doma-build-worker.
pub fn worker() -> Result<()> {
    worker::run()
}
