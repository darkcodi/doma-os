//! A computer in a temporary folder: a home folder, a message bus of its own, the real service, and stand-ins for the
//! helpers and the confirmation prompt.

// Every test file uses another part of this.
#![allow(dead_code)]

use doma_bus::types::{Applied, Ask, Folder, Job, JobState};
use doma_bus::{ProfileProxy, types};
use doma_profile::{Change, Setup};
use futures_util::StreamExt;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use zbus::object_server::SignalEmitter;

/// Nothing here takes this long. It only ends a test that hangs.
pub const DEADLINE: Duration = Duration::from_secs(60);

/// The profile that most tests start with.
pub const PROFILE: &str = r#"# My profile.
schema = 1
name = "Animation studio"
build = "1.0"

[software]
apps = [
  "firefox", # the browser
]

[keep]
folders = [
  "~/Documents",
  "~/.config",
]
"#;

pub struct Computer {
    pub folder: tempfile::TempDir,
    bus: Child,
    pub address: String,
    service: Option<Child>,
    /// The connection of the test. It has the name of no program, so the service asks before anything big.
    pub connection: zbus::Connection,
}

impl Drop for Computer {
    fn drop(&mut self) {
        for child in self.service.iter_mut().chain([&mut self.bus]) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Computer {
    /// Without a profile, and without the service.
    pub async fn empty() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for place in ["home/.config", "run", "system/doma"] {
            fs::create_dir_all(root.join(place)).unwrap();
        }
        let (bus, address) = start_bus(root);
        let connection = connect(&address).await;
        let computer = Computer {
            folder,
            bus,
            address,
            service: None,
            connection,
        };
        computer.write(".local/state/doma/local.toml", "computer = \"desktop\"\n");
        computer
    }

    /// With this `doma.toml`, and the service.
    pub async fn with(text: &str) -> Computer {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", text);
        computer.start().await;
        computer
    }

    /// Starts the real program and waits until it has its name.
    pub async fn start(&mut self) {
        let name = doma_bus::PROFILE.bus;
        let bus = zbus::fdo::DBusProxy::new(&self.connection).await.unwrap();
        let mut owners = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        self.service = Some(self.command().spawn().unwrap());
        // The end of the one before may only be told now.
        while in_time(owners.next())
            .await
            .unwrap()
            .args()
            .unwrap()
            .new_owner
            .is_none()
        {}
    }

    fn command(&self) -> Command {
        // With the signal ignored, a write beyond the limit of [`Computer::disk_is_full`] fails like one to a full disk.
        let mut command = Command::new("sh");
        // Stand-ins of a test come first.
        let mut path = self.outside("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        command
            .args(["-c", "trap '' XFSZ; exec \"$0\" \"$@\""])
            .arg(env!("CARGO_BIN_EXE_doma-profile-service"))
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home(""))
            .env("USER", "amber")
            .env("DOMA_SCREEN", "test")
            .env("DOMA_PERSISTENT", self.folder.path().join("persistent"))
            .env(
                "DOMA_LOG",
                std::env::var("DOMA_LOG").unwrap_or("warn".into()),
            )
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .arg("--system")
            .arg(self.folder.path().join("system"))
            .arg("--about")
            .arg(self.folder.path().join("system.json"));
        command
    }

    /// Waits until the service ends by itself.
    pub async fn ends(&mut self) -> std::process::ExitStatus {
        let mut service = self.service.take().unwrap();
        in_time(tokio::task::spawn_blocking(move || service.wait()))
            .await
            .unwrap()
            .unwrap()
    }

    pub async fn stop(&mut self) {
        if let Some(mut service) = self.service.take() {
            service.kill().unwrap();
            service.wait().unwrap();
        }
    }

    pub fn pid(&self) -> u32 {
        self.service.as_ref().unwrap().id()
    }

    /// From now on, the service and the programs that it starts can't write a byte to any file, or they can again.
    pub fn disk_is_full(&self, full: bool) {
        use rustix::process::{Pid, Resource, Rlimit, prlimit};
        let limit = Rlimit {
            current: full.then_some(0),
            maximum: None,
        };
        let pid = Pid::from_raw(self.pid().try_into().unwrap());
        prlimit(pid, Resource::Fsize, limit).unwrap();
    }

    /// Gives the profile a recovery key, which lets this computer in as well.
    pub async fn set_up_secrets(&self) -> doma_secrets::RecoveryKey {
        let key = doma_secrets::RecoveryKey::generate();
        self.type_recovery_key("SetRecoveryKey", &key).await;
        key
    }

    /// `SetRecoveryKey` or `Recover`, with an owner who agrees.
    pub async fn type_recovery_key(&self, method: &str, key: &doma_secrets::RecoveryKey) {
        use std::io::Write;
        let (_prompt, _bus) = Prompt::on(self, "yes").await;
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(key.words().as_bytes()).unwrap();
        drop(writer);
        let words = zbus::Fd::from(std::os::fd::OwnedFd::from(reader));
        let name = doma_bus::PROFILE;
        let done = self.connection.call_method(
            Some(name.bus),
            name.path,
            Some(name.interface),
            method,
            &words,
        );
        in_time(done).await.unwrap();
    }

    /// Another program of the same user.
    pub async fn other(&self) -> zbus::Connection {
        connect(&self.address).await
    }

    pub async fn proxy(&self) -> ProfileProxy<'static> {
        ProfileProxy::new(&self.connection).await.unwrap()
    }

