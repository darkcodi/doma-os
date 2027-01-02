//! One small JSON record plus a separate log per build, on both computers.
//! Replacing the record atomically gives the monitor an event and a consistent
//! snapshot. It needn't wake up when nothing is happening.

use crate::state::{State, atomic, millis, private, remove};
use anyhow::{Context, Result, ensure};
use doma_build_engine::{Cancellation, Report, Usage};
use rustix::event::{PollFd, PollFlags, poll};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::Instant;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Transfer {
    pub scan_ms: u64,
    pub upload_ms: u64,
    pub prepare_ms: u64,
    pub download_ms: u64,
    pub files: u64,
    pub uploaded_files: u64,
    pub uploaded_bytes: u64,
    pub downloaded_files: u64,
    pub downloaded_bytes: u64,
    pub source_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub id: String,
    pub project: String,
    /// Workspace identity on the computer that owns this report.
    pub project_key: String,
    pub branch: String,
    pub commit: String,
    /// Who started it, such as `Claude Code`, or `you` if the owner typed it. Only in the reports of the computer where that was.
    /// `doma hit` tells it when a package turns out to be bad.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// Where that was, for the same purpose. The other computer never gets to know it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    pub client: String,
    pub server: String,
    /// Local jobs and incoming builds share one computer. Outgoing jobs
    /// use the paired public key, since display names need not be unique.
    pub server_id: String,
    /// None outside the sandbox phase, including queueing and delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[doc(hidden)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_updated_ms: Option<u64>,
    pub args: Vec<String>,
    pub started_ms: u64,
    pub elapsed_ms: u64,
    pub stage: String,
    pub status: Option<i32>,
    pub transfer: Transfer,
    pub report: Option<Report>,
    #[doc(hidden)]
    pub owner_pid: u32,
    #[doc(hidden)]
    pub owner_start: Option<u64>,
    #[doc(hidden)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_pid_ns: Option<u64>,
}

impl Record {
    /// The phase and completed work shared by Build Monitor and the tray.
    /// The count can start over for another test suite or build step.
    pub fn progress(&self) -> Option<(&'static str, u64, u64)> {
        let (phase, count) = self.stage.split_once(" · ")?;
        let (done, rest) = count.split_once(" of ")?;
        let (total, unit) = rest.split_once(' ')?;
        let label = match (phase, unit) {
            ("Building", "crate" | "crates") => "Compiling",
            ("Building", "package" | "packages") => "Building",
            ("Testing", "test" | "tests") => "Testing",
            ("Returning files", "file" | "files") => "Returning files",
            ("Saving the results", "file" | "files") => "Saving the results",
            _ => return None,
        };
        let (done, total) = (done.parse().ok()?, total.parse().ok()?);
        (total != 0 && done <= total).then_some((label, done, total))
    }
}

const MAX_LOG: u64 = 16 * 1024 * 1024;
const LOG_END: &[u8] = b"\nThis log reached 16 MB.\n";

// The monitor can see a job while another process is changing this folder.
// Inspect the open file, never a path that could be replaced before open.
fn open_history(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("Invalid build history file"));
    }
    Ok(file)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

fn start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    live_start_time(&stat)
}

fn self_start_time() -> Option<u64> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    live_start_time(&stat)
}

fn pid_namespace() -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(fs::metadata("/proc/self/ns/pid").ok()?.ino())
}

fn proc_matches_pid_namespace() -> bool {
    fs::read_link("/proc/self")
        .ok()
        .and_then(|link| link.to_str()?.parse::<u32>().ok())
        == Some(std::process::id())
}

fn live_start_time(stat: &str) -> Option<u64> {
    // Linux sets PF_EXITING before closing the running marker. At that last
    // notification the launcher can still have a PID and even be in state R.
    // Waiting for a zombie or for /proc to disappear would miss the exit.
    const PF_EXITING: u32 = 0x0000_0004;
    let mut fields = stat.rsplit_once(") ")?.1.split_ascii_whitespace();
    let flags = fields.nth(6)?.parse::<u32>().ok()?; // field 9
    if flags & PF_EXITING != 0 {
        return None;
    }
    fields.nth(12)?.parse().ok() // field 22
}

