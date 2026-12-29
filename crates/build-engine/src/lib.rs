//! The execution side of a build server. The caller authenticates the client, freezes its
//! inputs and holds a private lease on the workspace and target until delivery is complete.
//! Paths sent back to the client refer to /workspace and /target inside the sandbox.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Choices of the machine doing the work. Clients cannot replace the server's programs.
#[derive(Clone, Debug, Default)]
pub struct Config {
    /// Zero chooses a limit from the memory and processors on this machine.
    pub parallel: usize,
    /// Zero lets the scheduler divide this machine's processors between jobs.
    pub processors: usize,
    /// For tests and installations outside Doma's bin directory.
    pub worker: Option<PathBuf>,
    /// Use an installed mold for development builds without a specified linker.
    pub mold: bool,
}

#[derive(Debug, Default)]
pub struct Job {
    pub workspace: PathBuf,
    pub target: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub toolchain: Option<String>,
    pub interactive: bool,
}

#[derive(Clone, Debug)]
pub enum Event {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Stage(String),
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
    pub status: i32,
    pub elapsed_ms: u64,
    pub queued_ms: u64,
    pub fetch_ms: u64,
    pub build_ms: u64,
    pub cpu_ms: u64,
    pub peak_kib: u64,
    pub processors: usize,
    pub toolchain: String,
    pub linker: String,
    pub downloads: Vec<String>,
    pub units: Vec<Unit>,
    pub spans: Vec<Span>,
    pub tests: Vec<Test>,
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
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Share one engine between all accepted connections.
pub struct Engine;

impl Engine {
    pub fn new(_state_dir: PathBuf, _config: Config) -> Result<Self> {
        Ok(Self)
    }

    pub fn run(
        &self,
        _job: &Job,
        _stop: &Cancellation,
        _emit: impl FnMut(Event) -> Result<()>,
    ) -> Result<Outcome> {
        bail!("No build worker available")
    }
}

/// Entry point of doma-build-worker.
pub fn worker() -> Result<()> {
    bail!("No compiler invocation")
}