    /// A path in the home folder.
    pub fn home(&self, path: &str) -> PathBuf {
        self.folder.path().join("home").join(path)
    }

    /// A path next to the home folder.
    pub fn outside(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.home(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.home(path)).unwrap()
    }

    pub fn doma_toml(&self) -> String {
        self.read(".config/doma/doma.toml")
    }

    pub async fn setup(&self) -> Setup {
        let setup = in_time(self.proxy().await.setup()).await.unwrap();
        serde_json::from_str(&setup).unwrap()
    }

    pub async fn apply(&self, changes: &[Change]) -> zbus::Result<Applied> {
        let changes = serde_json::to_string(changes).unwrap();
        let applied = in_time(self.proxy().await.apply(&changes)).await?;
        Ok(serde_json::from_str(&applied).unwrap())
    }

    pub async fn about(&self, folder: &str) -> Folder {
        let folder = in_time(self.proxy().await.folder(folder)).await.unwrap();
        serde_json::from_str(&folder).unwrap()
    }

    pub async fn status(&self) -> types::Status {
        let status = in_time(self.proxy().await.status()).await.unwrap();
        serde_json::from_str(&status).unwrap()
    }

    /// The status once it says what the test waits for.
    pub async fn status_until(&self, fits: impl Fn(&types::Status) -> bool) -> types::Status {
        let mut listener = self.listen().await;
        loop {
            let status = self.status().await;
            if fits(&status) {
                return status;
            }
            while listener.next().await != Signal::Status {}
        }
    }

    /// Makes everything that is there the first version.
    pub fn commit_by_hand(&self) {
        if !self.home(".config/doma/.git").exists() {
            self.git(&["init", "--quiet", "--initial-branch", "main"]);
        }
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", "Start"]);
    }

    pub async fn listen(&self) -> Listener {
        Listener::on(&self.connection).await
    }

    /// Runs Git in the profile.
    pub fn git(&self, arguments: &[&str]) -> String {
        git(&self.home(".config/doma"), arguments)
    }
}

pub fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Amber",
            "-c",
            "user.email=amber@example.org",
        ])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Hears everything the service says.
pub struct Listener {
    signals: mpsc::UnboundedReceiver<Signal>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Changed(Vec<String>),
    Status,
    Job(Job),
}

impl Listener {
    pub async fn on(connection: &zbus::Connection) -> Listener {
        let (send, signals) = mpsc::unbounded_channel();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(doma_bus::PROFILE.interface)
            .build()
            .unwrap();
        // One stream for all of them keeps their order.
        let mut stream =
            zbus::MessageStream::for_match_rule(rule, connection, std::num::NonZero::new(1000))
                .await
                .unwrap();
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let header = message.header();
                let signal = match header.member().unwrap().as_str() {
                    "Changed" => Signal::Changed(message.body().deserialize().unwrap()),
                    "StatusChanged" => Signal::Status,
                    "JobChanged" => {
                        let job: String = message.body().deserialize().unwrap();
                        Signal::Job(serde_json::from_str(&job).unwrap())
                    }
                    other => panic!("{other}"),
                };
                if send.send(signal).is_err() {
                    return;
                }
            }
        });
        Listener { signals }
    }

    pub async fn next(&mut self) -> Signal {
        in_time(self.signals.recv()).await.unwrap()
    }

    /// The next time that settings change.
    pub async fn changed(&mut self) -> Vec<String> {
        loop {
            if let Signal::Changed(keys) = self.next().await {
                return keys;
            }
        }
    }

    /// Everything a job says from now on, until it has ended.
    pub async fn all_of(&mut self, id: &str) -> Vec<Job> {
        let mut said = Vec::new();
        loop {
            if let Signal::Job(job) = self.next().await
                && job.id == id
            {
                let ended = matches!(
                    job.state,
                    JobState::Done | JobState::Failed | JobState::Cancelled
                );
                said.push(job);
                if ended {
                    return said;
                }
            }
        }
    }

    /// How a job ended.
    pub async fn end_of(&mut self, id: &str) -> Job {
        self.all_of(id).await.pop().unwrap()
    }

    /// The first word of a job in this state.
    pub async fn until(&mut self, id: &str, state: JobState) -> Job {
        loop {
            if let Signal::Job(job) = self.next().await
                && job.id == id
                && job.state == state
            {
                return job;
            }
        }
    }
}