fn channel(folder: &Path, id: &str) -> Result<SocketAddr> {
    ensure!(valid_id(id), "Invalid build number");
    let mut hash = Sha256::new();
    hash.update(folder.as_os_str().as_encoded_bytes());
    hash.update(id.as_bytes());
    Ok(SocketAddr::from_abstract_name(format!(
        "doma-build-{}",
        hex::encode(hash.finalize())
    ))?)
}

impl State {
    pub fn history_dir(&self) -> PathBuf {
        self.root.join("history")
    }

    /// Only look at live jobs. The tray needn't load hundreds of old reports
    /// (or any compiler logs) just to find out whether somebody is building.
    pub fn running(&self) -> Result<Vec<Record>> {
        let jobs = match fs::read_dir(self.history_dir().join("running")) {
            Ok(jobs) => jobs,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut records = Vec::new();
        for job in jobs {
            if let Some(id) = job?.file_name().to_str()
                && let Ok(Some(record)) = self.record(id)
                && record.status.is_none()
            {
                records.push(record);
            }
        }
        records.sort_by_key(|r| (r.started_ms, r.id.clone()));
        Ok(records)
    }

    pub fn history(&self) -> Result<Vec<Record>> {
        let history = self.history_dir();
        private(&history)?;
        let mut records = Vec::new();
        for item in fs::read_dir(&history)? {
            let path = item?.path();
            if path.extension().is_none_or(|s| s != "json") {
                continue;
            }
            if let Some(id) = path.file_stem().and_then(|name| name.to_str())
                && let Ok(Some(record)) = self.record(id)
            {
                records.push(record);
            }
        }
        records.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
        Ok(records)
    }

    fn marker_locked(&self, id: &str) -> bool {
        if !valid_id(id) {
            return false;
        }
        let path = self.history_dir().join("running").join(id);
        let Ok(file) = open_history(&path) else {
            return false;
        };
        matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
    }

    /// In the same PID namespace (with `/proc` matching it), `/proc/<pid>/stat` catches a
    /// launcher already in `PF_EXITING` before it is reaped. Across PID namespaces,
    /// `/proc/<pid>` belongs to another process or doesn't exist, so the lock held on the
    /// running marker decides instead.
    fn owner_alive(&self, record: &Record) -> bool {
        if record.owner_start.is_none() {
            return false;
        }
        match record.owner_pid_ns {
            None => record.owner_start == start_time(record.owner_pid),
            Some(ns) if Some(ns) == pid_namespace() && proc_matches_pid_namespace() => {
                record.owner_start == start_time(record.owner_pid)
            }
            Some(_) => self.marker_locked(&record.id),
        }
    }

    /// Read just the build that changed. A finished job can leave history between
    /// the monitor receiving a file event and opening the report.
    pub fn record(&self, id: &str) -> Result<Option<Record>> {
        ensure!(valid_id(id), "Invalid build number");
        let path = self.history_dir().join(format!("{id}.json"));
        let file = match open_history(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut record: Record = serde_json::from_reader(std::io::BufReader::new(file))?;
        ensure!(record.id == id, "The build number doesn't match the report");
        if record.status.is_none() {
            if !self.owner_alive(&record) {
                record.status = Some(130);
                record.stage = "Interrupted".into();
            } else {
                record.elapsed_ms = millis().saturating_sub(record.started_ms);
            }
        }
        if record.status.is_some() {
            record.usage = None;
            record.usage_updated_ms = None;
        }
        Ok(Some(record))
    }

    pub fn log(&self, id: &str) -> Result<String> {
        ensure!(valid_id(id), "Invalid build number");
        let file = open_history(&self.history_dir().join(format!("{id}.log")))?;
        let limit = MAX_LOG + LOG_END.len() as u64;
        ensure!(file.metadata()?.len() <= limit, "Build log is too large");
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= limit, "Build log is too large");
        Ok(String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let address = channel(&self.history_dir(), id)?;
        UnixStream::connect_addr(&address).context("This build is no longer running.")?;
        Ok(())
    }

    pub(crate) fn trim_history(&self) -> Result<()> {
        let keep = self.settings()?.limits.history;
        let history = self.history_dir();
        if !history.try_exists()? {
            return Ok(());
        }
        // Most runs don't reach the limit. Avoid opening every report on the
        // build path, even when each one describes thousands of tests.
        let mut entries = Vec::new();
        for item in fs::read_dir(&history)? {
            let item = item?;
            let path = item.path();
            if path.extension().is_some_and(|s| s == "json") {
                entries.push((item.metadata()?.modified()?, path));
            }
        }
        if entries.len() > keep {
            entries.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
            for (_, path) in entries.into_iter().skip(keep) {
                let record: Record = serde_json::from_reader(File::open(&path)?)?;
                if record.status.is_some() || !self.owner_alive(&record) {
                    if let Some(id) = path.file_stem() {
                        remove(&history.join("running").join(id))?;
                    }
                    remove(&path.with_extension("log"))?;
                    remove(&path)?;
                }
            }
        }
        Ok(())
    }
}

/// A watcher sleeps in the kernel until the monitor asks for cancellation, the
/// peer disconnects, or the job ends. No timeout or per-job heartbeat.
pub(crate) struct Watch {
    finish: UnixStream,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy)]
pub(crate) enum Side {
    Laptop,
    Server,
}

impl Watch {
    pub(crate) fn start(
        state: &State,
        id: &str,
        socket: &impl AsFd,
        stop: Cancellation,
        side: Side,
    ) -> Result<Self> {
        Self::cancellable(state, id, socket, stop, side, None)
    }

