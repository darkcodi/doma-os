//! Serves a [`World`] on a message bus, in place of the profile service and the session manager.

use crate::fake::World;
use crate::service::{Call, Code, Failure, Reply, Signal};
use doma_bus::{Error, PROFILE, SESSION};
use serde::Serialize;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use zbus::object_server::SignalEmitter;

/// The world, shared by both services and by whoever moves it on.
pub type Shared = Arc<Mutex<World>>;

struct Profile(Shared);
struct Session(Shared);

/// Both services on one connection. They are gone when it is dropped.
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

/// Says what the world has to say, and moves its jobs on, one step after each pause. Goes on for good.
pub async fn live(
    connection: zbus::Connection,
    world: Shared,
    pause: Duration,
) -> zbus::Result<()> {
    loop {
        speak(&connection, &world).await?;
        tokio::time::sleep(pause).await;
        lock(&world).step();
    }
}

/// Sends the signals that have come up.
pub async fn speak(connection: &zbus::Connection, world: &Shared) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(connection, PROFILE.path)?;
    loop {
        let Some(signal) = lock(world).signals.pop_front() else {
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

fn lock(world: &Shared) -> std::sync::MutexGuard<'_, World> {
    world.lock().unwrap_or_else(PoisonError::into_inner)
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
    match lock(world).answer(call).map_err(error)? {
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
        Ok(lock(&self.0).at_risk.clone())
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
        let app = if app == "files" { "files" } else { "settings" };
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
