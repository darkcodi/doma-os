//! The welcome window against services on a bus of their own: they answer, refuse, vanish and come back.

use doma_bus::{Error, PROFILE, SESSION};
use doma_lock::person::Person;
use doma_welcome::service::{OPEN_PROFILE, Service};
use doma_welcome::welcome::{Do, Saved, Trouble, Welcome};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{Connection, connection::Builder, interface, object_server::SignalEmitter};

const SOON: Duration = Duration::from_secs(20);

/// A `dbus-daemon` that knows no services of this computer.
struct Bus {
    daemon: Child,
    address: String,
    _folder: tempfile::TempDir,
}

impl Bus {
    fn start() -> Bus {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        let text = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            folder.path().display()
        );
        std::fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(&config)
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon has to be installed");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Bus {
            daemon,
            address: address.trim().to_owned(),
            _folder: folder,
        }
    }

    fn builder(&self) -> Builder<'_> {
        Builder::address(self.address.as_str())
    }

    async fn service(&self) -> Service {
        Service::on(self.builder().build().await.unwrap())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[derive(Default, Clone)]
struct Shared(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    profile: Option<(String, String)>,
    refuses: Option<String>,
    /// Writes the profile and then reports a failure, as a service does that is stopped at the wrong moment.
    fails_late: bool,
    opened: Vec<(String, Vec<String>)>,
}

struct FakeProfile(Shared);

#[interface(name = "os.doma.Profile1")]
impl FakeProfile {
    fn setup(&self) -> Result<String, Error> {
        match &self.0.0.lock().unwrap().profile {
            Some((name, _)) if name == "Broken" => {
                Err(Error::InvalidProfile("doma.toml:7: …".into()))
            }
            Some(_) => Ok("{}".into()),
            None => Err(Error::NotFound("There is no profile yet.".into())),
        }
    }

    async fn create(
        &self,
        name: String,
        computer: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        {
            let mut state = self.0.0.lock().unwrap();
            if let Some(why) = &state.refuses {
                return Err(Error::Refused(why.clone()));
            }
            state.profile = Some((name, computer));
            if state.fails_late {
                return Err(Error::Failed("The commit failed.".into()));
            }
        }
        Self::changed(&emitter, vec![]).await.unwrap();
        Ok(())
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
}

struct FakeSession(Shared);

#[interface(name = "os.doma.Session1")]
impl FakeSession {
    fn open(&self, app: String, files: Vec<String>, _token: String) -> u32 {
        self.0.0.lock().unwrap().opened.push((app, files));
        1
    }
}

async fn serve(bus: &Bus, state: &Shared) -> Connection {
    bus.builder()
        .serve_at(PROFILE.path, FakeProfile(state.clone()))
        .serve_at(SESSION.path, FakeSession(state.clone()))
        .name(PROFILE.bus)
        .name(SESSION.bus)
        .build()
        .await
        .unwrap()
}

/// Does what the window does with [`Do`]. Returns whether it closed.
async fn follow(welcome: &mut Welcome, service: &Service, next: Vec<Do>) -> bool {
    let mut next = std::collections::VecDeque::from(next);
    while let Some(what) = next.pop_front() {
        match what {
            Do::Create { name, computer } => {
                let result = service.create(&name, &computer).await;
                next.extend(welcome.created(result));
            }
            Do::OpenProfile => {
                let result = service.open(OPEN_PROFILE.0, OPEN_PROFILE.1).await;
                welcome.opened(result);
            }
            Do::OpenFiles => service.open("explorer", &[]).await.unwrap(),
            Do::Close => return true,
        }
    }
    false
}

fn window() -> Welcome {
    let person = Person::new("ana", Some("Ana"));
    let computer = Some("desktop".into());
    Welcome::new(person, computer, "desktop".into(), Saved::default())
}

#[tokio::test]
async fn start_fresh_creates_a_profile_and_opens_files() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    let service = bus.service().await;
    assert!(!service.has_profile().await);
    let mut welcome = window();
    let next = welcome.start_fresh();
    assert!(follow(&mut welcome, &service, next).await);
    let state = state.0.lock().unwrap();
    let expected = ("My desktop".to_owned(), "desktop".to_owned());
    assert_eq!(state.profile, Some(expected));
    assert_eq!(state.opened, [("explorer".to_owned(), vec![])]);
}

#[tokio::test]
async fn a_refusal_comes_in_the_words_of_the_service() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    let service = bus.service().await;
    state.0.lock().unwrap().refuses = Some("The disk is full.".into());
    let mut welcome = window();
    let next = welcome.start_fresh();
    assert!(!follow(&mut welcome, &service, next).await);
    assert_eq!(welcome.trouble().as_deref(), Some("The disk is full."));
    state.0.lock().unwrap().refuses = None;
    let next = welcome.start_fresh();
    assert!(follow(&mut welcome, &service, next).await);
}

#[tokio::test]
async fn a_profile_that_is_there_after_all_counts() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    state.0.lock().unwrap().fails_late = true;
    let service = bus.service().await;
    assert_eq!(service.create("My desktop", "desktop").await, Ok(()));
}

#[tokio::test]
async fn a_profile_with_a_mistake_in_it_is_one() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    let service = bus.service().await;
    state.0.lock().unwrap().profile = Some(("Broken".into(), "desktop".into()));
    assert!(service.has_profile().await);
}

#[tokio::test]
async fn without_a_service_it_says_so() {
    let bus = Bus::start();
    let service = bus.service().await;
    assert_eq!(
        service.create("My desktop", "desktop").await,
        Err(Trouble::Unavailable)
    );
    assert_eq!(
        service.open("explorer", &[]).await,
        Err(Trouble::Unavailable)
    );
    assert!(!service.has_profile().await);
}

#[tokio::test]
async fn opening_a_profile_goes_to_the_window_for_it() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    let service = bus.service().await;
    let mut welcome = window();
    let next = welcome.open_profile();
    assert!(!follow(&mut welcome, &service, next).await);
    assert!(!welcome.is_busy());
    let opened = &state.0.lock().unwrap().opened;
    assert_eq!(opened[0].0, "about");
    assert_eq!(opened[0].1, ["doma:sources?open="]);
}

/// The service starts after the window, stops, and comes back with a profile that somebody else has made.
#[tokio::test]
async fn a_profile_from_elsewhere_is_noticed() {
    let (bus, state) = (Bus::start(), Shared::default());
    let service = Arc::new(bus.service().await);
    let watching = service.clone();
    let watch = tokio::spawn(async move { watching.until_there_is_a_profile().await });
    let services = serve(&bus, &state).await;
    let other = bus.service().await;
    assert!(!other.has_profile().await);
    assert!(!watch.is_finished());
    services.close().await.unwrap();
    state.0.lock().unwrap().profile = Some(("Studio".into(), "desktop".into()));
    let _services = serve(&bus, &state).await;
    tokio::time::timeout(SOON, watch)
        .await
        .expect("it notices")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_new_profile_is_noticed_while_the_service_runs() {
    let (bus, state) = (Bus::start(), Shared::default());
    let _services = serve(&bus, &state).await;
    let service = Arc::new(bus.service().await);
    let watching = service.clone();
    let watch = tokio::spawn(async move { watching.until_there_is_a_profile().await });
    let other = bus.service().await;
    other.create("Studio", "desktop").await.unwrap();
    tokio::time::timeout(SOON, watch)
        .await
        .expect("it notices")
        .unwrap()
        .unwrap();
}
