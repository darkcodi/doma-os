//! The part that talks to Doma's services, against fake ones on a private bus.

use doma_search::model::Input;
use doma_search::outside::{Application, Services};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use zbus::OwnedVariant;
use zbus::object_server::SignalEmitter;

/// A bus of its own, which ends with the test.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start() -> Bus {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        // No service folders: nothing of the owner's may ever start on it.
        let text = format!(
            r#"<busconfig><type>session</type><listen>unix:dir={}</listen><policy context="default">
            <allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            std::env::temp_dir().display()
        );
        std::fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon has to be installed");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Bus {
            daemon,
            address: address.trim().into(),
        }
    }

    fn builder(&self) -> zbus::connection::Builder<'_> {
        zbus::connection::Builder::address(self.address.as_str())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

struct Profile {
    keep: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    fn setup(&self) -> String {
        let keep = self.keep.lock().unwrap().clone();
        json!({
            "schema": 1, "name": "Animation studio", "build": "1.0",
            "keep": {"folders": keep}, "software": {"apps": ["firefox"]},
        })
        .to_string()
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
}

/// The app and its files.
type Opened = (String, Vec<String>);

#[derive(Clone, Default)]
struct Session {
    opened: Arc<Mutex<Vec<Opened>>>,
}

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn open(
        &self,
        app: String,
        files: Vec<String>,
        _token: String,
    ) -> Result<u32, doma_bus::Error> {
        if app == "gone" {
            let why = "\"gone\" isn't installed, so it can't be opened.";
            return Err(doma_bus::Error::NotFound(why.into()));
        }
        self.opened.lock().unwrap().push((app, files));
        Ok(1)
    }
}

type Shown = Arc<Mutex<Vec<(String, String)>>>;

struct Notifications(Shown);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedVariant>,
        _time: i32,
    ) -> u32 {
        self.0.lock().unwrap().push((title, text));
        1
    }
}

async fn next(heard: &mut UnboundedReceiver<Input>) -> Input {
    let heard = tokio::time::timeout(Duration::from_secs(20), heard.recv()).await;
    heard.expect("news in time").expect("someone who tells")
}

fn profile(keep: &[&str]) -> Input {
    // The folders of apps are kept without an entry.
    let keep = doma_profile::Keep {
        folders: keep.iter().map(|k| (*k).into()).collect(),
        files: Vec::new(),
        temporary: Vec::new(),
    };
    Input::Profile {
        keep: keep.all(),
        apps: vec!["firefox".into()],
        index: true,
    }
}

#[tokio::test]
async fn the_profile_is_followed() {
    let bus = Bus::start();
    let services = Services::on(&bus.builder().build().await.unwrap())
        .await
        .unwrap();
    let (tell, mut heard) = unbounded_channel();
    // Search is there before the profile service.
    let following = tokio::spawn(services.follow(move |input| tell.send(input).is_ok()));

    let keep = Arc::new(Mutex::new(vec!["~/Documents".to_string()]));
    let serve = || {
        bus.builder()
            .serve_at("/os/doma/Profile", Profile { keep: keep.clone() })
            .name("os.doma.Profile")
            .build()
    };
    let service = serve().await.unwrap();
    assert_eq!(next(&mut heard).await, profile(&["~/Documents"]));

    // A new wallpaper is no reason to read anything, a kept folder is.
    let interface = service
        .object_server()
        .interface::<_, Profile>("/os/doma/Profile")
        .await
        .unwrap();
    let emitter = interface.signal_emitter();
    let changed = |key: &str| vec![key.to_string()];
    Profile::changed(emitter, changed("appearance.wallpaper"))
        .await
        .unwrap();
    keep.lock().unwrap().push("~/Projects".into());
    Profile::changed(emitter, changed("keep.folders"))
        .await
        .unwrap();
    assert_eq!(
        next(&mut heard).await,
        profile(&["~/Documents", "~/Projects"])
    );

    // The service goes and comes back.
    service.close().await.unwrap();
    keep.lock().unwrap().clear();
    let _service = serve().await.unwrap();
    assert_eq!(next(&mut heard).await, profile(&[]));

    drop(heard);
    following.abort();
}

#[tokio::test]
async fn opening_works_or_says_why() {
    let bus = Bus::start();
    let services = Services::on(&bus.builder().build().await.unwrap())
        .await
        .unwrap();
    let open = |app: &str, files: &[&str]| {
        let files: Vec<String> = files.iter().map(|f| (*f).into()).collect();
        let (services, app) = (services.clone(), app.to_string());
        async move { services.open(&app, &files, "token", "It".into()).await }
    };
    // Nobody is there to open anything.
    let Some(Input::Failed { why, .. }) = open("explorer", &[]).await else {
        panic!("it can't have worked");
    };
    assert_eq!(
        why,
        "The part of Doma that starts apps doesn't answer. Try again in a moment."
    );

    let session = Session::default();
    let shown = Shown::default();
    let _service = bus
        .builder()
        .serve_at("/os/doma/Session", session.clone())
        .serve_at(
            "/org/freedesktop/Notifications",
            Notifications(shown.clone()),
        )
        .name("os.doma.Session")
        .name("org.freedesktop.Notifications")
        .build()
        .await
        .unwrap();
    assert_eq!(open("explorer", &["~/Projects"]).await, None);
    let opened = ("explorer".to_string(), vec!["~/Projects".to_string()]);
    assert_eq!(*session.opened.lock().unwrap(), [opened]);
    let failed = Input::Failed {
        name: "It".into(),
        why: "\"gone\" isn't installed, so it can't be opened.".into(),
    };
    assert_eq!(open("gone", &[]).await, Some(failed));

    services.notify("It didn't open", "It isn't there.").await;
    let told = ("It didn't open".to_string(), "It isn't there.".to_string());
    assert_eq!(*shown.lock().unwrap(), [told]);
}

#[tokio::test]
async fn others_can_open_it() {
    let bus = Bus::start();
    let services = Services::on(&bus.builder().build().await.unwrap())
        .await
        .unwrap();
    let (tap, mut taps) = unbounded_channel();
    let application = Application::new(move |input| tap.send(input).unwrap());
    services.serve(application).await.unwrap();

    let other = bus.builder().build().await.unwrap();
    let about: HashMap<&str, zbus::Variant> = HashMap::new();
    let (name, interface) = ("os.doma.App.search", "org.freedesktop.Application");
    other
        .call_method(
            Some(name),
            "/os/doma/App/search",
            Some(interface),
            "Activate",
            &(about,),
        )
        .await
        .unwrap();
    assert_eq!(taps.recv().await, Some(Input::Toggle));

    // The main menu passes on what was typed there.
    for (addresses, typed, display) in [
        (vec!["doma:search/a%20%C3%A9"], "a é", None),
        (vec!["doma:search/100%"], "100%", None),
        (
            vec!["doma:search/f", "doma:search-on/eDP-1"],
            "f",
            Some("eDP-1"),
        ),
        (vec!["doma:search-on/Dell%201"], "", Some("Dell 1")),
    ] {
        let about: HashMap<&str, zbus::Variant> = HashMap::new();
        other
            .call_method(
                Some(name),
                "/os/doma/App/search",
                Some(interface),
                "Open",
                &(addresses, about),
            )
            .await
            .unwrap();
        assert_eq!(
            taps.recv().await,
            Some(Input::Begin {
                typed: typed.into(),
                display: display.map(str::to_owned)
            })
        );
    }
}