    pub(crate) fn cancellable(
        state: &State,
        id: &str,
        socket: &impl AsFd,
        stop: Cancellation,
        side: Side,
        cancel: Option<BorrowedFd<'_>>,
    ) -> Result<Self> {
        let listener = UnixListener::bind_addr(&channel(&state.history_dir(), id)?)?;
        let (finish, done) = UnixStream::pair()?;
        let peer = socket.as_fd().try_clone_to_owned()?;
        let cancel = cancel.map(|fd| fd.try_clone_to_owned()).transpose()?;
        let thread = thread::Builder::new()
            .name("cancel-build".into())
            .spawn(move || {
                let mut fds = vec![
                    PollFd::new(&done, PollFlags::IN),
                    PollFd::new(&listener, PollFlags::IN),
                    PollFd::new(&peer, PollFlags::RDHUP),
                ];
                if let Some(fd) = &cancel {
                    fds.push(PollFd::new(fd, PollFlags::IN));
                }
                loop {
                    match poll(&mut fds, None) {
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(_) => break,
                        Ok(_) if !fds[0].revents().is_empty() => return,
                        Ok(_) if fds.get(3).is_some_and(|fd| !fd.revents().is_empty()) => break,
                        Ok(_) if !fds[2].revents().is_empty() => {
                            if matches!(side, Side::Server) {
                                stop.cancel();
                            }
                            return;
                        }
                        Ok(_) => {
                            let Ok((incoming, _)) = listener.accept() else {
                                break;
                            };
                            if crate::local::owner(&incoming).is_ok() {
                                break;
                            }
                        }
                    }
                }
                stop.cancel();
                // A monitor on the PC can still tell the laptop that the
                // operation was cancelled. A laptop only needs to hang up.
                let _ = rustix::net::shutdown(
                    &peer,
                    match side {
                        Side::Laptop => rustix::net::Shutdown::Both,
                        Side::Server => rustix::net::Shutdown::Read,
                    },
                );
            })?;
        Ok(Self {
            finish,
            thread: Some(thread),
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.finish.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct Recorder {
    pub(crate) record: Record,
    file: PathBuf,
    running: PathBuf,
    // A close event lets the tray recheck the owner even on an abrupt exit.
    _marker: File,
    log: File,
    written: u64,
    start: Instant,
}

fn safe_args(args: &mut [String]) {
    let mut sensitive = false;
    for argument in args {
        if sensitive {
            *argument = "•••".into();
            sensitive = false;
            continue;
        }
        let (name, value) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(k, v)| (k, Some(v)));
        let lower = name.to_ascii_lowercase();
        if [
            "password",
            "token",
            "secret",
            "api-key",
            "api_key",
            "credential",
            "--config",
        ]
        .iter()
        .any(|s| lower.contains(s))
        {
            if value.is_some() {
                *argument = format!("{name}=•••");
            } else {
                sensitive = true;
            }
        }
    }
}

impl Recorder {
    pub(crate) fn start(state: &State, mut record: Record) -> Result<Self> {
        let history = state.history_dir();
        private(&history)?;
        let mut bytes = [0; 16];
        // The Cargo launcher can have a private state directory but no devices.
        let count = rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())?;
        ensure!(count == bytes.len(), "Incomplete random build ID.");
        record.id = hex::encode(bytes);
        record.started_ms = millis();
        record.owner_pid = std::process::id();
        record.owner_start = self_start_time();
        record.owner_pid_ns = pid_namespace();
        safe_args(&mut record.args);
        let file = history.join(format!("{}.json", record.id));
        let directory = history.join("running");
        private(&directory)?;
        let running = directory.join(&record.id);
        let log = File::create_new(file.with_extension("log"))?;
        let marker = File::create_new(&running)?;
        marker.lock()?;
        let mut running = Self {
            record,
            file,
            _marker: marker,
            running,
            log,
            written: 0,
            start: Instant::now(),
        };
        running.save()?;
        let _ = state.trim_history();
        Ok(running)
    }

    pub(crate) fn log(&mut self, bytes: &[u8]) -> Result<()> {
        if self.written < MAX_LOG {
            let count = bytes.len().min((MAX_LOG - self.written) as usize);
            self.log.write_all(&bytes[..count])?;
            self.written += count as u64;
            if self.written == MAX_LOG {
                self.log.write_all(LOG_END)?;
            }
        }
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        self.record.elapsed_ms = self.start.elapsed().as_millis() as u64;
        atomic(&self.file, &serde_json::to_vec(&self.record)?)
    }

    pub(crate) fn stage(&mut self, name: &str) -> Result<()> {
        // A server predating live readings still announces the sandbox
        // stages. Count its work as unmeasured in a total, never as zero.
        match name {
            "Getting dependencies" | "Building" | "Building and running tests" => {
                self.record.usage = Some(Usage::default());
                self.record.usage_updated_ms = None;
            }
            "Returning files" | "Saving the results" => {
                self.record.usage = None;
                self.record.usage_updated_ms = None;
            }
            _ => {}
        }
        self.record.stage = name.to_owned();
        self.save()
    }

    pub(crate) fn usage(&mut self, sample: Option<Usage>) -> Result<()> {
        if self.record.usage == sample && sample == Some(Usage::default()) {
            return Ok(());
        }
        self.record.usage = sample;
        self.record.usage_updated_ms = sample.map(|_| millis());
        self.save()
    }

    pub(crate) fn file_progress(&mut self, stage: &str, done: usize, total: usize) -> Result<()> {
        // The record already contains Cargo's full report. Coalesce quick
        // copies, with no timer and no delay at either end of the transfer.
        let last = u128::from(self.record.elapsed_ms);
        if done == 0
            || done == total
            || self.start.elapsed().as_millis().saturating_sub(last) >= 250
        {
            let unit = if total == 1 { "file" } else { "files" };
            self.stage(&format!("{stage} · {done} of {total} {unit}"))?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, status: i32) -> Result<()> {
        self.record.usage = None;
        self.record.usage_updated_ms = None;
        self.record.status = Some(status);
        let _ = remove(&self.running);
        self.stage(match status {
            0 => "Finished",
            130 => "Cancelled",
            _ => "Failed",
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.record.status.is_none() {
            let _ = self.finish(130);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn a_launcher_closing_its_files_is_already_interrupted() {
        let stat = |flags| format!("5 (cargo) R 1 2 3 4 5 {flags} 0 0 0 0 0 0 0 0 0 0 0 0 789 0");
        assert_eq!(live_start_time(&stat(0x400000)), Some(789));
        assert_eq!(live_start_time(&stat(0x400004)), None);
    }

    #[test]
    fn an_interrupted_launcher_leaves_the_live_list_before_it_is_reaped() -> Result<()> {
        use rustix::event::Timespec;
        use rustix::process::{Pid, PidfdFlags, pidfd_open};
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let running = state.history_dir().join("running");
        private(&running)?;
        let id = "a".repeat(32);
        let mut child = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(File::create_new(running.join(&id))?)
            .spawn()?;
        let ended = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
        let job = Record {
            id: id.clone(),
            owner_pid: child.id(),
            owner_start: start_time(child.id()),
            stage: "Building · 68 of 70 crates".into(),
            usage: Some(Usage::default()),
            ..Record::default()
        };
        let path = state.history_dir().join(format!("{id}.json"));
        fs::write(path, serde_json::to_vec(&job)?)?;
        assert_eq!(state.running()?.len(), 1);
        child.kill()?;
        let timeout = Timespec {
            tv_sec: 5,
            tv_nsec: 0,
        };
        let mut fds = [PollFd::new(&ended, PollFlags::IN)];
        assert_eq!(poll(&mut fds, Some(&timeout))?, 1);
        // Keep the PID in /proc until both the tray and monitor have read it.
        let live = state.running()?;
        let record = state.record(&id)?.unwrap();
        child.wait()?;
        assert!(live.is_empty());
        assert_eq!(record.stage, "Interrupted");
        assert_eq!(record.status, Some(130));
        assert!(record.usage.is_none());
        Ok(())
    }

    #[test]
    fn the_monitor_only_opens_bounded_regular_log_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let mut running = Recorder::start(&state, Record::default())?;
        running.log(b"before\xffafter")?;
        assert_eq!(state.log(&running.record.id)?, "before\u{fffd}after");
        assert!(state.log("../other").is_err());
        let other = "b".repeat(32);
        let path = state.history_dir().join(format!("{other}.log"));
        std::os::unix::fs::symlink(running.file.with_extension("log"), &path)?;
        assert!(state.log(&other).is_err());
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(state.log(&other).is_err());
        fs::remove_dir(&path)?;
        File::create_new(&path)?.set_len(MAX_LOG + LOG_END.len() as u64 + 1)?;
        assert!(state.log(&other).is_err());
        Ok(())
    }

    #[test]
    fn the_monitor_can_follow_one_of_two_jobs_while_reports_change() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let mut first = Recorder::start(&state, Record::default())?;
        let mut second = Recorder::start(&state, Record::default())?;
        let id = first.record.id.clone();
        second.stage("Checking")?;
        first.stage("Building")?;
        assert_eq!(state.running()?.len(), 2);
        thread::scope(|scope| -> Result<()> {
            let writer = scope.spawn(|| second.finish(0));
            assert_eq!(state.record(&id)?.unwrap().stage, "Building");
            writer.join().unwrap()
        })?;
        let active = state.running()?;
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].stage, "Building");
        assert!(state.record("../job").is_err());
        let other = "a".repeat(32);
        let path = state.history_dir().join(format!("{other}.json"));
        fs::copy(&first.file, &path)?;
        assert!(state.record(&other).is_err());
        fs::remove_file(&path)?;
        std::os::unix::fs::symlink(&first.file, &path)?;
        assert!(state.record(&other).is_err());
        assert_eq!(state.history()?.len(), 2);
        first.finish(0)?;
        assert!(state.running()?.is_empty());
        assert_eq!(state.record(&id)?.unwrap().status, Some(0));
        fs::remove_file(&first.file)?;
        assert!(state.record(&id)?.is_none());
        Ok(())
    }

    #[test]
    fn monitor_reads_live_and_past_builds_and_stops_only_the_chosen_job() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let mut running = Recorder::start(
            &state,
            Record {
                args: ["build", "--token", "private", "--config=secret"]
                    .map(String::from)
                    .to_vec(),
                ..Record::default()
            },
        )?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        client.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        let peer = listener.accept()?.0;
        let stop = Cancellation::default();
        let watch = Watch::start(
            &state,
            &running.record.id,
            &peer,
            stop.clone(),
            Side::Laptop,
        )?;
        running.stage("Compiling")?;
        running.log(b"building")?;
        let active = state.history()?.pop().unwrap();
        assert_eq!(active.stage, "Compiling");
        assert!(active.status.is_none());
        assert_eq!(active.args, ["build", "--token", "•••", "--config=•••"]);
        assert!(state.cancel("../other").is_err());
        state.cancel(&active.id)?;
        assert_eq!(client.read(&mut [0])?, 0);
        drop(watch);
        assert!(stop.cancelled());
        drop(running);
        assert_eq!(state.history()?[0].status, Some(130));
        assert_eq!(state.log(&active.id)?, "building");
        assert!(state.cancel(&active.id).is_err());
        Ok(())
    }

    #[test]
    fn a_job_from_another_pid_namespace_stays_live_while_its_marker_is_locked() -> Result<()> {
        use std::time::{Duration, SystemTime};

        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let foreign_ns = pid_namespace().unwrap_or(0).wrapping_add(1);

        // Live job from another PID namespace: PID doesn't exist here, but its marker is locked.
        let mut live = Recorder::start(&state, Record::default())?;
        let live_id = live.record.id.clone();
        live.record.owner_pid = u32::MAX;
        live.record.owner_pid_ns = Some(foreign_ns);
        live.stage("Building")?;
        let live_json = state.history_dir().join(format!("{live_id}.json"));
        File::options()
            .write(true)
            .open(&live_json)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1))?;

        let read = state.record(&live_id)?.unwrap();
        assert!(read.status.is_none());
        assert_eq!(read.stage, "Building");
        assert_eq!(state.running()?.len(), 1);

        // Lowering the history limit with a newer finished job must retain the live foreign job.
        let mut newer = Recorder::start(&state, Record::default())?;
        newer.finish(0)?;
        let mut settings = state.settings()?;
        settings.limits.history = 1;
        state.set_settings(&settings)?;
        assert!(state.record(&live_id)?.unwrap().status.is_none());

        // Legacy JSON without `owner_pid_ns` still deserializes and uses `/proc/<pid>/stat`.
        let legacy_id = "c".repeat(32);
        let legacy_json = state.history_dir().join(format!("{legacy_id}.json"));
        let legacy_marker = state.history_dir().join("running").join(&legacy_id);
        let _legacy_file = File::create_new(&legacy_marker)?;
        let legacy = serde_json::json!({
            "id": legacy_id,
            "stage": "Checking",
            "owner_pid": std::process::id(),
            "owner_start": self_start_time(),
        });
        fs::write(&legacy_json, serde_json::to_vec(&legacy)?)?;
        let legacy_read = state.record(&legacy_id)?.unwrap();
        assert_eq!(legacy_read.owner_pid_ns, None);
        assert!(legacy_read.status.is_none());
        fs::remove_file(&legacy_json)?;
        fs::remove_file(&legacy_marker)?;

        // Dead job from another PID namespace: status is None, marker exists but is NOT locked.
        let dead_id = "d".repeat(32);
        let dead_json = state.history_dir().join(format!("{dead_id}.json"));
        let dead_log = state.history_dir().join(format!("{dead_id}.log"));
        let dead_marker = state.history_dir().join("running").join(&dead_id);
        File::create_new(&dead_marker)?;
        File::create_new(&dead_log)?;
        let dead = Record {
            id: dead_id.clone(),
            owner_pid: u32::MAX,
            owner_start: Some(1),
            owner_pid_ns: Some(foreign_ns),
            stage: "Building".into(),
            usage: Some(Usage::default()),
            ..Record::default()
        };
        fs::write(&dead_json, serde_json::to_vec(&dead)?)?;
        File::options()
            .write(true)
            .open(&dead_json)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1))?;

