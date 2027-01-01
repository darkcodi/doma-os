//! The taskbar without its window: the model and everything around it, against services that are late, refuse or vanish.

mod common;

use common::{Bus, soon};
use doma_bus::types::{
    BatteryLevel, BatteryWarning, Job, JobState, Missed, PowerNow, Status, Uncommitted,
};
use doma_platform::Error;
use doma_platform::backlight::FakeBacklight;
use doma_platform::bluetooth::FakeBluetooth;
use doma_platform::network::{FakeNetwork, Security};
use doma_platform::power::{FakePower, PowerControl, SessionPower};
use doma_platform::region::FakeRegion;
use doma_platform::sound::FakeSound;
use doma_platform::tailscale::FakeTailscale;
use doma_profile::{Activation, Difference, PowerAction, PowerMode};
use doma_taskbar::engine::{self, System};
use doma_taskbar::installed::Places;
use doma_taskbar::model::changes::Changes;
use doma_taskbar::model::menu::Menu;
use doma_taskbar::model::tray::{Night, Place, Wish};
use doma_taskbar::model::{Act, How, News, Order, Sent, Taskbar};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use zbus::Connection;
use zbus::object_server::SignalEmitter;

/// The taskbar as it runs, with a test in place of the window.
struct Running {
    bar: Taskbar,
    news: mpsc::UnboundedReceiver<News>,
    orders: mpsc::UnboundedSender<Sent>,
    network: Arc<FakeNetwork>,
}

impl Running {
    async fn start(bus: Option<&Bus>) -> Running {
        Running::start_with(bus, engine::PATIENCE).await
    }

    async fn start_with(bus: Option<&Bus>, patience: Duration) -> Running {
        Running::start_in(bus, patience, Places::from_environment(|_| None)).await
    }

    async fn start_in(bus: Option<&Bus>, patience: Duration, places: Places) -> Running {
        let network = Arc::new(FakeNetwork::new());
        let power_control: Option<Arc<dyn PowerControl>> = match bus {
            Some(bus) => {
                let bus = bus.connect().await;
                Some(Arc::new(SessionPower::start(&bus).await.unwrap()))
            }
            None => None,
        };
        let (tell, news) = mpsc::unbounded_channel();
        let (orders, sent) = mpsc::unbounded_channel();
        let now: jiff::ZonedDateTime = "2026-12-24T14:05:00[UTC]".parse().unwrap();
        let setup = engine::Setup {
            session_bus: match bus {
                Some(bus) => Some(bus.connect().await),
                None => None,
            },
            system: Box::pin(std::future::ready(Some(System {
                network: network.clone(),
                bluetooth: Arc::new(FakeBluetooth::new()),
                sound: Arc::new(FakeSound::new()),
                power: Arc::new(FakePower::laptop()),
                power_control,
                region: Arc::new(FakeRegion::new()),
                light: Arc::new(FakeBacklight::new()),
                keyboard_light: Arc::new(doma_platform::keyboard_light::FakeKeyboardLight::new()),
                tailscale: Arc::new(FakeTailscale::absent()),
            }))),
            places,
            items: vec![],
            clock: Some(now.clone()),
            patience,
        };
        tokio::spawn(engine::run(
            setup,
            sent,
            Arc::new(move |news| drop(tell.send(news))),
        ));
        Running {
            bar: Taskbar::new(now),
            news,
            orders,
            network,
        }
    }

    fn act(&mut self, act: Act) {
        for sent in self.bar.act(act) {
            self.orders.send(sent).unwrap();
        }
    }

    /// Lets time pass until the taskbar shows this.
    #[track_caller]
    fn until(&mut self, like: impl Fn(&Taskbar) -> bool) -> impl Future<Output = ()> {
        soon(async move {
            while !like(&self.bar) {
                let news = self.news.recv().await.expect("the engine has ended");
                for sent in self.bar.hear(news) {
                    self.orders.send(sent).unwrap();
                }
            }
        })
    }
}

