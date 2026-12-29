//! Serves a [`World`] on a message bus, in place of the profile service and the session manager.

use crate::fake::World;
use crate::service::{Call, Code, Failure, Reply, Signal};
use doma_bus::{Error, PROFILE, SESSION};
use serde::Serialize;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
use zbus::object_server::SignalEmitter;

/// The world, shared by both services and by whoever moves it on.
#[derive(Clone)]
pub struct Shared(Arc<Inner>);

struct Inner {
    world: Mutex<World>,
    /// The world may have something to say.
    news: Notify,
}

impl Shared {
    pub fn new(world: World) -> Shared {
        Shared(Arc::new(Inner {
            world: Mutex::new(world),
            news: Notify::new(),
        }))
    }

    /// Looks at the world or changes it. What it says then goes over the bus.
    pub fn with<T>(&self, change: impl FnOnce(&mut World) -> T) -> T {
        let result = change(&mut self.0.world.lock().unwrap_or_else(PoisonError::into_inner));
        self.0.news.notify_one();
        result
    }

    /// Without news, or whoever waits for a job would hear of it again and again, and never get to its next step.
    fn is_idle(&self) -> bool {
        let world = self.0.world.lock();
        world.unwrap_or_else(PoisonError::into_inner).is_idle()
    }
}

struct Profile(Shared);
struct Session(Shared);

/// Both services on one connection. They are gone when it is closed.
pub async fn serve(bus: Option<&str>, world: Shared) -> zbus::Result<zbus::Connection> {
    let builder = match bus {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::session(),
    };
    builder
        .serve_at(PROFILE.path, Profile(world.clone()))
        .serve_at(SESSION.path, Session(world))
        .name(PROFILE.bus)
        .name(SESSION.bus)
        .build()
        .await
}

/// Says what the world has to say, for good. With a pause, its jobs move on by themselves, one step after each.
pub async fn live(
    connection: zbus::Connection,
    world: Shared,
    pause: Option<Duration>,
) -> zbus::Result<()> {
    loop {
        speak(&connection, &world).await?;
        let step = async {
            match pause.filter(|_| !world.is_idle()) {
                Some(pause) => tokio::time::sleep(pause).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = world.0.news.notified() => {}
            () = step => {
                world.with(World::step);
            }
        }
    }
}

/// Sends the signals that have come up.
pub async fn speak(connection: &zbus::Connection, world: &Shared) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(connection, PROFILE.path)?;
    loop {
        let signal = {
            let mut world = world.0.world.lock().unwrap_or_else(PoisonError::into_inner);
            world.signals.pop_front()
        };
        let Some(signal) = signal else {
            return Ok(());
        };
        match signal {
            Signal::Status => Profile::status_changed(&emitter).await?,
            Signal::Setup => Profile::changed(&emitter, Vec::new()).await?,
            Signal::Job(job) => {
                Profile::job_changed(&emitter, serde_json::json!(job).to_string()).await?
            }
            Signal::Gone | Signal::Here => {}
        }
    }
}

fn text(value: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::Failed(error.to_string()))
}

fn error(failure: Failure) -> Error {
    let text = failure.text;
    match failure.code {
        Code::NotFound => Error::NotFound(text),
        Code::Refused => Error::Refused(text),
        Code::Denied => Error::Denied(text),
        Code::Busy => Error::Busy(text),
        Code::Timeout => Error::Timeout(text),
        Code::NeedsAnswer => Error::NeedsAnswer(text),
        Code::NeedsChanges => Error::NeedsChanges(text),
        Code::Changed => Error::Changed(text),
        Code::InvalidProfile => Error::InvalidProfile(text),
        Code::NewerSchema => Error::NewerSchema(text),
        Code::BuildFailed => Error::BuildFailed(text),
        Code::Unavailable => Error::Unavailable(text),
        Code::Cancelled | Code::Failed => Error::Failed(text),
    }
}