/// The folder helper as the service sees it. It moves nothing, and does what the test says.
#[derive(Clone, Default)]
pub struct Helper {
    pub list: Arc<Mutex<Vec<String>>>,
    pub carried: Arc<Mutex<Vec<String>>>,
    /// What was asked, in order.
    pub calls: Arc<Mutex<Vec<String>>>,
    /// If set, `Keep` says that it waits for a program, and goes on after this rings.
    pub wait: Arc<Mutex<Option<Arc<Notify>>>>,
    pub fails: Arc<Mutex<Option<String>>>,
    /// Rings after each call that changes something.
    pub asked: Arc<Notify>,
}

impl Helper {
    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
        self.asked.notify_one();
    }

    /// Serves it on the bus of this computer.
    pub async fn on(&self, computer: &Computer) -> zbus::Connection {
        let connection = computer.other().await;
        let name = doma_bus::FOLDERS;
        connection
            .object_server()
            .at(name.path, self.clone())
            .await
            .unwrap();
        connection.request_name(name.bus).await.unwrap();
        connection
    }

    /// Waits until a call has been made that fits.
    pub async fn until(&self, call: &str) {
        in_time(async {
            while !self.calls.lock().unwrap().iter().any(|c| c == call) {
                self.asked.notified().await;
            }
        })
        .await;
    }
}

#[zbus::interface(name = "os.doma.Folders1")]
impl Helper {
    async fn keep(
        &self,
        path: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), doma_bus::Error> {
        self.note(format!("keep {path}"));
        Self::moving(
            &emitter,
            path.clone(),
            "copying".into(),
            50,
            200,
            String::new(),
        )
        .await?;
        let wait = self.wait.lock().unwrap().clone();
        if let Some(wait) = wait {
            Self::moving(
                &emitter,
                path.clone(),
                "waiting".into(),
                0,
                0,
                "Blender".into(),
            )
            .await?;
            wait.notified().await;
        }
        if let Some(why) = self.fails.lock().unwrap().clone() {
            return Err(doma_bus::Error::Failed(why));
        }
        self.list.lock().unwrap().push(path);
        Ok(())
    }

    async fn stop_keeping(&self, path: String) {
        self.list.lock().unwrap().retain(|folder| *folder != path);
        self.note(format!("stop {path}"));
    }

    async fn set_list(&self, paths: Vec<String>) {
        *self.list.lock().unwrap() = paths.clone();
        self.note(format!("list {}", paths.join(" ")));
    }

    async fn list(&self) -> Vec<String> {
        self.list.lock().unwrap().clone()
    }

    async fn set_carried(&self, paths: Vec<String>) {
        *self.carried.lock().unwrap() = paths.clone();
        // Without what comes along on every computer.
        let always = doma_profile::Keep::default().comes_along();
        let own: Vec<&str> = paths
            .iter()
            .filter(|path| !always.contains(path))
            .map(String::as_str)
            .collect();
        self.note(format!("carried {}", own.join(" ")));
    }

    async fn tidy(&self, days: u32) {
        self.note(format!("tidy {days}"));
    }

    #[zbus(signal)]
    async fn moving(
        emitter: &SignalEmitter<'_>,
        path: String,
        phase: String,
        done: u64,
        total: u64,
        detail: String,
    ) -> zbus::Result<()>;
}