#[derive(Clone, Default)]
struct Profile {
    status: Arc<Mutex<Status>>,
    night: Arc<Mutex<bool>>,
    bell: Arc<Mutex<Place>>,
    /// Every call, as it came.
    calls: Arc<Mutex<Vec<String>>>,
    at_risk: Arc<Mutex<Vec<String>>>,
    /// While this is there, `at_risk` waits for it.
    late: Arc<Mutex<Option<Arc<Notify>>>>,
    /// And while this is there, so does `status`.
    late_status: Arc<Mutex<Option<Arc<Notify>>>>,
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    async fn status(&self) -> String {
        let late = self.late_status.lock().unwrap().clone();
        if let Some(late) = late {
            late.notified().await;
        }
        serde_json::to_string(&*self.status.lock().unwrap()).unwrap()
    }
    fn setup(&self) -> String {
        let on = *self.night.lock().unwrap();
        let bell = *self.bell.lock().unwrap();
        serde_json::json!({
            "schema": 1, "name": "x", "build": "1.0", "night-light": { "on": on },
            "tray-icons": { "taskbar.missed": bell }
        })
        .to_string()
    }
    fn apply(&self, changes: String) -> Result<String, doma_bus::Error> {
        self.calls.lock().unwrap().push(changes);
        Err(doma_bus::Error::InvalidProfile(
            "doma.toml:7: this is no color.".into(),
        ))
    }
    async fn at_risk(&self) -> Vec<String> {
        let late = self.late.lock().unwrap().clone();
        if let Some(late) = late {
            late.notified().await;
        }
        self.at_risk.lock().unwrap().clone()
    }
    #[zbus(signal)]
    async fn status_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn job_changed(emitter: &SignalEmitter<'_>, job: String) -> zbus::Result<()>;
}

impl Profile {
    async fn serve(&self, bus: &Bus) -> Connection {
        let connection = bus.connect().await;
        connection
            .object_server()
            .at("/os/doma/Profile", self.clone())
            .await
            .unwrap();
        connection.request_name("os.doma.Profile").await.unwrap();
        connection
    }
}

fn emitter(connection: &Connection) -> SignalEmitter<'_> {
    SignalEmitter::new(connection, "/os/doma/Profile").unwrap()
}

#[derive(Clone, Default)]
struct Session {
    calls: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn open(
        &self,
        app: String,
        files: Vec<String>,
        _token: String,
    ) -> Result<u32, doma_bus::Error> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("open {app} {files:?}"));
        match app.as_str() {
            "blender" => Err(doma_bus::Error::NotFound(
                "\"blender\" isn't installed, so it can't be opened.".into(),
            )),
            _ => Ok(1),
        }
    }
    fn leave(&self, how: String) -> Result<(), doma_bus::Error> {
        self.calls.lock().unwrap().push(format!("leave {how}"));
        match how.ends_with("-anyway") {
            true => Ok(()),
            false => Err(doma_bus::Error::Busy(
                "Blender asks to wait: rendering.".into(),
            )),
        }
    }
}

impl Session {
    async fn serve(&self, bus: &Bus) -> Connection {
        let connection = bus.connect().await;
        connection
            .object_server()
            .at("/os/doma/Session", self.clone())
            .await
            .unwrap();
        connection.request_name("os.doma.Session").await.unwrap();
        connection
    }
}

/// Doma's notifications, as far as the taskbar needs them.
#[derive(Clone, Default)]
struct Notices {
    told: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notices {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        _replaces: u32,
        icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        _hints: std::collections::HashMap<String, zbus::OwnedVariant>,
        _ms: i32,
    ) -> u32 {
        let mut told = self.told.lock().unwrap();
        match app.as_str() {
            "Doma" => told.push(format!("{title}: {text}")),
            app => told.push(format!("{app} {icon} {title}: {text}")),
        }
        1
    }

    fn close_notification(&self, id: u32) {
        self.told.lock().unwrap().push(format!("closed {id}"));
    }
}

struct List;

#[zbus::interface(name = "os.doma.Notifications1")]
impl List {
    fn missed(&self) -> String {
        let one = Missed {
            id: 3,
            title: "Mail from Ben".into(),
            new: true,
            ..Missed::default()
        };
        serde_json::to_string(&[one]).unwrap()
    }
}