        let interrupted = state.record(&dead_id)?.unwrap();
        assert_eq!(interrupted.status, Some(130));
        assert_eq!(interrupted.stage, "Interrupted");
        assert!(interrupted.usage.is_none());
        assert_eq!(state.running()?.len(), 1);
        assert_eq!(state.running()?[0].id, live_id);

        // `trim_history` cleans up the dead foreign job (including its orphan marker) while keeping `live`.
        state.trim_history()?;
        assert!(state.record(&dead_id)?.is_none());
        assert!(!dead_marker.exists());
        assert!(!dead_log.exists());
        assert!(state.record(&live_id)?.unwrap().status.is_none());
        live.finish(0)?;
        Ok(())
    }

    #[test]
    fn a_killed_launcher_in_another_pid_namespace_becomes_interrupted() -> Result<()> {
        use rustix::event::Timespec;
        use std::process::{Child, Command, Stdio};
        use std::time::{Duration, SystemTime};

        const FOLDER: &str = "DOMA_TEST_FOREIGN_NS_HISTORY";
        const PATIENCE: Option<Duration> = Some(Duration::from_secs(20));
        let state_in = |folder: &Path| State::new(folder.join("state"), folder.join("cache"));
        let ready_socket = |folder: &Path| folder.join("ready.sock");

        if let Some(folder) = std::env::var_os(FOLDER) {
            let folder = Path::new(&folder);
            let state = state_in(folder);
            let mut record = Recorder::start(
                &state,
                Record {
                    usage: Some(Usage::default()),
                    ..Record::default()
                },
            )?;
            record.stage("Building")?;
            let mut socket = UnixStream::connect(ready_socket(folder))?;
            socket.set_read_timeout(PATIENCE)?;
            socket.write_all(record.record.id.as_bytes())?;
            // Wait until killed (or parent closes the socket).
            let _ = socket.read(&mut [0]);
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
                .stderr(Stdio::null())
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

        struct Cleanup(Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let folder = tempfile::tempdir()?;
        let state = state_in(folder.path());
        let listener = UnixListener::bind(ready_socket(folder.path()))?;
        let mut child = Cleanup(
            other_pids()
                .arg(std::env::current_exe()?)
                .args([
                    "--exact",
                    "history::tests::a_killed_launcher_in_another_pid_namespace_becomes_interrupted",
                ])
                .env(FOLDER, folder.path())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let wait = Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        let mut ready = [PollFd::new(&listener, PollFlags::IN)];
        assert_eq!(
            poll(&mut ready, Some(&wait))?,
            1,
            "the child never connected"
        );
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(PATIENCE)?;
        let mut id = [0u8; 32];
        socket.read_exact(&mut id)?;
        let id = std::str::from_utf8(&id)?.to_owned();

        // While the child runs in its own PID namespace, the host must see it as live.
        let live = state.record(&id)?.unwrap();
        assert!(live.status.is_none(), "expected live record, got {live:?}");
        assert_eq!(live.stage, "Building");
        assert!(live.owner_pid_ns.is_some());
        assert_ne!(live.owner_pid_ns, pid_namespace());
        assert_eq!(state.running()?.len(), 1);

        // `trim_history` must retain the live cross-namespace job.
        let live_json = state.history_dir().join(format!("{id}.json"));
        File::options()
            .write(true)
            .open(&live_json)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1))?;
        let mut newer = Recorder::start(&state, Record::default())?;
        newer.finish(0)?;
        let mut settings = state.settings()?;
        settings.limits.history = 1;
        state.set_settings(&settings)?;
        assert!(state.record(&id)?.unwrap().status.is_none());

        // Kill abruptly (`SIGKILL`) and wait until the child's socket closes (all fds closed).
        child.0.kill()?;
        let _ = child.0.wait();
        assert_eq!(socket.read(&mut [0])?, 0);

        // Now the host must see it as Interrupted and exclude it from `running()`.
        assert!(state.running()?.is_empty());
        let interrupted = state.record(&id)?.unwrap();
        assert_eq!(interrupted.status, Some(130));
        assert_eq!(interrupted.stage, "Interrupted");
        assert!(interrupted.usage.is_none());

        // And `trim_history` can now clean up the dead record and its orphan marker.
        state.trim_history()?;
        assert!(state.record(&id)?.is_none());
        assert!(!state.history_dir().join("running").join(&id).exists());
        Ok(())
    }
}