/// The activation helper. It builds nothing, and says what the test wants.
#[derive(Clone, Default)]
pub struct Activation {
    /// Snapshots and what was done with them, in order.
    pub calls: Arc<Mutex<Vec<String>>>,
    /// If set, `Prepare` waits for this after it has told how far it is.
    pub wait: Arc<Mutex<Option<Arc<Notify>>>>,
    pub fails: Arc<Mutex<Option<String>>>,
    pub switch_fails: Arc<Mutex<Option<String>>>,
    /// The days of each call to clear away old versions.
    pub tidied: Arc<Mutex<Vec<u32>>>,
    pub changed: Arc<Notify>,
    pub needs_restart: Arc<Mutex<bool>>,
    /// Why. `None` is an older helper, which doesn't say.
    pub reasons: Arc<Mutex<Option<Vec<String>>>>,
    /// The stored passwords that came along with each build that had any.
    pub passwords: Arc<Mutex<Vec<serde_json::Value>>>,
    /// What the versions are called, as it was said last, and a ring for each time.
    pub names: Arc<Mutex<Vec<(u64, String)>>>,
    pub named: Arc<Notify>,
    prepared: Arc<Mutex<Vec<types::Prepared>>>,
    pub generations: Arc<Mutex<Vec<types::Generation>>>,
}

impl Activation {
    pub async fn on(&self, computer: &Computer) -> zbus::Connection {
        let connection = computer.other().await;
        let name = doma_bus::ACTIVATION;
        connection
            .object_server()
            .at(name.path, self.clone())
            .await
            .unwrap();
        connection.request_name(name.bus).await.unwrap();
        connection
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[zbus::interface(name = "os.doma.Activation1")]
impl Activation {
    async fn prepare(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
    ) -> Result<String, doma_bus::Error> {
        use doma_activation_helper::{flake::Machine, helper::prepared_id};
        use std::os::fd::AsRawFd;
        let folder = fs::read_link(format!("/proc/self/fd/{}", snapshot.as_raw_fd())).unwrap();
        let snapshot = folder.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(folder.join("setup.json").exists());
        let hardware = fs::read(format!("/proc/self/fd/{}", hardware.as_raw_fd())).unwrap();
        let id = prepared_id(&snapshot, &Machine::from_json(&hardware).unwrap()).unwrap();
        self.calls.lock().unwrap().push("prepare".into());
        Self::preparing(&emitter, id.clone(), "Building Blender".into(), 40).await?;
        let wait = self.wait.lock().unwrap().clone();
        if let Some(wait) = wait {
            wait.notified().await;
        }
        if let Some(why) = self.fails.lock().unwrap().clone() {
            return Err(doma_bus::Error::BuildFailed(why));
        }
        let reasons = self.reasons.lock().unwrap().clone();
        let older = reasons.is_none();
        let prepared = types::Prepared {
            system: format!("/nix/store/{id}-nixos-system"),
            id,
            snapshot,
            needs_restart: *self.needs_restart.lock().unwrap(),
            restarts: Vec::new(),
            reasons: reasons.unwrap_or_default(),
        };
        let mut text = serde_json::to_value(&prepared).unwrap();
        if older {
            text.as_object_mut().unwrap().remove("reasons");
        }
        let text = text.to_string();
        self.prepared.lock().unwrap().push(prepared);
        Ok(text)
    }

    async fn prepare_with_passwords(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
        passwords: zbus::OwnedFd,
    ) -> Result<String, doma_bus::Error> {
        use std::os::fd::AsRawFd;
        let text = fs::read(format!("/proc/self/fd/{}", passwords.as_raw_fd())).unwrap();
        let passwords = doma_activation_helper::flake::Passwords::from_json(&text).unwrap();
        assert!(!passwords.is_empty());
        let list: serde_json::Value = serde_json::from_slice(&text).unwrap();
        self.passwords.lock().unwrap().push(list);
        self.prepare(emitter, snapshot, hardware).await
    }

    async fn switch(&self, prepared: String, when: String) -> Result<(), doma_bus::Error> {
        self.calls.lock().unwrap().push(format!("switch {when}"));
        let found = self
            .prepared
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id == prepared)
            .cloned();
        let found = found.ok_or_else(|| doma_bus::Error::NotFound("Never prepared.".into()))?;
        if let Some(why) = self.switch_fails.lock().unwrap().take() {
            return Err(doma_bus::Error::Failed(why));
        }
        let mut generations = self.generations.lock().unwrap();
        for generation in generations.iter_mut() {
            generation.current &= when != "now";
        }
        let number = generations.len() as u64 + 1;
        generations.insert(
            0,
            types::Generation {
                number,
                system: found.system,
                snapshot: Some(found.snapshot),
                time: "2026-12-24T14:05:00+01:00".into(),
                current: when == "now",
                booted: false,
            },
        );
        Ok(())
    }

    async fn generations(&self) -> String {
        serde_json::to_string(&*self.generations.lock().unwrap()).unwrap()
    }

    async fn tidy(&self, days: u32) -> u32 {
        self.tidied.lock().unwrap().push(days);
        self.changed.notify_one();
        0
    }

    async fn name_versions(&self, names: Vec<(u64, String)>) {
        *self.names.lock().unwrap() = names;
        self.named.notify_one();
    }

    async fn service(&self, name: String, act: String) {
        let call = format!("service {name} {act}");
        self.calls.lock().unwrap().push(call);
    }

    async fn go_to(&self, generation: u64, when: String) {
        let call = format!("go to {generation} {when}");
        self.calls.lock().unwrap().push(call);
        for known in self.generations.lock().unwrap().iter_mut() {
            known.current = known.number == generation;
        }
    }

    #[zbus(signal)]
    async fn preparing(
        emitter: &SignalEmitter<'_>,
        prepared: String,
        text: String,
        percent: i32,
    ) -> zbus::Result<()>;
}

/// The confirmation prompt, with an owner who has made up their mind.
#[derive(Clone)]
pub struct Prompt {
    pub answer: Arc<Mutex<&'static str>>,
    pub asked: Arc<Mutex<Vec<Ask>>>,
}

impl Prompt {
    pub async fn on(computer: &Computer, answer: &'static str) -> (Prompt, zbus::Connection) {
        let prompt = Prompt {
            answer: Arc::new(Mutex::new(answer)),
            asked: Arc::default(),
        };
        let connection = computer.other().await;
        let name = doma_bus::CONFIRM;
        connection
            .object_server()
            .at(name.path, prompt.clone())
            .await
            .unwrap();
        connection.request_name(name.bus).await.unwrap();
        (prompt, connection)
    }

