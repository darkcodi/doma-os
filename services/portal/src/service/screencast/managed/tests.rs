use super::*;
use doma_permissions::App;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::{
    fs,
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};
use zbus::object_server::SignalEmitter;

#[path = "../../../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

async fn soon<T>(wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .expect("the watch did not respond")
}

#[tokio::test]
async fn the_original_pidfd_and_the_registration_each_end_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("launch");
    fs::write(&path, "first").unwrap();
    let mut child = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = Pid::from_raw(child.id().cast_signed()).unwrap();
    let held = pidfd_open(pid, PidfdFlags::empty()).unwrap();
    let changed = kernel(&held, &path).unwrap();
    fs::write(&path, "second").unwrap();
    soon(changed).await;
    let replaced = kernel(&held, &path).unwrap();
    fs::rename(&path, dir.path().join("gone")).unwrap();
    fs::write(&path, "second").unwrap();
    soon(replaced).await;
    let exited = kernel(&held, &path).unwrap();
    drop(child.stdin.take());
    soon(exited).await;
    assert!(child.wait().unwrap().success());
    fs::remove_file(&path).unwrap();
    assert!(kernel(&held, &path).is_err());
}

fn bus(dir: &Path) -> ends::Bus {
    let config = dir.join("bus.conf");
    fs::write(&config, format!(
        "<busconfig><type>session</type><listen>unix:path={}/bus</listen><policy context=\"default\">\
         <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
         <allow own=\"*\"/></policy></busconfig>", dir.display(),
    )).unwrap();
    ends::Bus::start(&config, |_| {})
}

async fn connect(bus: &ends::Bus) -> Connection {
    zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_session_ends_with_the_original_client_or_frontend() {
    let dir = tempfile::tempdir().unwrap();
    let bus = bus(dir.path());
    let portal = connect(&bus).await;
    let app = connect(&bus).await;
    let frontend = connect(&bus).await;
    frontend.request_name(FRONTEND).await.unwrap();
    let name = frontend.unique_name().unwrap().as_str();
    let client = app.unique_name().unwrap().to_string();
    assert!(connections(&portal, &client, name).await.is_err());
    let gone = connections(&portal, name, &client).await.unwrap();
    app.close().await.unwrap();
    soon(gone).await;
    assert!(connections(&portal, name, &client).await.is_err());
    let app = connect(&bus).await;
    let gone = connections(&portal, name, app.unique_name().unwrap().as_str())
        .await
        .unwrap();
    frontend.release_name(FRONTEND).await.unwrap();
    app.request_name(FRONTEND).await.unwrap();
    soon(gone).await;
}

struct Answers(Mutex<Level>);

#[zbus::interface(name = "os.doma.Permissions1")]
impl Answers {
    fn app(&self, app: &str) -> String {
        let mut found = App {
            app: app.into(),
            ..App::default()
        };
        found.levels.insert(Kind::Screen, *self.0.lock().unwrap());
        serde_json::to_string(&found).unwrap()
    }

    #[zbus(signal)]
    async fn permissions_changed(emitter: &SignalEmitter<'_>, app: &str) -> zbus::Result<()>;
}

#[tokio::test]
async fn once_survives_ask_but_a_withdrawn_yes_and_a_replaced_service_end_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let bus = bus(dir.path());
    let portal = connect(&bus).await;
    let service = connect(&bus).await;
    let name = PERMISSIONS.bus;
    let app = "org.example.Meeting";
    let install = async |server: &Connection, level| {
        server
            .object_server()
            .at(PERMISSIONS.path, Answers(Mutex::new(level)))
            .await
            .unwrap();
        server.request_name(name).await.unwrap();
    };
    install(&service, Level::Ask).await;
    let answers = service
        .object_server()
        .interface::<_, Answers>(PERMISSIONS.path)
        .await
        .unwrap();
    let change = async |level, who: &str| {
        *answers.get().await.0.lock().unwrap() = level;
        Answers::permissions_changed(answers.signal_emitter(), who)
            .await
            .unwrap();
    };
    let checked = Arc::new(tokio::sync::Notify::new());
    let done = checked.clone();
    let (once, mut lost) = Grant::watch(&portal, app, move || {
        done.notify_one();
        true
    })
    .await
    .unwrap();
    assert_eq!(once.initial, Level::Ask);
    change(Level::Ask, "").await;
    tokio::select! {
        biased;
        () = &mut lost => panic!("a one-time choice still counts"),
        () = soon(checked.notified()) => {}
    }
    change(Level::No, app).await;
    soon(lost).await;
    assert!(!once.valid().await);

    change(Level::Yes, app).await;
    let (_, lost) = Grant::watch(&portal, app, || false).await.unwrap();
    change(Level::Yes, app).await;
    soon(lost).await;
    let (standing, lost) = Grant::watch(&portal, app, || true).await.unwrap();
    assert_eq!(standing.initial, Level::Yes);
    change(Level::Ask, "").await;
    assert!(
        !standing.valid().await,
        "a change during negotiation must prevent the first frame"
    );
    soon(lost).await;

    change(Level::Yes, app).await;
    let (old, lost) = Grant::watch(&portal, app, || true).await.unwrap();
    let replacement = connect(&bus).await;
    service.release_name(name).await.unwrap();
    install(&replacement, Level::Yes).await;
    assert!(
        !old.valid().await,
        "the original service still answers under its unique name"
    );
    soon(lost).await;
    let (new, lost) = Grant::watch(&portal, app, || true).await.unwrap();
    assert!(new.valid().await);
    replacement.release_name(name).await.unwrap();
    soon(lost).await;
}
