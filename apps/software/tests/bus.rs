//! The part that talks to Doma's services, against a fake one on a private bus.

mod support;

use doma_bus::types::{JobState, PendingState};
use doma_profile::{Activation, Change, Computers};
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Reply, Services, Told, Trouble};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use support::Shared;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// A bus of its own, which ends with the test.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start() -> Bus {
        let folder = tempfile::tempdir().expect("a folder");
        let config = folder.path().join("bus.conf");
        // No service folders: nothing of the owner's may ever start on it.
        let text = format!(
            r#"<busconfig><type>session</type><listen>unix:dir={}</listen><policy context="default">
            <allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            std::env::temp_dir().display()
        );
        std::fs::write(&config, text).expect("the config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        let output = daemon.stdout.take().expect("its output");
        BufReader::new(output)
            .read_line(&mut address)
            .expect("an address");
        Bus {
            daemon,
            address: address.trim().into(),
        }
    }

    async fn connect(&self) -> zbus::Connection {
        let builder = zbus::connection::Builder::address(self.address.as_str());
        builder.build().await.expect("a connection")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// An app that has started to listen, and what it hears.
async fn app(bus: &Bus) -> (Services, UnboundedReceiver<Told>) {
    let services = Services::on(&bus.connect().await).await.expect("services");
    let (tell, mut heard) = unbounded_channel();
    tokio::spawn(services.clone().listen(move |told| tell.send(told).is_ok()));
    assert_eq!(next(&mut heard).await, Told::Ready);
    (services, heard)
}

async fn next(heard: &mut UnboundedReceiver<Told>) -> Told {
    let told = tokio::time::timeout(Duration::from_secs(10), heard.recv()).await;
    told.expect("news in time").expect("someone who tells")
}

async fn reply(services: &Services, ask: Ask) -> Result<Reply, Trouble> {
    match services.clone().answer(ask.clone()).await {
        Told::Answer {
            ask: answered,
            reply,
        } => {
            assert_eq!(answered, ask);
            reply
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn debian_uses_the_search_for_the_list_and_the_stable_id_for_installation() {
    let bus = Bus::start();
    let doma = Shared::new(FakeDoma::new());
    let server = bus.connect().await;
    doma.serve(&server).await.unwrap();
    let (services, _heard) = app(&bus).await;
    let id = "download.debian.0123456789abcdef0123456789abcdef";
    for (ask, kind) in [
        (Ask::ReadDebian("sketch".into()), "list"),
        (Ask::InstallFromDebian(id.into()), "apps"),
    ] {
        let Ok(Reply::Job(job)) = reply(&services, ask.clone()).await else {
            panic!("no job");
        };
        assert_eq!(job.kind, kind);
        assert!(doma.lock().asked.contains(&ask));
    }
    assert_eq!(doma.lock().downloads[0].id, id);
}

#[tokio::test]
async fn an_app_of_the_set_comes_over_the_bus() {
    let bus = Bus::start();
    let doma = Shared::new(FakeDoma::new());
    let server = bus.connect().await;
    doma.serve(&server).await.expect("to serve");
    let (services, mut heard) = app(&bus).await;
    let blender = Change::AddApp {
        app: "blender".into(),
        computers: Computers::All,
    };
    let Ok(Reply::Applied(applied)) = reply(&services, Ask::Apply(vec![blender])).await else {
        panic!("not applied")
    };
    assert_eq!(applied.activation, Activation::Live);
    let Told::JobChanged(job) = next(&mut heard).await else {
        panic!("nobody gets it")
    };
    assert_eq!(
        (job.kind.as_str(), job.about.as_deref(), job.text.as_str()),
        ("apps", Some("blender"), "Getting Blender ready")
    );
    assert_eq!(next(&mut heard).await, Told::Changed);
    let Ok(Reply::State(state)) = reply(&services, Ask::State).await else {
        panic!("no state")
    };
    let pending = &state.status.pending[0];
    assert_eq!(pending.app_of_the_set(), Some("blender"));
    assert_eq!(pending.state, PendingState::Building);
}

#[tokio::test]
async fn an_app_that_needs_the_system_is_installed_over_the_bus() {
    let bus = Bus::start();
    let doma = Shared::new(FakeDoma::new());
    let server = bus.connect().await;
    doma.serve(&server).await.expect("to serve");
    let (services, mut heard) = app(&bus).await;

    let Ok(Reply::State(state)) = reply(&services, Ask::State).await else {
        panic!("no state")
    };
    assert_eq!(state.setup.software.apps, ["firefox"]);
    assert_eq!(state.status.computer.as_deref(), Some("desktop"));

    let steam = Change::AddApp {
        app: "steam".into(),
        computers: Computers::All,
    };
    let Ok(Reply::Applied(applied)) = reply(&services, Ask::Apply(vec![steam.clone()])).await
    else {
        panic!("not applied")
    };
    assert_eq!(applied.activation, Activation::Rebuild);
    assert_eq!(next(&mut heard).await, Told::Changed);
    assert!(doma.lock().asked.contains(&Ask::Apply(vec![steam])));

    let Ok(Reply::Job(job)) = reply(&services, Ask::Build).await else {
        panic!("no job")
    };
    assert_eq!((job.kind.as_str(), job.state), ("build", JobState::Running));
    assert_eq!(next(&mut heard).await, Told::Changed);
    doma.lock().progress(&job.id, 40, "Building Steam");
    doma.lock().finish(&job.id, JobState::Done, None);
    doma.send_news(&server).await.expect("signals");
    let Told::JobChanged(news) = next(&mut heard).await else {
        panic!("no progress")
    };
    assert_eq!(
        (news.percent, news.text.as_str()),
        (Some(40), "Building Steam")
    );
    let Told::JobChanged(news) = next(&mut heard).await else {
        panic!("no end")
    };
    assert_eq!(news.state, JobState::Done);

    let Ok(Reply::State(state)) = reply(&services, Ask::State).await else {
        panic!("no state")
    };
    assert_eq!(state.status.pending[0].state, PendingState::Built);
    let snapshot = state.status.pending[0].snapshot.clone().expect("built");
    assert!(matches!(
        reply(&services, Ask::Activate(snapshot)).await,
        Ok(Reply::Job(_))
    ));
    assert_eq!(
        reply(&services, Ask::Open("firefox".into())).await,
        Ok(Reply::Done)
    );
}

#[tokio::test]
async fn every_question_reaches_its_method() {
    let bus = Bus::start();
    let doma = Shared::new(FakeDoma::new());
    let server = bus.connect().await;
    doma.serve(&server).await.expect("to serve");
    let (services, _heard) = app(&bus).await;
    let started = |reply: Result<Reply, Trouble>, kind: &str| match reply {
        Ok(Reply::Job(job)) => assert_eq!(job.kind, kind),
        other => panic!("{other:?}"),
    };
    started(
        reply(&services, Ask::LookForUpdates).await,
        "look-for-updates",
    );
    started(reply(&services, Ask::Update).await, "update");
    assert_eq!(
        reply(&services, Ask::Cancel("job-1".into())).await,
        Ok(Reply::Done)
    );
    assert_eq!(
        reply(&services, Ask::Undo("change-1".into())).await,
        Ok(Reply::Done)
    );
    assert_eq!(reply(&services, Ask::KeepVersion).await, Ok(Reply::Done));
    let updates = FakeDoma::ten_updates();
    assert_eq!(
        reply(&services, Ask::Updates).await,
        Ok(Reply::Updates(updates.into()))
    );
}

#[tokio::test]
async fn refusals_come_with_their_sentence() {
    let bus = Bus::start();
    let doma = Shared::new(FakeDoma::new());
    let refusal = "doma.toml:7: unknown key \"wallpapper\".";
    doma.lock().refuse.push_back((
        |ask| *ask == Ask::Build,
        Trouble::new(Kind::Refused, refusal),
    ));
    doma.lock().refuse.push_back((
        |ask| *ask == Ask::State,
        Trouble::new(Kind::NotFound, "No profile."),
    ));
    let server = bus.connect().await;
    doma.serve(&server).await.expect("to serve");
    let (services, _heard) = app(&bus).await;
    assert_eq!(
        reply(&services, Ask::Build).await,
        Err(Trouble::new(Kind::Refused, refusal))
    );
    assert_eq!(
        reply(&services, Ask::State).await,
        Err(Trouble::new(Kind::NotFound, "No profile."))
    );
    let unknown = reply(&services, Ask::Job("job-9".into()))
        .await
        .expect_err("no such job");
    assert_eq!(unknown.kind, Kind::NotFound);
}

#[tokio::test]
async fn a_service_can_be_missing_vanish_and_come_back() {
    let bus = Bus::start();
    let (services, mut heard) = app(&bus).await;
    let trouble = reply(&services, Ask::State)
        .await
        .expect_err("nobody is there");
    assert_eq!(trouble.kind, Kind::Gone);
    assert_eq!(
        trouble.text,
        "Doma's profile service isn't running. It starts again by itself."
    );

    let server = bus.connect().await;
    let doma = Shared::new(FakeDoma::new());
    doma.serve(&server).await.expect("to serve");
    assert_eq!(next(&mut heard).await, Told::Ready);
    assert!(reply(&services, Ask::State).await.is_ok());

    server.close().await.expect("to close");
    assert!(matches!(next(&mut heard).await, Told::Gone(_)));
    let server = bus.connect().await;
    doma.serve(&server).await.expect("to serve again");
    assert_eq!(next(&mut heard).await, Told::Ready);
}

/// Only what every version of the service has.
struct Older;

#[zbus::interface(name = "os.doma.Profile1")]
impl Older {
    fn setup(&self) -> String {
        serde_json::to_string(&FakeDoma::new().setup).expect("plain data")
    }
    fn status(&self) -> String {
        r#"{"computer":"desktop","computers":["desktop"],"something-new":1}"#.into()
    }
    fn build(&self) -> String {
        "job-1".into()
    }
}

#[tokio::test]
async fn an_older_service_still_says_what_is_installed_here() {
    let bus = Bus::start();
    let server = bus.connect().await;
    server
        .object_server()
        .at(doma_bus::PROFILE.path, Older)
        .await
        .expect("to serve");
    server
        .request_name(doma_bus::PROFILE.bus)
        .await
        .expect("the name");
    let (services, _heard) = app(&bus).await;
    let state = reply(&services, Ask::State).await;
    assert!(matches!(state, Ok(Reply::State(_))), "{state:?}");
    let trouble = reply(&services, Ask::LookForUpdates)
        .await
        .expect_err("it can't");
    assert_eq!(trouble.kind, Kind::Unsupported);
    // The job runs, even if nobody can say how it is doing.
    let Ok(Reply::Job(job)) = reply(&services, Ask::Build).await else {
        panic!("no job")
    };
    assert_eq!((job.id.as_str(), job.state), ("job-1", JobState::Running));
}