/// The answer to a call, in the form in which it travels.
fn answer(world: &Shared, call: &Call) -> Result<String, Error> {
    match world.with(|world| world.answer(call)).map_err(error)? {
        Reply::Nothing | Reply::Finished(_) | Reply::Paths(_) => Ok(String::new()),
        Reply::Text(text) | Reply::Started(text) => Ok(text),
        Reply::Job(job) => text(&job),
        Reply::Status(status) => text(&status),
        Reply::Setup(setup) => text(&setup),
        Reply::Versions(versions) => text(&versions),
        Reply::Visit(visit) => text(&visit),
        Reply::Differences(differences) => text(&differences),
        Reply::Incoming(incoming) => text(&incoming),
        Reply::Repository(repository) => text(&repository),
        Reply::MissingAuthor(author) => text(&author),
    }
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    async fn setup(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Setup)
    }
    async fn status(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Status)
    }
    async fn diff(&self, changes: Vec<String>) -> Result<String, Error> {
        answer(&self.0, &Call::Diff(changes))
    }
    async fn git_author(&self) -> Result<String, Error> {
        self.0.with(|world| text(&world.author))
    }
    async fn set_git_author(&self, name: String, email: String) -> Result<(), Error> {
        answer(
            &self.0,
            &Call::SetAuthor(doma_bus::types::GitAuthor { name, email }),
        )
        .map(|_| ())
    }
    async fn commit(&self, message: String, changes: Vec<String>) -> Result<String, Error> {
        answer(&self.0, &Call::Commit { message, changes })
    }
    async fn push(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Push)
    }
    async fn look(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Look)
    }
    async fn incoming(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Incoming)
    }
    async fn get_changes(&self, answers: String) -> Result<String, Error> {
        let answers = serde_json::from_str(&answers).map_err(|e| Error::Refused(e.to_string()))?;
        answer(&self.0, &Call::GetChanges(answers))
    }
    async fn versions(&self, limit: u32) -> Result<String, Error> {
        let _ = limit;
        answer(&self.0, &Call::Versions)
    }
    async fn compare(&self, version: String) -> Result<String, Error> {
        answer(&self.0, &Call::Compare(version))
    }
    async fn changes_in(&self, version: String) -> Result<String, Error> {
        answer(&self.0, &Call::ChangesIn(version))
    }
    async fn diff_of(&self, version: String) -> Result<String, Error> {
        answer(&self.0, &Call::DiffOf(version))
    }
    async fn visit(&self, version: String) -> Result<String, Error> {
        answer(&self.0, &Call::Visit(version))
    }
    async fn end_visit(&self) -> Result<String, Error> {
        answer(&self.0, &Call::EndVisit)
    }
    async fn keep_version(&self) -> Result<String, Error> {
        answer(&self.0, &Call::KeepVersion)
    }
    async fn build(&self) -> Result<String, Error> {
        answer(&self.0, &Call::Build)
    }
    async fn activate(&self, snapshot: String) -> Result<String, Error> {
        answer(&self.0, &Call::Activate(snapshot))
    }
    async fn undo(&self, change: String) -> Result<(), Error> {
        answer(&self.0, &Call::Undo(change)).map(|_| ())
    }
    async fn check_repository(&self, address: String) -> Result<String, Error> {
        answer(&self.0, &Call::CheckRepository(address))
    }
    async fn at_risk(&self) -> Result<Vec<String>, Error> {
        Ok(self.0.with(|world| world.at_risk.clone()))
    }
    async fn job(&self, id: String) -> Result<String, Error> {
        answer(&self.0, &Call::Job(id))
    }
    async fn cancel(&self, id: String) -> Result<(), Error> {
        answer(&self.0, &Call::Cancel(id)).map(|_| ())
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn job_changed(emitter: &SignalEmitter<'_>, job: String) -> zbus::Result<()>;
}

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    async fn leave(&self, how: String) -> Result<(), Error> {
        let anyway = how == "restart-anyway";
        answer(&self.0, &Call::Restart { anyway }).map(|_| ())
    }
    async fn open(&self, app: String, files: Vec<String>, token: String) -> Result<u32, Error> {
        let _ = token;
        let app = match app.as_str() {
            "explorer" => "explorer",
            "settings" => "settings",
            "changes" => "changes",
            "history" => "history",
            _ => return Err(Error::NotFound(app)),
        };
        answer(&self.0, &Call::OpenApp(app, files)).map(|_| 1)
    }
}

/// Names no folder with services, so that nothing of the owner's is ever started by a test.
const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#;

/// A message bus that belongs to one test, and ends with it.
pub struct TestBus {
    _config: tempfile::TempDir,
    daemon: Child,
    address: String,
}

impl TestBus {
    pub fn start() -> TestBus {
        let config = tempfile::tempdir().expect("a folder");
        let file = config.path().join("bus.conf");
        std::fs::write(
            &file,
            CONFIG.replace("/tmp", &config.path().to_string_lossy()),
        )
        .expect("a file");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", file.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("these tests need dbus-daemon");
        let mut address = String::new();
        let stdout = daemon.stdout.take().expect("its output");
        BufReader::new(stdout)
            .read_line(&mut address)
            .expect("an address");
        TestBus {
            _config: config,
            daemon,
            address: address.trim().into(),
        }
    }
}

impl TestBus {
    pub fn address(&self) -> &str {
        &self.address
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// A world on a bus of its own, alive on a thread of its own until this is dropped. For tests of whole windows.
pub struct Stage {
    pub world: Shared,
    bus: TestBus,
    end: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Stage {
    /// Jobs end soon after they began.
    pub fn new(world: World) -> Stage {
        Stage::open(world, Some(Duration::from_millis(5)))
    }

    /// Jobs only move on with [`World::step`].
    pub fn still(world: World) -> Stage {
        Stage::open(world, None)
    }

    fn open(world: World, pause: Option<Duration>) -> Stage {
        let bus = TestBus::start();
        let world = Shared::new(world);
        let (end, ended) = oneshot::channel::<()>();
        let (ready, is_ready) = std::sync::mpsc::channel();
        let (address, inside) = (bus.address().to_owned(), world.clone());
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            runtime.expect("a runtime").block_on(async move {
                let connection = serve(Some(&address), inside.clone())
                    .await
                    .expect("the names on the bus");
                let _ = ready.send(());
                tokio::select! {
                    _ = ended => {}
                    end = live(connection.clone(), inside, pause) => end.expect("the bus"),
                }
                let _ = connection.close().await;
            });
        });
        is_ready.recv().expect("the services");
        Stage {
            world,
            bus,
            end: Some(end),
            thread: Some(thread),
        }
    }

    pub fn address(&self) -> &str {
        self.bus.address()
    }

    /// The services vanish. The bus stays.
    pub fn vanish(&mut self) {
        if let Some(end) = self.end.take() {
            let _ = end.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.vanish();
    }
}
