//! The engine in a process of its own, because it needs all rights and the window has none.
//!
//! `doma-installer --engine` runs as root. The window talks to it through its standard input and output: one JSON object
//! per line, requests one way, reports and answers the other. Passphrases go through this pipe and nowhere else, so they
//! are never in a list of processes or a file.
//!
//! When the window goes away, the pipe closes. The engine then stops what it is doing and ends.

use crate::engine::*;
use crate::model::Confirmed;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use zeroize::Zeroizing;

/// The first argument that makes this program the engine.
pub const ENGINE: &str = "--engine";
/// The longest line. A list of 100,000 apps fits.
const LONGEST: u64 = 64 << 20;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ToEngine {
    Call { id: u64, call: Call },
    Stop { id: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum FromEngine {
    Report { id: u64, report: Report },
    Done { id: u64, answer: Value },
    Failed { id: u64, trouble: Trouble },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Call {
    CheckHardware,
    ReadDrive,
    GitKey,
    Versions {
        address: String,
        words: Option<Hidden>,
    },
    Keys {
        words: Hidden,
    },
    ReadVersion {
        address: String,
        version: String,
    },
    Verify(Wanted),
    TryRecoveryKey {
        wanted: Wanted,
        key: Hidden,
    },
    Disks,
    Plan {
        disk: Disk,
        encrypted: bool,
    },
    Install(Box<SentOrder>),
    Restart,
}

/// A secret on its way through the pipe. The only place where one becomes JSON.
#[derive(Serialize, Deserialize)]
struct Hidden(Zeroizing<String>);

impl Hidden {
    fn of(secret: &Secret) -> Hidden {
        Hidden(Zeroizing::new(secret.expose().into()))
    }
    fn open(self) -> Secret {
        Secret::new(self.0.as_str())
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hidden(…)")
    }
}

/// An [`Order`]. It was confirmed in the window, whose word counts here.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct SentOrder {
    wanted: Wanted,
    full_name: String,
    login: String,
    password: Hidden,
    disk: Disk,
    passphrase: Option<Hidden>,
    recovery_key: Option<Hidden>,
    push: bool,
    keys: Option<Hidden>,
}

impl SentOrder {
    fn of(order: &Order) -> SentOrder {
        SentOrder {
            wanted: order.wanted.clone(),
            full_name: order.account.full_name.clone(),
            login: order.account.login.clone(),
            password: Hidden::of(&order.account.password),
            disk: order.disk.clone(),
            passphrase: order.passphrase.as_ref().map(Hidden::of),
            recovery_key: order.recovery_key.as_ref().map(Hidden::of),
            push: order.push,
            keys: order.keys.as_ref().map(Hidden::of),
        }
    }
    fn open(self) -> Order {
        Order {
            wanted: self.wanted,
            account: Account {
                full_name: self.full_name,
                login: self.login,
                password: self.password.open(),
            },
            disk: self.disk,
            passphrase: self.passphrase.map(Hidden::open),
            recovery_key: self.recovery_key.map(Hidden::open),
            push: self.push,
            keys: self.keys.map(Hidden::open),
            confirmed: Confirmed::in_the_window(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn send(to: &Mutex<impl Write>, what: &impl Serialize) -> std::io::Result<()> {
    let mut line = Zeroizing::new(serde_json::to_vec(what)?);
    line.push(b'\n');
    let mut to = lock(to);
    to.write_all(&line)?;
    to.flush()
}

/// Reads one line. `None` at the end, or if it is no line of ours.
fn receive<T: DeserializeOwned>(from: &mut impl BufRead) -> Option<T> {
    let mut line = Zeroizing::new(Vec::new());
    from.by_ref()
        .take(LONGEST)
        .read_until(b'\n', &mut line)
        .ok()?;
    serde_json::from_slice(&line).ok()
}

/// The window's side.
pub struct Remote {
    /// `None` until the first request.
    link: Mutex<Option<Link>>,
    start: Box<dyn Fn() -> std::io::Result<Link> + Send + Sync>,
}

/// A way to an engine that runs.
pub struct Link {
    shared: Arc<Shared>,
    child: Option<Child>,
}

struct Shared {
    /// `None` once the engine is gone.
    to: Mutex<Option<Box<dyn Write + Send>>>,
    calls: Mutex<Calls>,
}

#[derive(Default)]
struct Calls {
    last: u64,
    waiting: HashMap<u64, Sender<FromEngine>>,
}

impl Link {
    /// Starts the engine with all rights. The live system asks for no password.
    fn start() -> std::io::Result<Link> {
        let program = std::env::current_exe()?;
        let mut command = if rustix::process::geteuid().is_root() {
            Command::new(program)
        } else {
            let mut sudo = Command::new("sudo");
            sudo.arg("-n").arg("--").arg(program);
            sudo
        };
        let mut child = command
            .arg(ENGINE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| {
                let name = command.get_program().display();
                std::io::Error::new(error.kind(), format!("{name}: {error}"))
            })?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("the engine has no pipes"));
        };
        let mut link = Link::over(from, to);
        link.child = Some(child);
        Ok(link)
    }

    /// Talks to an engine at the other end of any two pipes.
    pub fn over(from: impl Read + Send + 'static, to: impl Write + Send + 'static) -> Link {
        let shared = Arc::new(Shared {
            to: Mutex::new(Some(Box::new(to))),
            calls: Mutex::default(),
        });
        let own = shared.clone();
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            while let Some(news) = receive::<FromEngine>(&mut from) {
                let mut calls = lock(&own.calls);
                match &news {
                    FromEngine::Report { id, .. } => {
                        if let Some(waiting) = calls.waiting.get(id) {
                            let _ = waiting.send(news);
                        }
                    }
                    FromEngine::Done { id, .. } | FromEngine::Failed { id, .. } => {
                        if let Some(waiting) = calls.waiting.remove(id) {
                            let _ = waiting.send(news);
                        }
                    }
                }
            }
            // Nobody answers any more. Dropping the senders tells everybody who waits.
            *lock(&own.to) = None;
            lock(&own.calls).waiting.clear();
        });
        Link {
            shared,
            child: None,
        }
    }
}

impl Default for Remote {
    fn default() -> Remote {
        Remote::new(Link::start)
    }
}

impl Remote {
    /// The first request starts the engine, so nobody waits for it before there is a window. If it can't be started, the
    /// next request tries again.
    pub fn new(start: impl Fn() -> std::io::Result<Link> + Send + Sync + 'static) -> Remote {
        Remote {
            link: Mutex::new(None),
            start: Box::new(start),
        }
    }

    fn shared(&self) -> Result<Arc<Shared>, Trouble> {
        let mut link = lock(&self.link);
        if let Some(link) = &*link {
            return Ok(link.shared.clone());
        }
        let new = (self.start)().map_err(|error| {
            Trouble::new(
                TroubleKind::Other,
                format!("The part of the installer that does the work can't start. {error}."),
                "Try again. If that doesn't help, restart from the drive.",
            )
        })?;
        Ok(link.insert(new).shared.clone())
    }

    fn call<T: DeserializeOwned>(&self, call: Call, job: &Job) -> Result<T, Trouble> {
        let shared = self.shared()?;
        let (sender, news) = channel();
        let id = {
            let mut calls = lock(&shared.calls);
            calls.last += 1;
            let id = calls.last;
            calls.waiting.insert(id, sender);
            id
        };
        if !shared.send(&ToEngine::Call { id, call }) {
            lock(&shared.calls).waiting.remove(&id);
            return Err(gone());
        }
        job.on_stop(move || {
            shared.send(&ToEngine::Stop { id });
        });
        for news in news {
            match news {
                FromEngine::Report { report, .. } => job.report(report),
                FromEngine::Done { answer, .. } => {
                    return serde_json::from_value(answer).map_err(|_| gone());
                }
                FromEngine::Failed { trouble, .. } => return Err(trouble),
            }
        }
        Err(gone())
    }
}

impl Shared {
    /// False if the engine is gone.
    fn send(&self, what: &ToEngine) -> bool {
        let mut to = lock(&self.to);
        let Some(pipe) = to.as_mut() else {
            return false;
        };
        let sent = send(&Mutex::new(pipe), what).is_ok();
        if !sent {
            *to = None;
        }
        sent
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // Closing the pipe asks the engine to end.
        *lock(&self.shared.to) = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
    }
}

fn gone() -> Trouble {
    Trouble::new(
        TroubleKind::Other,
        "The part of the installer that does the work isn't running.",
        "Close the installer and open it again.",
    )
}

impl Engine for Remote {
    fn check_hardware(&self, job: &Job) -> Result<Hardware, Trouble> {
        self.call(Call::CheckHardware, job)
    }
    fn read_drive(&self, job: &Job) -> Result<Drive, Trouble> {
        self.call(Call::ReadDrive, job)
    }
    fn git_key(&self, job: &Job) -> Result<String, Trouble> {
        self.call(Call::GitKey, job)
    }
    fn versions(
        &self,
        address: &str,
        words: Option<&Secret>,
        job: &Job,
    ) -> Result<Vec<Version>, Trouble> {
        self.call(
            Call::Versions {
                address: address.into(),
                words: words.map(Hidden::of),
            },
            job,
        )
    }
    fn keys(&self, words: &Secret, job: &Job) -> Result<Option<KeysThere>, Trouble> {
        let words = Hidden::of(words);
        self.call(Call::Keys { words }, job)
    }
    fn read_version(&self, address: &str, version: &str, job: &Job) -> Result<Offer, Trouble> {
        self.call(
            Call::ReadVersion {
                address: address.into(),
                version: version.into(),
            },
            job,
        )
    }
    fn verify(&self, wanted: &Wanted, job: &Job) -> Result<(), Trouble> {
        self.call(Call::Verify(wanted.clone()), job)
    }
    fn try_recovery_key(&self, wanted: &Wanted, key: &Secret, job: &Job) -> Result<(), Trouble> {
        self.call(
            Call::TryRecoveryKey {
                wanted: wanted.clone(),
                key: Hidden::of(key),
            },
            job,
        )
    }
    fn disks(&self, job: &Job) -> Result<Vec<Disk>, Trouble> {
        self.call(Call::Disks, job)
    }
    fn plan(&self, disk: &Disk, encrypted: bool, job: &Job) -> Result<Plan, Trouble> {
        self.call(
            Call::Plan {
                disk: disk.clone(),
                encrypted,
            },
            job,
        )
    }
    fn install(&self, order: &Order, job: &Job) -> Result<Installed, Trouble> {
        self.call(Call::Install(Box::new(SentOrder::of(order))), job)
    }
    fn restart(&self, job: &Job) -> Result<(), Trouble> {
        self.call(Call::Restart, job)
    }
}

/// The engine's side: does what the window asks until the pipe closes.
pub fn serve(engine: Arc<dyn Engine>, from: impl Read, to: impl Write + Send + 'static) {
    let to = Arc::new(Mutex::new(to));
    let jobs: Arc<Mutex<HashMap<u64, Job>>> = Arc::default();
    let mut from = BufReader::new(from);
    let mut threads = Vec::new();
    while let Some(line) = receive::<ToEngine>(&mut from) {
        match line {
            ToEngine::Stop { id } => {
                let job = lock(&jobs).get(&id).cloned();
                if let Some(job) = job {
                    job.stop();
                }
            }
            ToEngine::Call { id, call } => {
                let reports = to.clone();
                let job = Job::new(move |report| {
                    let _ = send(&reports, &FromEngine::Report { id, report });
                });
                lock(&jobs).insert(id, job.clone());
                let (engine, to, jobs) = (engine.clone(), to.clone(), jobs.clone());
                threads.retain(|thread: &std::thread::JoinHandle<()>| !thread.is_finished());
                threads.push(std::thread::spawn(move || {
                    let answer = match perform(&*engine, call, &job) {
                        Ok(answer) => FromEngine::Done { id, answer },
                        Err(trouble) => FromEngine::Failed { id, trouble },
                    };
                    lock(&jobs).remove(&id);
                    let _ = send(&to, &answer);
                }));
            }
        }
    }
    // The window is gone. Nothing goes on in the dark.
    for job in lock(&jobs).values() {
        job.stop();
    }
    for thread in threads {
        let _ = thread.join();
    }
}

fn perform(engine: &dyn Engine, call: Call, job: &Job) -> Result<Value, Trouble> {
    fn json(answer: impl Serialize) -> Result<Value, Trouble> {
        serde_json::to_value(answer).map_err(|_| gone())
    }
    match call {
        Call::CheckHardware => json(engine.check_hardware(job)?),
        Call::ReadDrive => json(engine.read_drive(job)?),
        Call::GitKey => json(engine.git_key(job)?),
        Call::Versions { address, words } => {
            let words = words.map(Hidden::open);
            json(engine.versions(&address, words.as_ref(), job)?)
        }
        Call::Keys { words } => json(engine.keys(&words.open(), job)?),
        Call::ReadVersion { address, version } => {
            json(engine.read_version(&address, &version, job)?)
        }
        Call::Verify(wanted) => json(engine.verify(&wanted, job)?),
        Call::TryRecoveryKey { wanted, key } => {
            json(engine.try_recovery_key(&wanted, &key.open(), job)?)
        }
        Call::Disks => json(engine.disks(job)?),
        Call::Plan { disk, encrypted } => json(engine.plan(&disk, encrypted, job)?),
        Call::Install(order) => json(engine.install(&order.open(), job)?),
        Call::Restart => json(engine.restart(job)?),
    }
}