impl Notices {
    async fn serve(&self, bus: &Bus) -> Connection {
        let connection = bus.connect().await;
        let objects = connection.object_server();
        objects
            .at("/org/freedesktop/Notifications", self.clone())
            .await
            .unwrap();
        objects.at("/os/doma/Notifications", List).await.unwrap();
        connection
            .request_name("org.freedesktop.Notifications")
            .await
            .unwrap();
        connection
    }

    async fn wait(&self) -> String {
        soon(async {
            loop {
                if let Some(text) = self.told.lock().unwrap().pop() {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }
}

fn count(bar: &Taskbar) -> Option<usize> {
    match bar.changes() {
        Changes::Here { count, .. } => Some(count),
        _ => None,
    }
}

fn change(id: &str) -> Uncommitted {
    Uncommitted {
        id: id.into(),
        difference: Difference {
            key: id.into(),
            text: id.into(),
            activation: Activation::Live,
            sensitive: false,
            computers: vec![],
        },
        files: vec![],
        when: None,
    }
}

#[tokio::test]
async fn without_any_service_there_is_still_a_clock() {
    let mut running = Running::start(None).await;
    running.until(|bar| bar.signs().len() > 1).await;
    assert_eq!(running.bar.changes(), Changes::Loading);
    running.act(Act::Open("explorer".into()));
    // Nobody is there to open it, or to be told. Both are answered all the same.
    let mut answers = 0;
    soon(async {
        while answers < 2 {
            if let Some(news @ News::Answer(..)) = running.news.recv().await {
                answers += 1;
                for sent in running.bar.hear(news) {
                    running.orders.send(sent).unwrap();
                }
            }
        }
    })
    .await;
}

#[tokio::test]
async fn the_tray_follows_the_profile_at_start_and_after_a_change() {
    let bus = Bus::start();
    let profile = Profile::default();
    *profile.bell.lock().unwrap() = Place::Hidden;
    let connection = profile.serve(&bus).await;
    let mut running = Running::start(Some(&bus)).await;
    let bell = |bar: &Taskbar| {
        let sign = bar
            .signs()
            .into_iter()
            .find(|sign| sign.id == "taskbar.missed")
            .unwrap();
        bar.sign_place(&sign)
    };
    running.until(|bar| bell(bar) == Place::Hidden).await;
    for (key, place) in [
        ("tray-icons.taskbar.missed", Place::Arrow),
        ("tray-icons", Place::Tray),
    ] {
        *profile.bell.lock().unwrap() = place;
        Profile::changed(&emitter(&connection), vec![key.into()])
            .await
            .unwrap();
        running.until(|bar| bell(bar) == place).await;
    }
}

#[tokio::test]
async fn the_profile_service_comes_changes_goes_and_comes_back() {
    let bus = Bus::start();
    let mut running = Running::start(Some(&bus)).await;
    let profile = Profile::default();
    profile.status.lock().unwrap().uncommitted = vec![change("a")];
    let connection = profile.serve(&bus).await;
    running.until(|bar| count(bar) == Some(1)).await;
    running
        .until(|bar| bar.system().night == Some(Night::Off))
        .await;

    profile.status.lock().unwrap().uncommitted.push(change("b"));
    Profile::status_changed(&emitter(&connection))
        .await
        .unwrap();
    running.until(|bar| count(bar) == Some(2)).await;
    *profile.night.lock().unwrap() = true;
    Profile::changed(&emitter(&connection), vec!["night-light.on".into()])
        .await
        .unwrap();
    running
        .until(|bar| bar.system().night == Some(Night::Warm))
        .await;

    let job = Job {
        id: "job-1".into(),
        kind: "build".into(),
        about: None,
        state: JobState::Running,
        text: "Building Blender".into(),
        percent: Some(40),
        error: None,
        code: None,
        result: None,
    };
    let job = serde_json::to_string(&job).unwrap();
    Profile::job_changed(&emitter(&connection), "nonsense".into())
        .await
        .unwrap();
    Profile::job_changed(&emitter(&connection), job)
        .await
        .unwrap();
    running
        .until(|bar| matches!(bar.changes(), Changes::Here { line: Some(line), .. } if line.percent == Some(40)))
        .await;

    drop(connection);
    running
        .until(|bar| bar.changes() == Changes::Unavailable)
        .await;
    let _again = profile.serve(&bus).await;
    running.until(|bar| count(bar) == Some(2)).await;
}

/// Undo moves the link to a set that is still on the disk, and no job says so.
#[tokio::test]
async fn another_set_of_apps_is_found_without_a_job() {
    let folder = tempfile::tempdir().unwrap();
    let link = folder.path().join("profile");
    let relink = |set: &str| {
        let new = folder.path().join("new");
        std::os::unix::fs::symlink(set, &new).unwrap();
        std::fs::rename(&new, &link).unwrap();
    };
    for set in ["empty", "firefox"] {
        std::fs::create_dir_all(folder.path().join(set).join("share/applications")).unwrap();
    }
    std::fs::write(
        folder
            .path()
            .join("firefox/share/applications/firefox.desktop"),
        "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\n",
    )
    .unwrap();
    relink("empty");
    let places = Places::from_environment(|name| {
        (name == "XDG_DATA_DIRS").then(|| link.join("share").into_os_string())
    });
    let bus = Bus::start();
    let connection = Profile::default().serve(&bus).await;
    let mut running = Running::start_in(Some(&bus), engine::PATIENCE, places).await;
    let has_firefox = |bar: &Taskbar| bar.quick().iter().any(|app| app.id == "firefox");
    running.until(|bar| count(bar) == Some(0)).await;
    assert!(!has_firefox(&running.bar));
    for (set, is_there) in [("firefox", true), ("empty", false)] {
        relink(set);
        Profile::status_changed(&emitter(&connection))
            .await
            .unwrap();
        running.until(|bar| has_firefox(bar) == is_there).await;
    }
}

#[tokio::test]
async fn a_late_answer_of_the_profile_service_still_counts() {
    let bus = Bus::start();
    let profile = Profile::default();
    profile.status.lock().unwrap().uncommitted = vec![change("a")];
    *profile.night.lock().unwrap() = true;
    let late = Arc::new(Notify::new());
    *profile.late_status.lock().unwrap() = Some(late.clone());
    let _connection = profile.serve(&bus).await;
    let mut running = Running::start_with(Some(&bus), Duration::from_millis(50)).await;
    running
        .until(|bar| bar.changes() == Changes::Unavailable)
        .await;
    // It says nothing else, and nobody clicks anything.
    late.notify_one();
    running.until(|bar| count(bar) == Some(1)).await;
    running
        .until(|bar| bar.system().night == Some(Night::Warm))
        .await;
}

#[tokio::test]
async fn a_shortcut_can_call_the_taskbar() {
    let bus = Bus::start();
    let mut running = Running::start(Some(&bus)).await;
    let other = bus.connect().await;
    let about: std::collections::HashMap<&str, zbus::Variant<'_>> = Default::default();
    // It isn't there from the first moment.
    soon(async {
        while other
            .call_method(
                Some("os.doma.App.taskbar"),
                "/os/doma/App/taskbar",
                Some("org.freedesktop.Application"),
                "Activate",
                &(&about,),
            )
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    running.until(Taskbar::is_by_key).await;
}

#[tokio::test]
async fn a_refusal_shows_what_is_true_and_says_why() {
    let bus = Bus::start();
    let (session, notices, profile) = (Session::default(), Notices::default(), Profile::default());
    let _connections = (
        session.serve(&bus).await,
        notices.serve(&bus).await,
        profile.serve(&bus).await,
    );
    let mut running = Running::start(Some(&bus)).await;
    running
        .until(|bar| bar.system().night == Some(Night::Off))
        .await;

    running.act(Act::Wish(Wish::Night(Night::Warm)));
    assert_eq!(running.bar.system().night, Some(Night::Warm));
    running
        .until(|bar| bar.system().night == Some(Night::Off))
        .await;
    assert_eq!(
        notices.wait().await,
        "Night light didn't change: doma.toml:7: this is no color."
    );
    assert!(profile.calls.lock().unwrap()[0].contains("night-light.warmth"));

    running.act(Act::Settings("wifi".into()));
    running.act(Act::Open("blender".into()));
    // The answers arrive with the news.
    let told = {
        let (wait, news) = (notices.wait(), running.until(|_| false));
        tokio::select! { told = wait => told, () = news => unreachable!() }
    };
    assert_eq!(
        told,
        "Blender didn't open: \"blender\" isn't installed, so it can't be opened."
    );
    assert!(
        session
            .calls
            .lock()
            .unwrap()
            .contains(&r#"open settings ["doma:settings/wifi"]"#.to_owned())
    );
    running.until(|bar| bar.has_missed()).await;
    assert_eq!(running.bar.menu(&Menu::Missed)[0].text, "Mail from Ben");
}

struct Watching(Arc<Mutex<Vec<String>>>);

#[zbus::interface(name = "os.doma.Sharing1")]
impl Watching {
    fn list(&self) -> String {
        r#"[{"id":"/call","app":"Firefox","sees":["Notes"]}]"#.into()
    }

    fn stop(&self, id: String) {
        self.0.lock().unwrap().push(id);
    }
}

#[tokio::test]
async fn who_watches_is_shown_while_the_name_is_there() {
    let bus = Bus::start();
    let (portal, stopped) = (bus.connect().await, Arc::new(Mutex::new(Vec::new())));
    let objects = portal.object_server();
    objects
        .at("/os/doma/Sharing", Watching(stopped.clone()))
        .await
        .unwrap();
    // Before the taskbar is there, and once more afterwards.
    portal.request_name("os.doma.Sharing").await.unwrap();
    let mut running = Running::start(Some(&bus)).await;
    for _ in 0..2 {
        running.until(|bar| bar.sharing().is_some()).await;
        portal.release_name("os.doma.Sharing").await.unwrap();
        running.until(|bar| bar.sharing().is_none()).await;
        portal.request_name("os.doma.Sharing").await.unwrap();
    }
    running.until(|bar| bar.sharing().is_some()).await;
    running.act(Act::StopSharing("/call".into()));
    let mut heard = running;
    heard.until(|_| !stopped.lock().unwrap().is_empty()).await;
    assert_eq!(*stopped.lock().unwrap(), ["/call"]);
}

#[tokio::test]
async fn a_restart_waits_for_nobody_and_loses_nothing_unasked() {
    let bus = Bus::start();
    let (session, profile) = (Session::default(), Profile::default());
    let _connections = (session.serve(&bus).await, profile.serve(&bus).await);
    let mut running = Running::start(Some(&bus)).await;
    let late = Arc::new(Notify::new());
    *profile.late.lock().unwrap() = Some(late.clone());
    *profile.at_risk.lock().unwrap() = vec!["~/Scratch".into()];
    running.until(|bar| count(bar) == Some(0)).await;

    running.act(Act::AskToLeave);
    running.act(Act::LeaveBy(How::Restart));
    let risk = |bar: &Taskbar| bar.leaving().and_then(|leaving| leaving.risk.words());
    let says =
        |bar: &Taskbar, what: &str| risk(bar).is_some_and(|(says, _)| says.starts_with(what));
    assert!(says(&running.bar, "Looking for"));
    late.notify_one();
    running.until(|bar| says(bar, "These will be gone")).await;
    assert!(risk(&running.bar).unwrap().1.starts_with("Scratch\n"));
    running.act(Act::Leave);
    let text = |bar: &Taskbar| bar.question().map(|q| q.text).unwrap_or_default();
    running
        .until(|bar| text(bar).starts_with("Blender asks to wait"))
        .await;
    running.act(Act::LeaveAnyway(How::Restart));
    soon(async {
        while session.calls.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!(
        *session.calls.lock().unwrap(),
        ["leave restart", "leave restart-anyway"]
    );

    // Nobody ever answers this time.
    running.act(Act::AskToLeave);
    running.until(|bar| says(bar, "Doma can't say")).await;
}

/// What the sign for the network says.
fn wifi(bar: &Taskbar) -> String {
    let sign = bar.signs().into_iter().find(|sign| sign.id == "tray.wifi");
    sign.map(|sign| sign.value).unwrap_or_default()
}

#[tokio::test]
async fn networks_come_from_the_adapter_and_a_wrong_password_is_told() {
    let bus = Bus::start();
    let notices = Notices::default();
    let _connection = notices.serve(&bus).await;
    let mut running = Running::start(Some(&bus)).await;
    running
        .network
        .router("Harbor Cafe", Security::Open, None, 2);
    let has = |bar: &Taskbar| {
        bar.menu(&Menu::Wifi)
            .iter()
            .any(|entry| entry.id == "tray.wifi.network.Harbor Cafe")
    };
    running.until(has).await;
    running
        .network
        .script()
        .fail(Error::Failed("The network is too far away.".into()));
    for sent in running
        .bar
        .choose(&Menu::Wifi, "tray.wifi.network.Harbor Cafe")
    {
        assert!(matches!(sent.order, Order::System(Wish::Join(_))));
        running.orders.send(sent).unwrap();
    }
    assert_eq!(wifi(&running.bar), "Connecting to Harbor Cafe");
    running.until(|bar| wifi(bar) == "Not connected").await;
    assert_eq!(
        notices.wait().await,
        "No connection to Harbor Cafe: The network is too far away."
    );

    for sent in running
        .bar
        .choose(&Menu::Wifi, "tray.wifi.network.Harbor Cafe")
    {
        running.orders.send(sent).unwrap();
    }
    running.until(|bar| wifi(bar) == "Harbor Cafe").await;
}

/// The session manager, as far as power goes.
#[derive(Clone, Default)]
struct Manager {
    now: Arc<Mutex<PowerNow>>,
    calls: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "os.doma.Session1")]
impl Manager {
    fn power(&self) -> String {
        serde_json::to_string(&*self.now.lock().unwrap()).unwrap()
    }

    async fn choose_power_mode(
        &self,
        mode: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let mode = PowerMode::ALL.into_iter().find(|one| one.name() == mode);
        self.now.lock().unwrap().mode = mode;
        Manager::power_changed(&emitter).await.unwrap();
    }

    async fn stay_on(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.now.lock().unwrap().warning = None;
        Manager::power_changed(&emitter).await.unwrap();
    }

    fn leave(&self, how: String) {
        self.calls.lock().unwrap().push(how);
    }

    #[zbus(signal)]
    async fn power_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[tokio::test]
async fn what_the_session_manager_says_about_power_is_shown_and_answered() {
    let bus = Bus::start();
    let notices = Notices::default();
    let _notices = notices.serve(&bus).await;
    let manager = Manager::default();
    let warning = |level, then| {
        Some(BatteryWarning {
            ups: false,
            level,
            then,
            seconds: None,
            answered: false,
            percent: None,
        })
    };
    *manager.now.lock().unwrap() = PowerNow {
        modes: PowerMode::ALL.into(),
        warning: warning(BatteryLevel::Low, PowerAction::Nothing),
        ..PowerNow::default()
    };
    let connection = bus.connect().await;
    let objects = connection.object_server();
    objects
        .at("/os/doma/Session", manager.clone())
        .await
        .unwrap();
    connection.request_name("os.doma.Session").await.unwrap();

    let mut running = Running::start(Some(&bus)).await;
    let saves = Some(PowerMode::PowerSaver);
    let saving = |bar: &Taskbar| bar.system().power.mode == saves;
    running.until(|bar| bar.warned() == Some(1)).await;
    assert_eq!(
        notices.wait().await,
        "Battery battery-empty The battery is low: 62%: About 3:10 hours are left. Plug this computer in soon."
    );
    running.act(Act::Wish(Wish::Mode(PowerMode::PowerSaver)));
    assert!(saving(&running.bar), "at once");
    let on = manager.now.clone();
    running
        .until(|bar| saving(bar) && on.lock().unwrap().mode == saves)
        .await;

    // Now it is urgent, so the balloon goes and the message comes.
    manager.now.lock().unwrap().warning = warning(BatteryLevel::NearlyEmpty, PowerAction::Nothing);
    let emitter = SignalEmitter::new(&connection, "/os/doma/Session").unwrap();
    Manager::power_changed(&emitter).await.unwrap();
    running.until(|bar| bar.message().is_some()).await;
    assert_eq!(notices.wait().await, "closed 1");
    running.act(Act::Sleep);
    running.until(|bar| !bar.falls_asleep()).await;
    assert_eq!(*manager.calls.lock().unwrap(), ["sleep"]);
    running.act(Act::Wish(Wish::StayOn));
    running
        .until(|bar| bar.message().is_none() && bar.warned().is_none())
        .await;
}
