//! Over a real message bus, which belongs to the test alone.

use super::*;
use crate::fake::World;
use crate::fake_bus::{Shared, serve, speak};
use doma_bus::types::JobState;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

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

struct Bus {
    _config: tempfile::TempDir,
    daemon: Child,
    address: String,
}

impl Bus {
    fn start() -> Bus {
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
        Bus {
            _config: config,
            daemon,
            address: address.trim().into(),
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn link(bus: &Bus) -> (Link, UnboundedReceiver<Signal>) {
    let (say, heard) = unbounded_channel();
    let link = Link::on(Some(bus.address.clone()), move |signal| {
        let _ = say.send(signal);
    });
    (link, heard)
}

async fn next(heard: &mut UnboundedReceiver<Signal>) -> Signal {
    let next = tokio::time::timeout(Duration::from_secs(20), heard.recv()).await;
    next.expect("a signal within 20 seconds").expect("a signal")
}

#[tokio::test]
async fn questions_and_answers_cross_the_bus() {
    let bus = Bus::start();
    let world: Shared = Arc::new(Mutex::new(World::studio()));
    world.lock().unwrap().signals.clear();
    let service = serve(Some(&bus.address), world.clone()).await.unwrap();
    let (link, mut heard) = link(&bus);

    // What crosses the bus is what the model would get from the world itself.
    let versions: Vec<String> = world
        .lock()
        .unwrap()
        .versions
        .iter()
        .map(|m| m.version.id.clone())
        .collect();
    let calls = [
        Call::Status,
        Call::Setup,
        Call::Versions,
        Call::Compare(versions[3].clone()),
        Call::ChangesIn(versions[1].clone()),
        Call::DiffOf(versions[1].clone()),
        Call::Diff(vec!["id-appearance-wallpaper".into()]),
        Call::Incoming,
        Call::CheckRepository("git@example.org:ana/doma.git".into()),
        Call::AtRisk,
    ];
    for call in calls {
        let expected = world.lock().unwrap().answer(&call);
        assert_eq!(link.ask(call.clone()).await, expected, "{call:?}");
    }

    // A job: its ID first, and everything it says.
    let Ok(Reply::Started(id)) = link.ask(Call::Push).await else {
        panic!("no job");
    };
    while world.lock().unwrap().step() {}
    speak(&service, &world).await.unwrap();
    let mut last = None;
    while last != Some(JobState::Failed) {
        if let Signal::Job(job) = next(&mut heard).await {
            assert_eq!(job.id, id);
            last = Some(job.state);
        }
    }

    // A refusal keeps its name and its words.
    let commit = Call::Commit {
        message: "x".into(),
        changes: Vec::new(),
    };
    let failure = Failure::new(Code::NeedsChanges, "Get the changes first.");
    world
        .lock()
        .unwrap()
        .refuse
        .push((commit.clone(), failure.clone()));
    assert_eq!(link.ask(commit).await, Err(failure));
    assert_eq!(
        link.ask(Call::Restart { anyway: true }).await,
        Ok(Reply::Nothing)
    );
    assert_eq!(
        world.lock().unwrap().session,
        [Call::Restart { anyway: true }]
    );
}

#[tokio::test]
async fn a_service_that_comes_and_goes_is_noticed() {
    let bus = Bus::start();
    let (link, mut heard) = link(&bus);
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));

    let world: Shared = Arc::new(Mutex::new(World::new()));
    let service = serve(Some(&bus.address), world).await.unwrap();
    assert_eq!(next(&mut heard).await, Signal::Here);
    assert!(link.ask(Call::Status).await.is_ok());

    service.close().await.unwrap();
    assert_eq!(next(&mut heard).await, Signal::Gone);
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
}

#[tokio::test]
async fn without_a_bus_it_says_so_and_tries_again_when_asked() {
    let link = Link::on(Some("unix:path=/nonexistent/bus".into()), |_| {});
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
}