    pub fn asked(&self) -> Vec<Ask> {
        self.asked.lock().unwrap().clone()
    }
}

#[zbus::interface(name = "os.doma.Confirm1")]
impl Prompt {
    async fn ask(&self, ask: String) -> String {
        let ask = serde_json::from_str(&ask).unwrap();
        self.asked.lock().unwrap().push(ask);
        (*self.answer.lock().unwrap()).to_owned()
    }
}

/// Returns as soon as something is true on the disk, and a little later in later rounds, so that a kill hits another step
/// each time. The service tells nobody about these moments, so this has to look.
pub fn kill_when(what: impl Fn() -> bool, round: u64) {
    let until = std::time::Instant::now() + DEADLINE;
    while !what() {
        assert!(std::time::Instant::now() < until, "it never happened");
        std::thread::sleep(Duration::from_micros(50));
    }
    std::thread::sleep(Duration::from_micros(round * 700));
}

/// The part of a snapshot's name that says which desktop it is. The rest is about the files that came along.
pub fn id(snapshot: &str) -> &str {
    snapshot.split('+').next().unwrap()
}

/// The name of an error on the bus without its beginning, and its text.
pub fn error<T: std::fmt::Debug>(result: zbus::Result<T>) -> (String, String) {
    match result.unwrap_err() {
        zbus::Error::MethodError(name, text, _) => {
            let name = name.to_string();
            let name = name.strip_prefix("os.doma.Error.").unwrap_or(&name);
            (name.to_owned(), text.unwrap_or_default())
        }
        other => panic!("{other}"),
    }
}

pub async fn in_time<F: Future>(work: F) -> F::Output {
    tokio::time::timeout(DEADLINE, work).await.expect("in time")
}

pub async fn connect(address: &str) -> zbus::Connection {
    let builder = zbus::connection::Builder::address(address);
    builder.build().await.unwrap()
}

/// A bus with nobody on it, and which can't start anybody.
fn start_bus(root: &Path) -> (Child, String) {
    let config = format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
        root.display()
    );
    let file = root.join("bus.conf");
    fs::write(&file, config).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(&file)
        .args(["--nofork", "--nopidfile", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    let mut lines = BufReader::new(bus.stdout.as_mut().unwrap());
    lines.read_line(&mut address).unwrap();
    (bus, address.trim().to_owned())
}
