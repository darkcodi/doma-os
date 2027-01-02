//! The portal on a bus of its own, with Doma's compositor in memory and a PipeWire of its own. The owner is played by the
//! test, and in the last tests with the pointer and the keyboard, in the real windows.

#[path = "../../../compositor/tests/common/app.rs"]
#[allow(dead_code)]
mod app;

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io::{BufRead, BufReader},
    os::fd::AsFd,
    path::{Path, PathBuf},
    pin::Pin,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use app::App;
use doma_compositor::{
    options::{Listen, Mode, Options, parse_display},
    run::{Compositor, Remote},
    state::State,
};
use doma_portal::{
    cast::Places,
    dialogs::{
        Answer, Pattern, Purpose, Request,
        ids::{access, chooser, share},
    },
    screen::Screen,
    service::{FRONTEND, NAME, Owner, PATH, Portal, Reply, screenshot::for_the_owner},
};
use doma_screens::{
    Client,
    protocol::{Action, Button, Target, Until},
};
use futures_util::StreamExt;
use tokio::sync::Notify;
use zbus::{Connection, ObjectPath, OwnedVariant, Variant};

/// Nothing here takes this long, except on a computer that is busy with something else.
pub const PATIENCE: Duration = Duration::from_secs(30);

const RED: [u8; 4] = [200, 30, 30, 255];
const GREEN: [u8; 4] = [30, 160, 60, 255];

/// Waits until a descriptor has something to read. Returns false once the time is up.
pub fn readable(descriptor: impl AsFd, until: Instant) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let timeout = Timespec::try_from(left).unwrap();
        let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("can't wait: {error}"),
        }
    }
}

async fn in_time<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, work)
        .await
        .expect("it takes too long")
}

/// Answers for the owner, in this order, and remembers the questions. Without an answer it stays open.
#[derive(Clone, Default)]
struct Script {
    answers: Arc<Mutex<VecDeque<Result<Answer, String>>>>,
    asked: Arc<Mutex<Vec<Request>>>,
    /// Somebody was asked.
    came: Arc<Notify>,
    /// A question was taken back.
    dropped: Arc<Notify>,
}

impl Script {
    fn says(&self, answer: Answer) {
        self.answers.lock().unwrap().push_back(Ok(answer));
    }

    fn questions(&self) -> Vec<Request> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

struct TakenBack(Arc<Notify>);

impl Drop for TakenBack {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

impl Owner for Script {
    fn ask<'a>(
        &'a self,
        request: &'a Request,
    ) -> Pin<Box<dyn Future<Output = Result<Answer, String>> + Send + 'a>> {
        self.asked.lock().unwrap().push(request.clone());
        self.came.notify_one();
        let answer = self.answers.lock().unwrap().pop_front();
        Box::pin(async move {
            match answer {
                Some(answer) => answer,
                None => {
                    let _open = TakenBack(self.dropped.clone());
                    std::future::pending().await
                }
            }
        })
    }
}

/// Everything a session has, in a temporary folder.
struct Desk {
    folder: tempfile::TempDir,
    desktop: Remote,
    thread: Option<std::thread::JoinHandle<()>>,
    children: Vec<Child>,
    address: String,
    owner: Script,
    portal: Portal,
    _served: Connection,
    /// Plays xdg-desktop-portal.
    frontend: Connection,
}

impl Drop for Desk {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = self.desktop.send(State::stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn connect(address: &str) -> Connection {
    zbus::connection::Builder::address(address)
        .build()
        .await
        .unwrap()
}

fn compositor(folder: &Path, displays: &[&str]) -> (Remote, std::thread::JoinHandle<()>) {
    let options = Options {
        mode: Mode::Headless,
        displays: displays
            .iter()
            .map(|text| parse_display(text).unwrap())
            .collect(),
        wayland: Listen::At(folder.join("wayland-app")),
        shell: Listen::At(folder.join("doma/wayland-shell")),
        desktop: Listen::At(folder.join("doma/desktop.sock")),
        screen: Listen::At(folder.join("doma/screen.sock")),
        ..Options::default()
    };
    std::fs::create_dir_all(folder.join("doma")).unwrap();
    let (ready, started) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let compositor = Compositor::new(options).expect("the compositor starts");
        ready.send(compositor.remote().unwrap()).unwrap();
        compositor.run().unwrap();
    });
    (started.recv_timeout(PATIENCE).unwrap(), thread)
}

impl Desk {
    async fn new(displays: &[&str]) -> Desk {
        let desk = Desk::without_frontend(displays).await;
        desk.frontend.request_name(FRONTEND).await.unwrap();
        desk
    }

    /// Every process belongs to the same app in a room.
    async fn in_rooms(displays: &[&str]) -> Desk {
        let rooms = Arc::new(|_| Some("org.example.Room".to_owned()));
        let desk = Desk::made(displays, |portal| portal.with_rooms(rooms)).await;
        desk.frontend.request_name(FRONTEND).await.unwrap();
        desk
    }

    async fn without_frontend(displays: &[&str]) -> Desk {
        Desk::made(displays, |portal| portal).await
    }

    async fn made(displays: &[&str], change: impl FnOnce(Portal) -> Portal) -> Desk {
        let folder = tempfile::tempdir().unwrap();
        let (desktop, thread) = compositor(folder.path(), displays);
        // Without a folder for services. With the usual ones, the bus would start the document portal and others for the
        // person who sits at this computer.
        let config = folder.path().join("bus.conf");
        let text = format!(
            "<busconfig><type>session</type><listen>unix:path={}/bus</listen><policy context=\"default\">\
             <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
             <allow own=\"*\"/></policy></busconfig>",
            folder.path().display()
        );
        std::fs::write(&config, text).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .env_clear()
            .env("HOME", folder.path())
            .env("XDG_RUNTIME_DIR", folder.path())
            .args(["--nofork", "--print-address=1"])
            .arg(format!("--config-file={}", config.display()))
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon has to be installed");
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        let owner = Script::default();
        let places = Places {
            desktop: Some(folder.path().join("doma/wayland-shell")),
            pipewire: Some(folder.path().join("pipewire-0")),
            pictures: Some(folder.path().join("pictures")),
        };
        let portal = change(Portal::new(owner.clone(), places));
        let served = connect(&address).await;
        portal.serve(&served).await.unwrap();
        Desk {
            desktop,
            thread: Some(thread),
            children: vec![bus],
            owner,
            portal,
            _served: served,
            frontend: connect(&address).await,
            address,
            folder,
        }
    }

    fn app(&self) -> App {
        App::connect(&self.folder.path().join("wayland-app"))
    }

    fn put(&self, title: &str, x: i32, y: i32) {
        let title = title.to_owned();
        self.desktop
            .call(move |state| {
                let wm = &mut state.windows.wm;
                let id = wm.windows().find(|info| *info.title == *title).unwrap().id;
                wm.move_to(id, doma_compositor::wm::Point::new(x, y));
                state.windows_changed();
            })
            .unwrap();
    }

    async fn call<B>(&self, interface: &str, method: &str, body: &B) -> zbus::Result<Reply>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let interface = format!("org.freedesktop.impl.portal.{interface}");
        let reply =
            self.frontend
                .call_method(Some(NAME), PATH, Some(interface.as_str()), method, body);
        in_time(reply).await?.body().deserialize()
    }
}

type Given<'a> = HashMap<&'a str, Variant<'a>>;

fn path(name: &str) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("/org/freedesktop/portal/desktop/{name}")).unwrap()
}

fn read<T: TryFrom<OwnedVariant>>(reply: &Reply, key: &str) -> T {
    let value = reply.1.get(key).unwrap_or_else(|| panic!("no {key}"));
    T::try_from(value.try_clone().unwrap())
        .unwrap_or_else(|_| panic!("{key} is of another kind: {value:?}"))
}

/// A profile whose pointers have another size each time somebody asks.
struct Profile(Mutex<Vec<&'static str>>);

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    fn setup(&self) -> String {
        let size = self.0.lock().unwrap().pop().unwrap_or("normal");
        format!(r#"{{"mouse": {{"pointer-size": "{size}"}}}}"#)
    }
}

#[tokio::test]
async fn apps_hear_how_large_the_pointers_are_now() {
    let desk = Desk::new(&["300x200"]).await;
    let settings = "org.freedesktop.impl.portal.Settings";
    let read = async || {
        let asks = ("org.gnome.desktop.interface", "cursor-size");
        let read = desk
            .frontend
            .call_method(Some(NAME), PATH, Some(settings), "Read", &asks);
        let size: OwnedVariant = in_time(read).await.unwrap().body().deserialize().unwrap();
        i32::try_from(size).unwrap()
    };
    assert_eq!(read().await, 24, "without a profile");

    let profile = connect(&desk.address).await;
    let sizes = Profile(Mutex::new(vec!["very-large", "large"]));
    let server = profile.object_server();
    server.at(doma_bus::PROFILE.path, sizes).await.unwrap();
    profile.request_name(doma_bus::PROFILE.bus).await.unwrap();
    assert_eq!(read().await, 48);

    let proxy = zbus::Proxy::new(&desk.frontend, NAME, PATH, settings)
        .await
        .unwrap();
    let mut changes = proxy.receive_signal("SettingChanged").await.unwrap();
    let pointers = doma_bus::PointersProxy::new(&profile).await.unwrap();
    in_time(pointers.look_again()).await.unwrap();
    let change = in_time(changes.next()).await.unwrap();
    let (space, key, size): (String, String, OwnedVariant) = change.body().deserialize().unwrap();
    assert_eq!(
        (&*space, &*key),
        ("org.gnome.desktop.interface", "cursor-size")
    );
    assert_eq!(i32::try_from(size).unwrap(), 72);
}

#[tokio::test]
async fn the_desktop_is_light_and_has_a_font() {
    let desk = Desk::new(&["300x200"]).await;
    let settings = "org.freedesktop.impl.portal.Settings";
    let read = desk
        .frontend
        .call_method(
            Some(NAME),
            PATH,
            Some(settings),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await
        .unwrap();
    let scheme: OwnedVariant = read.body().deserialize().unwrap();
    assert_eq!(u32::try_from(scheme).unwrap(), 2);
    let all = desk
        .frontend
        .call_method(
            Some(NAME),
            PATH,
            Some(settings),
            "ReadAll",
            &(vec!["org.freedesktop.*", "org.gnome.desktop.interface"],),
        )
        .await
        .unwrap();
    let all: HashMap<String, HashMap<String, OwnedVariant>> = all.body().deserialize().unwrap();
    assert!(all["org.freedesktop.appearance"].contains_key("color-scheme"));
    let font = &all["org.gnome.desktop.interface"]["font-name"];
    assert_eq!(<&str>::try_from(&**font).unwrap(), "Tahoma 9");
}

#[tokio::test]
async fn a_file_that_the_owner_picks_reaches_the_app() {
    let desk = Desk::new(&["300x200"]).await;
    desk.owner.says(Answer::Files {
        files: vec!["/home/ana/a b.png".into()],
        filter: Some(1),
        choices: vec![("encoding".into(), "utf8".into())],
    });
    let filters = vec![
        ("All", vec![(0_u32, "*")]),
        ("Pictures", vec![(1_u32, "image/png")]),
    ];
    let options: Given = HashMap::from([
        ("accept_label", Variant::from("_Import")),
        ("multiple", Variant::from(true)),
        ("filters", Variant::from(filters)),
        ("current_folder", Variant::from(b"/home/ana\0".to_vec())),
        (
            "choices",
            Variant::from(vec![(
                "encoding",
                "Encoding",
                vec![("utf8", "UTF-8")],
                "utf8",
            )]),
        ),
    ]);
    let body = (
        path("request/1"),
        "org.example.Editor",
        "",
        "Import a picture",
        options,
    );
    let reply = desk.call("FileChooser", "OpenFile", &body).await.unwrap();
    assert_eq!(reply.0, 0);
    assert_eq!(
        read::<Vec<String>>(&reply, "uris"),
        ["file:///home/ana/a%20b.png"]
    );
    let filter: (String, Vec<(u32, String)>) = read(&reply, "current_filter");
    assert_eq!(filter, ("Pictures".into(), vec![(1, "image/png".into())]));

    let asked = desk.owner.questions();
    let [Request::Files(asked)] = asked.as_slice() else {
        panic!("another question: {asked:?}");
    };
    assert_eq!(asked.asking.id, "org.example.Editor");
    assert_eq!(asked.title, "Import a picture");
    assert_eq!(asked.folder, Some("/home/ana".into()));
    assert_eq!(
        asked.purpose,
        Purpose::Open {
            multiple: true,
            folders: false
        }
    );
    assert_eq!(
        asked.filters[1].patterns,
        [Pattern::Mime("image/png".into())]
    );
    assert_eq!(asked.choices[0].value, "utf8");

    desk.owner.says(Answer::No);
    let options: Given = HashMap::from([("current_name", Variant::from("shot.png"))]);
    let body = (path("request/2"), "org.example.Editor", "", "Save", options);
    let reply = desk.call("FileChooser", "SaveFile", &body).await.unwrap();
    assert_eq!(reply.0, 1);
}

/// Stands in for the permission service: says this to every question, and remembers what it was told.
struct Permissions {
    says: Mutex<Vec<doma_permissions::Verdict>>,
    told: mpsc::Sender<(String, String)>,
    app: Mutex<doma_permissions::App>,
    everywhere: Mutex<doma_permissions::Everywhere>,
}

#[zbus::interface(name = "os.doma.Permissions1")]
impl Permissions {
    fn app(&self, _app: &str) -> String {
        serde_json::to_string(&*self.app.lock().unwrap()).unwrap()
    }
    fn everywhere(&self) -> String {
        serde_json::to_string(&*self.everywhere.lock().unwrap()).unwrap()
    }
    fn ask(&self, run: &str, request: &str) -> String {
        self.told.send((run.into(), request.into())).unwrap();
        let says = self.says.lock().unwrap().pop();
        serde_json::to_string(&says.unwrap_or(doma_permissions::Verdict::No)).unwrap()
    }
    fn chosen(&self, run: &str, files: &str) {
        self.told.send((run.into(), files.into())).unwrap();
    }
    fn change(&self, app: &str, changes: &str) -> bool {
        self.told.send((app.into(), changes.into())).unwrap();
        false
    }
    #[zbus(signal)]
    async fn permissions_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        app: &str,
    ) -> zbus::Result<()>;
}

/// The permission service, and what it hears.
async fn permissions(
    desk: &Desk,
    says: &[doma_permissions::Verdict],
) -> (Connection, mpsc::Receiver<(String, String)>) {
    let service = connect(&desk.address).await;
    let (told, heard) = mpsc::channel();
    let permissions = Permissions {
        says: Mutex::new(says.iter().rev().copied().collect()),
        told,
        app: Mutex::default(),
        everywhere: Mutex::default(),
    };
    let server = service.object_server();
    server
        .at(doma_bus::PERMISSIONS.path, permissions)
        .await
        .unwrap();
    service
        .request_name(doma_bus::PERMISSIONS.bus)
        .await
        .unwrap();
    (service, heard)
}

/// The handle that xdg-desktop-portal makes for a request or a session of this connection.
fn handle(kind: &str, app: &Connection, token: &str) -> ObjectPath<'static> {
    let sender = app.unique_name().unwrap().as_str()[1..].replace('.', "_");
    path(&format!("{kind}/{sender}/{token}"))
}

#[tokio::test]
async fn a_file_from_a_dialog_is_allowed_before_the_app_hears_of_it() {
    use doma_permissions::{FileRule, May};
    let desk = Desk::in_rooms(&["300x200"]).await;
    let (_service, heard) = permissions(&desk, &[]).await;
    let app = connect(&desk.address).await;
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let rules = |heard: (String, String)| {
        assert_eq!(heard.0, "org.example.Room");
        let rules: Vec<FileRule> = serde_json::from_str(&heard.1).unwrap();
        assert!(rules.iter().all(|rule| rule.may == May::ReadAndChange));
        let short = |rule: FileRule| (rule.path, rule.is_folder);
        rules.into_iter().map(short).collect::<Vec<_>>()
    };
    let cases = [
        (
            "OpenFile",
            home.join("Pictures/sea.png"),
            "~/Pictures/sea.png",
            false,
        ),
        ("SaveFile", home.join("new.txt"), "~/new.txt", false),
        (
            "OpenFile",
            PathBuf::from("/run/media/ana/usb"),
            "/run/media/ana/usb",
            true,
        ),
    ];
    for (at, (method, file, written, folder)) in cases.into_iter().enumerate() {
        desk.owner.says(Answer::Files {
            files: vec![file],
            filter: None,
            choices: vec![],
        });
        let options: Given = HashMap::from([("directory", Variant::from(folder))]);
        let handle = handle("request", &app, &format!("a{at}"));
        let body = (handle, "", "", "A picture", options);
        let reply = desk.call("FileChooser", method, &body).await.unwrap();
        assert_eq!(reply.0, 0);
        // It was there before the answer, so nothing has to be waited for.
        assert_eq!(rules(heard.try_recv().unwrap()), [(written.into(), folder)]);
    }
    desk.owner.says(Answer::No);
    let body = (handle("request", &app, "no"), "", "", "", Given::new());
    let reply = desk.call("FileChooser", "OpenFile", &body).await.unwrap();
    assert_eq!(reply.0, 1);
    assert!(heard.try_recv().is_err(), "nothing was chosen");
}

#[tokio::test]
async fn no_picker_path_leaves_before_the_permission_service_confirms_it() {
    let desk = Desk::in_rooms(&["300x200"]).await;
    let app = connect(&desk.address).await;
    desk.owner.says(Answer::Files {
        files: vec!["/home/ana/project".into()],
        filter: None,
        choices: vec![],
    });
    let body = (handle("request", &app, "gone"), "", "", "", Given::new());
    let reply = desk.call("FileChooser", "OpenFile", &body).await.unwrap();
    assert_eq!(reply.0, 2);
    assert!(reply.1.is_empty());
}

/// What an app gets that asks for its key, and the answer of the portal.
async fn key_for(desk: &Desk, app: &Connection, token: &str) -> (u32, Vec<u8>) {
    use std::io::Read;
    let (mut read, write) = std::io::pipe().unwrap();
    let write = zbus::OwnedFd::from(std::os::fd::OwnedFd::from(write));
    // The name says nothing. Every app can choose one for itself.
    let body = (
        handle("request", app, token),
        "org.other.App",
        &write,
        Given::new(),
    );
    let reply = desk.call("Secret", "RetrieveSecret", &body).await.unwrap();
    drop(write);
    let mut key = Vec::new();
    read.read_to_end(&mut key).unwrap();
    (reply.0, key)
}

#[tokio::test]
async fn a_key_request_cannot_reuse_an_open_dialogs_handle() {
    let (asked, heard) = mpsc::channel();
    let desk = Desk::made(&["300x200"], |portal| {
        portal
            .with_rooms(Arc::new(|_| Some("org.example.Room".into())))
            .with_keys(Arc::new(move |_| {
                asked.send(()).unwrap();
                Ok(vec![0; 64].into())
            }))
    })
    .await;
    desk.frontend.request_name(FRONTEND).await.unwrap();
    let app = connect(&desk.address).await;
    let pending = handle("request", &app, "held");
    let body = (&pending, "", "", "A picture", Given::new());
    let dialog = desk.call("FileChooser", "OpenFile", &body);
    let close = async {
        in_time(desk.owner.came.notified()).await;
        assert_eq!(key_for(&desk, &app, "held").await, (2, Vec::new()));
        assert!(
            heard.try_recv().is_err(),
            "the second request reached Doma Keys"
        );
        let request = "org.freedesktop.impl.portal.Request";
        desk.frontend
            .call_method(Some(NAME), &pending, Some(request), "Close", &())
            .await
            .unwrap();
    };
    let (reply, ()) = tokio::join!(dialog, close);
    assert_eq!(reply.unwrap().0, 2);
    in_time(desk.owner.dropped.notified()).await;
}

#[tokio::test]
async fn an_app_in_a_room_gets_a_key_of_its_own_and_nobody_else_gets_one() {
    use doma_keys::{Client, Core, Role, State, fake::Fake};
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    let doma_keys = Fake::new();
    doma_keys.serve(&socket, Role::Portal).unwrap();
    let keys: doma_portal::service::secret::Keys = Arc::new(move |app| {
        let key = Client::at(&socket).and_then(|mut keys| keys.room_key(app));
        key.map_err(|why| why.to_string())
    });
    // The first one that asks is in a room, and the second one isn't.
    let first = Arc::new(Mutex::new(None));
    let rooms = Arc::new(move |pid| {
        let _ = pid;
        let mut first = first.lock().unwrap();
        let count = first.get_or_insert(0);
        *count += 1;
        (*count != 3).then(|| "org.example.Room".to_owned())
    });
    let change = |portal: Portal| portal.with_rooms(rooms).with_keys(keys);
    let desk = Desk::made(&["300x200"], change).await;
    desk.frontend.request_name(FRONTEND).await.unwrap();
    let app = connect(&desk.address).await;
    let (yes, key) = key_for(&desk, &app, "a").await;
    assert_eq!((yes, key.len()), (0, 64));
    doma_keys.set_state(State::Locked);
    assert_eq!(key_for(&desk, &app, "b").await, (0, key), "the same again");
    assert_eq!(key_for(&desk, &app, "c").await, (2, Vec::new()), "no room");
    let entry = &doma_keys.apps().unwrap()[0];
    assert_eq!(entry.row.about, "room:org.example.Room");

    // An app that asks this program itself could say that it is another one.
    let (_read, write) = std::io::pipe().unwrap();
    let write = zbus::OwnedFd::from(std::os::fd::OwnedFd::from(write));
    let body = (handle("request", &app, "d"), "", &write, Given::new());
    let interface = Some("org.freedesktop.impl.portal.Secret");
    let asked = app
        .call_method(Some(NAME), PATH, interface, "RetrieveSecret", &body)
        .await;
    assert!(asked.unwrap_err().to_string().contains("AccessDenied"));

    // Nobody has signed in yet.
    doma_keys.set_apps_open(false);
    assert_eq!(key_for(&desk, &app, "e").await, (2, Vec::new()));
}

#[tokio::test]
async fn the_permission_service_decides_about_the_camera_for_an_app_in_a_room() {
    use doma_permissions::Verdict;
    let desk = Desk::in_rooms(&["300x200"]).await;
    let (_service, heard) = permissions(&desk, &[Verdict::Yes, Verdict::No]).await;
    let app = connect(&desk.address).await;
    for (token, yes) in [("a", true), ("b", false)] {
        let options: Given = HashMap::from([("icon", Variant::from("camera-web-symbolic"))]);
        let handle = handle("request", &app, token);
        let body = (
            handle,
            "org.example.Room",
            "",
            "Allow Apps to Use the Camera?",
            "",
            "",
            options,
        );
        let reply = desk.call("Access", "AccessDialog", &body).await;
        // xdg-desktop-portal would remember any other no for good.
        assert_eq!(reply.is_ok_and(|reply| reply.0 == 0), yes);
        let asked = heard.try_recv().unwrap();
        assert_eq!(
            asked,
            ("org.example.Room".into(), r#"{"wants":"camera"}"#.into())
        );
    }
    assert!(desk.owner.questions().is_empty(), "no second window asks");
}

#[tokio::test]
async fn only_xdg_desktop_portal_may_ask() {
    let desk = Desk::new(&["300x200"]).await;
    let stranger = connect(&desk.address).await;
    let options: Given = HashMap::from([("permission_store_checked", Variant::from(true))]);
    let refused = stranger
        .call_method(
            Some(NAME),
            PATH,
            Some("org.freedesktop.impl.portal.Screenshot"),
            "Screenshot",
            &(path("request/1"), "org.example.Editor", "", options),
        )
        .await;
    let error = refused.unwrap_err().to_string();
    assert!(error.contains("AccessDenied"), "{error}");
    assert!(desk.owner.questions().is_empty());
}

#[tokio::test]
async fn an_app_can_take_its_question_back() {
    let desk = Desk::new(&["300x200"]).await;
    let options: Given = HashMap::from([("grant_label", Variant::from("Allow"))]);
    let body = (
        path("request/9"),
        "org.example.Call",
        "",
        "Use the camera?",
        "It wants to see you.",
        "",
        options,
    );
    let question = desk.call("Access", "AccessDialog", &body);
    let close = async {
        in_time(desk.owner.came.notified()).await;
        let request = "org.freedesktop.impl.portal.Request";
        desk.frontend
            .call_method(Some(NAME), path("request/9"), Some(request), "Close", &())
            .await
            .unwrap();
    };
    let (reply, ()) = tokio::join!(question, close);
    assert_eq!(reply.unwrap().0, 2);
    in_time(desk.owner.dropped.notified()).await;
    // The object is gone together with the question.
    let again = desk
        .frontend
        .call_method(
            Some(NAME),
            path("request/9"),
            Some("org.freedesktop.impl.portal.Request"),
            "Close",
            &(),
        )
        .await;
    assert!(again.is_err());
}

/// Plays the session manager, and counts what is held up: `true` for everything, `false` for sleep alone.
#[derive(Clone)]
struct Held(
    Arc<Mutex<Vec<bool>>>,
    tokio::sync::mpsc::UnboundedSender<Vec<bool>>,
);

impl Held {
    fn change(&self, change: impl FnOnce(&mut Vec<bool>)) {
        let mut held = self.0.lock().unwrap();
        change(&mut held);
        self.1.send(held.clone()).unwrap();
    }
}

struct ScreenSaver(Held);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn inhibit(&self, _app: &str, why: &str) -> u32 {
        assert_eq!(why, "A film");
        self.0.change(|held| held.push(true));
        1
    }
    fn un_inhibit(&self, cookie: u32) {
        assert_eq!(cookie, 1);
        self.0.change(|held| held.retain(|everything| !everything));
    }
}

struct Lock(bool);

#[zbus::interface(name = "os.doma.Session1")]
impl Lock {
    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0
    }
}

#[tokio::test]
async fn a_session_monitor_follows_the_lock_until_closed_or_the_frontend_leaves() {
    let desk = Desk::new(&["800x600"]).await;
    let other = connect(&desk.address).await;
    let manager = doma_bus::SESSION;
    let server = other.object_server();
    server.at(manager.path, Lock(false)).await.unwrap();
    other.request_name(manager.bus).await.unwrap();
    let lock = server.interface::<_, Lock>(manager.path).await.unwrap();

    let inhibit = Some("org.freedesktop.impl.portal.Inhibit");
    let session = Some("org.freedesktop.impl.portal.Session");
    let handle = path("session/one");
    let body = (path("request/one"), &handle, "org.example.Film", "");
    let create = async |who: &Connection| {
        in_time(who.call_method(Some(NAME), PATH, inhibit, "CreateMonitor", &body)).await
    };
    let close = async |who: &Connection| {
        in_time(who.call_method(Some(NAME), &handle, session, "Close", &())).await
    };
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.impl.portal.Inhibit")
        .member("StateChanged")
        .build()
        .unwrap();
    let mut signals = zbus::MessageStream::for_match_rule(rule, &desk.frontend, None)
        .await
        .unwrap();
    assert!(create(&other).await.is_err());
    for end in [false, true] {
        let result = create(&desk.frontend).await.unwrap();
        assert_eq!(result.body().deserialize::<u32>().unwrap(), 0);
        let twice = create(&desk.frontend).await.unwrap();
        assert_eq!(twice.body().deserialize::<u32>().unwrap(), 2);
        assert!(close(&other).await.is_err());
        for expected in [end, !end] {
            if expected != end {
                let mut view = lock.get_mut().await;
                view.0 = expected;
                view.locked_changed(lock.signal_emitter()).await.unwrap();
            }
            let signal = in_time(signals.next()).await.unwrap().unwrap();
            let (at, state): (zbus::OwnedObjectPath, HashMap<String, OwnedVariant>) =
                signal.body().deserialize().unwrap();
            assert_eq!(at.as_str(), handle.as_str());
            assert_eq!(
                bool::try_from(&state["screensaver-active"]).unwrap(),
                expected
            );
            assert_eq!(u32::try_from(&state["session-state"]).unwrap(), 1);
        }
        desk.frontend
            .call_method(Some(NAME), PATH, inhibit, "QueryEndResponse", &(&handle,))
            .await
            .unwrap();
        if end {
            desk.frontend.clone().close().await.unwrap();
        } else {
            close(&desk.frontend).await.unwrap();
        }
        in_time(desk.portal.rest(Duration::ZERO)).await;
        let missing = close(&other).await.unwrap_err();
        assert!(
            matches!(missing, zbus::Error::FDO(error) if matches!(*error, zbus::fdo::Error::UnknownObject(_)))
        );
    }
}

struct PowerManagement(Held);

#[zbus::interface(name = "org.freedesktop.PowerManagement.Inhibit")]
impl PowerManagement {
    fn inhibit(&self, _app: &str, _why: &str) -> u32 {
        self.0.change(|held| held.push(false));
        2
    }
    fn un_inhibit(&self, cookie: u32) {
        assert_eq!(cookie, 2);
        self.0.change(|held| held.retain(|everything| *everything));
    }
}

#[tokio::test]
async fn an_app_in_a_sandbox_keeps_the_computer_awake_until_it_ends() {
    let desk = Desk::new(&["800x600"]).await;
    let session = connect(&desk.address).await;
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let held = Held(Arc::default(), tell);
    let server = session.object_server();
    let place = "/org/freedesktop/ScreenSaver";
    server.at(place, ScreenSaver(held.clone())).await.unwrap();
    let place = "/org/freedesktop/PowerManagement/Inhibit";
    server.at(place, PowerManagement(held)).await.unwrap();
    for name in [
        "org.freedesktop.ScreenSaver",
        "org.freedesktop.PowerManagement",
    ] {
        session.request_name(name).await.unwrap();
    }

    let inhibit = async |name: &str, flags: u32| {
        let options = HashMap::from([("reason", Variant::from("A film"))]);
        let body = (path(name), "org.example.Film", "", flags, options);
        let interface = Some("org.freedesktop.impl.portal.Inhibit");
        desk.frontend
            .call_method(Some(NAME), PATH, interface, "Inhibit", &body)
            .await
            .unwrap();
    };
    // Signing out isn't about staying awake.
    inhibit("out", 1).await;
    inhibit("film", 8 | 4).await;
    assert_eq!(in_time(told.recv()).await, Some(vec![true]));
    inhibit("music", 4).await;
    assert_eq!(in_time(told.recv()).await, Some(vec![true, false]));
    let resting = tokio::time::timeout(
        Duration::from_millis(100),
        desk.portal.rest(Duration::from_millis(1)),
    );
    assert!(
        resting.await.is_err(),
        "it ends although an app counts on it"
    );
    desk.frontend
        .call_method(
            Some(NAME),
            path("film"),
            Some("org.freedesktop.impl.portal.Request"),
            "Close",
            &(),
        )
        .await
        .unwrap();
    assert_eq!(in_time(told.recv()).await, Some(vec![false]));
    // xdg-desktop-portal ends, and nobody can take anything back any more.
    desk.frontend.clone().close().await.unwrap();
    assert_eq!(in_time(told.recv()).await, Some(vec![]));
}

#[test]
fn everything_that_can_be_shared_is_listed() {
    let folder = tempfile::tempdir().unwrap();
    let (desktop, thread) = compositor(folder.path(), &["300x200", "400x200*2"]);
    let mut app = App::connect(&folder.path().join("wayland-app"));
    app.window("Notes", (100, 60), RED);
    let mut screen = Screen::connect_to(&folder.path().join("doma/wayland-shell")).unwrap();
    let sources = screen.sources().unwrap();
    let names: Vec<(&str, &str)> = sources
        .iter()
        .map(|source| (source.name.as_str(), source.detail.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("HEADLESS-1", "300 × 200"),
            ("HEADLESS-2", "200 × 100"),
            ("Notes", "Notes")
        ]
    );
    let window = sources[2].id.clone();
    assert_eq!(screen.share(&window, false).unwrap(), (100, 60));
    let (size, pixels) = screen.picture().unwrap();
    assert_eq!(size, (100, 60));
    assert!(pixels.as_chunks::<4>().0.iter().all(|pixel| *pixel == RED));

    assert!(!screen.changed());
    app.close("Notes");
    assert_eq!(screen.sources().unwrap().len(), 2);
    assert!(screen.changed());
    let error = screen.share(&window, false).unwrap_err().to_string();
    assert!(error.contains("isn't there any more"), "{error}");
    assert!(Screen::connect_to(&folder.path().join("nobody")).is_err());
    // Apps don't get it.
    let app = Screen::connect_to(&folder.path().join("wayland-app"));
    assert!(app.unwrap_err().to_string().contains("can't share"));
    // Snipping Tool freezes the desktop before cropping an area. Even an open shell
    // connection must stop getting pictures as soon as the session is covered.
    let freeze = doma_portal::service::screenshot::take;
    assert_eq!(freeze(&mut screen, None).unwrap().size, (1000, 400));
    desktop.call(|state| state.cover()).unwrap();
    assert!(freeze(&mut screen, None).is_err());
    desktop.send(State::stop).unwrap();
    thread.join().unwrap();
}

#[tokio::test]
async fn a_screenshot_shows_the_whole_desktop() {
    let desk = Desk::new(&["300x200", "200x100"]).await;
    let mut app = desk.app();
    app.window("One", (100, 60), RED);
    desk.put("One", 10, 20);
    let shoot = |options: Given<'static>| {
        let body = (path("request/1"), "org.example.Editor", "", options);
        let desk = &desk;
        async move { desk.call("Screenshot", "Screenshot", &body).await.unwrap() }
    };
    // Nobody has asked the owner yet.
    desk.owner.says(Answer::No);
    assert_eq!(shoot(HashMap::new()).await.0, 1);
    assert!(matches!(
        desk.owner.questions().as_slice(),
        [Request::Access(_)]
    ));

    let checked = || HashMap::from([("permission_store_checked", Variant::from(true))]);
    let reply = shoot(checked()).await;
    assert_eq!(reply.0, 0);
    assert!(desk.owner.questions().is_empty());
    let uri: String = read(&reply, "uri");
    let file = PathBuf::from(uri.strip_prefix("file://").unwrap());
    let picture = image::open(&file).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (500, 200));
    assert_eq!(picture.get_pixel(15, 25).0, RED);
    let desktop = doma_look::Look::built_in().color(doma_look::Paint::Desk);
    assert_eq!(picture.get_pixel(5, 5).0, desktop.to_array());

    // The owner's own ones stay, and two in the same second don't replace each other.
    let places = Places {
        desktop: Some(desk.folder.path().join("doma/wayland-shell")),
        ..Places::default()
    };
    let home = desk.folder.path().join("home");
    let take = || {
        let (places, home) = (places.clone(), home.clone());
        tokio::task::spawn_blocking(move || for_the_owner(&places, &home).unwrap())
    };
    let (one, two) = (take().await.unwrap(), take().await.unwrap());
    assert_ne!(one, two);
    assert_eq!(one.parent(), Some(home.join("Pictures").as_path()));
    assert_eq!(
        image::open(&two).unwrap().to_rgba8().dimensions(),
        (500, 200)
    );

    // One window, which the owner picks.
    let window = Screen::connect_to(&desk.folder.path().join("doma/wayland-shell"))
        .unwrap()
        .sources()
        .unwrap()
        .pop()
        .unwrap();
    desk.owner.says(Answer::Shared {
        sources: vec![window.id],
        remember: false,
    });
    let reply = shoot(HashMap::from([("target", Variant::from(2_u32))])).await;
    let uri: String = read(&reply, "uri");
    let file = PathBuf::from(uri.strip_prefix("file://").unwrap());
    let picture = image::open(&file).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (100, 60));
    assert!(picture.pixels().all(|pixel| pixel.0 == RED));
}

/// A PipeWire that knows no device and nobody else.
fn start_pipewire(desk: &mut Desk) {
    let file = desk.folder.path().join("pipewire.conf");
    let modules = [
        "protocol-native",
        "metadata",
        "spa-node-factory",
        "client-node",
        "access",
        "adapter",
        "link-factory",
    ]
    .map(|module| format!("{{ name = libpipewire-module-{module} }}"))
    .join("\n");
    let text = format!(
        "context.properties = {{ core.daemon = true core.name = pipewire-0 support.dbus = false }}\n\
         context.spa-libs = {{ support.* = support/libspa-support }}\n\
         context.modules = [ {modules} ]\n"
    );
    std::fs::write(&file, text).unwrap();
    let child = Command::new("pipewire")
        .arg("-c")
        .arg(&file)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", desk.folder.path())
        .env("XDG_RUNTIME_DIR", desk.folder.path())
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env(
            "PIPEWIRE_DEBUG",
            std::env::var("PIPEWIRE_DEBUG").unwrap_or("0".into()),
        )
        .spawn()
        .expect("pipewire has to be installed");
    desk.children.push(child);
    let socket = desk.folder.path().join("pipewire-0");
    let deadline = Instant::now() + PATIENCE;
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "pipewire doesn't start");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

/// An app that watches a stream. It reports the size and the color at 5, 5 of every picture.
struct Watcher {
    pictures: mpsc::Receiver<((u32, u32), [u8; 4])>,
    stop: pipewire::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Watcher {
    fn new(desk: &Desk, node: u32) -> Watcher {
        let remote = desk.folder.path().join("pipewire-0").display().to_string();
        let (send, pictures) = mpsc::channel();
        let (stop, stopped) = pipewire::channel::channel();
        let thread = std::thread::spawn(move || watch(&remote, node, send, stopped));
        Watcher {
            pictures,
            stop,
            thread: Some(thread),
        }
    }

    fn until(&self, wanted: impl Fn(&((u32, u32), [u8; 4])) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let picture = self.pictures.recv_timeout(left).expect("no picture came");
            if wanted(&picture) {
                return;
            }
        }
    }
}

fn watch(
    remote: &str,
    node: u32,
    send: mpsc::Sender<((u32, u32), [u8; 4])>,
    stopped: pipewire::channel::Receiver<()>,
) {
    use pipewire::{
        context::ContextRc,
        main_loop::MainLoopRc,
        properties::properties,
        spa::{
            param::{
                ParamType,
                format::{FormatProperties, MediaSubtype, MediaType},
                video::{VideoFormat, VideoInfoRaw},
            },
            pod::{Pod, Value, object, property, serialize::PodSerializer},
            utils::{Direction, SpaTypes},
        },
        stream::{StreamBox, StreamFlags, StreamState},
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    let main = MainLoopRc::new(None).unwrap();
    let context = ContextRc::new(&main, None).unwrap();
    let core = context
        .connect_rc(Some(properties! { "remote.name" => remote }))
        .unwrap();
    let _stop = stopped.attach(main.loop_(), {
        let main = main.clone();
        move |()| main.quit()
    });
    // The two are put together by hand, because there is nobody else to do it. The watcher's own port is there one round trip
    // after the watcher itself.
    let watcher: Rc<Cell<Option<u32>>> = Rc::default();
    let link: Rc<RefCell<Option<pipewire::link::Link>>> = Rc::default();
    let _answers = core
        .add_listener_local()
        .error(|id, _, code, message| eprintln!("PipeWire refuses {id}: {message} ({code})"))
        .done({
            let (core, link, watcher) = (core.clone(), link.clone(), watcher.clone());
            move |_, _| {
                if let Some(watcher) = watcher.take() {
                    let made = core.create_object::<pipewire::link::Link>(
                        "link-factory",
                        &properties! {
                            "link.output.node" => node.to_string(),
                            "link.input.node" => watcher.to_string(),
                        },
                    );
                    *link.borrow_mut() = Some(made.unwrap());
                }
            }
        })
        .register();
    let stream = StreamBox::new(&core, "watcher", properties! { "media.type" => "Video" }).unwrap();
    let _events = stream
        .add_local_listener_with_user_data((0_u32, 0_u32))
        .state_changed({
            let core = core.clone();
            move |stream, _, _, now| {
                if now == StreamState::Paused && link.borrow().is_none() {
                    watcher.set(Some(stream.node_id()));
                    core.sync(0).unwrap();
                }
            }
        })
        .param_changed(|_, size, id, param| {
            let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) else {
                return;
            };
            let mut info = VideoInfoRaw::new();
            info.parse(param).unwrap();
            *size = (info.size().width, info.size().height);
        })
        .process(move |stream, size| {
            while let Some(mut buffer) = stream.dequeue_buffer() {
                let data = &mut buffer.datas_mut()[0];
                let (stride, bytes) = (data.chunk().stride() as usize, data.chunk().size());
                if bytes == 0 {
                    continue;
                }
                assert_eq!(bytes as usize, stride * size.1 as usize);
                let start = 5 * stride + 5 * 4;
                let memory = data.data().unwrap();
                let pixel = <[u8; 4]>::try_from(&memory[start..start + 4]).unwrap();
                let _ = send.send((*size, pixel));
            }
        })
        .register()
        .unwrap();
    let format = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, VideoFormat::RGBA),
    );
    let bytes = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(format));
    let bytes = bytes.unwrap().0.into_inner();
    stream
        .connect(
            Direction::Input,
            None,
            StreamFlags::MAP_BUFFERS,
            &mut [Pod::from_bytes(&bytes).unwrap()],
        )
        .unwrap();
    main.run();
}

impl Desk {
    /// Up to the point where the owner is asked.
    async fn session(&self, name: &str, options: Given<'_>) {
        let nothing: Given = HashMap::new();
        let body = (
            path(&format!("request/{name}")),
            path(name),
            "org.example.Call",
            nothing,
        );
        let reply = self
            .call("ScreenCast", "CreateSession", &body)
            .await
            .unwrap();
        assert_eq!(reply.0, 0);
        let body = (
            path(&format!("request/{name}")),
            path(name),
            "org.example.Call",
            options,
        );
        let reply = self
            .call("ScreenCast", "SelectSources", &body)
            .await
            .unwrap();
        assert_eq!(reply.0, 0);
    }

    async fn start(&self, name: &str) -> Reply {
        let nothing: Given = HashMap::new();
        let request = path(&format!("request/{name}"));
        let body = (request, path(name), "org.example.Call", "", nothing);
        self.call("ScreenCast", "Start", &body).await.unwrap()
    }
}

fn streams(reply: &Reply) -> Vec<(u32, HashMap<String, OwnedVariant>)> {
    read(reply, "streams")
}

fn share(ids: &[&str], remember: bool) -> Answer {
    Answer::Shared {
        sources: ids.iter().map(|id| (*id).to_owned()).collect(),
        remember,
    }
}

#[tokio::test]
async fn a_shared_display_arrives_in_the_call() {
    let mut desk = Desk::new(&["300x200"]).await;
    start_pipewire(&mut desk);
    let mut app = desk.app();
    app.window("One", (100, 60), RED);
    desk.put("One", 0, 0);

    let wish: Given = HashMap::from([
        ("types", Variant::from(3_u32)),
        ("cursor_mode", Variant::from(2_u32)),
        ("persist_mode", Variant::from(2_u32)),
    ]);
    desk.session("one", wish).await;
    desk.owner.says(share(&["screen-HEADLESS-1"], true));
    let reply = desk.start("one").await;
    assert_eq!(reply.0, 0);
    let shared = streams(&reply);
    assert_eq!(shared.len(), 1);
    assert_eq!(
        shared[0].1["size"],
        Variant::from((300, 200)).try_to_owned().unwrap()
    );
    let watcher = Watcher::new(&desk, shared[0].0);
    watcher.until(|picture| *picture == ((300, 200), RED));
    app.paint("One", GREEN);
    watcher.until(|picture| *picture == ((300, 200), GREEN));

    // Nothing happens on the screen, so nothing is sent.
    let mut more = 0;
    while watcher
        .pictures
        .recv_timeout(Duration::from_millis(400))
        .is_ok()
    {
        more += 1;
        assert!(more <= 3, "it goes on and on");
    }
    // Whoever comes later sees something at once, too.
    drop(watcher);
    let watcher = Watcher::new(&desk, shared[0].0);
    watcher.until(|picture| *picture == ((300, 200), GREEN));

    // The display gets another size in the middle of it.
    desk.desktop
        .call(|state| {
            state.set_displays(vec![{
                let mut display = parse_display("320x240").unwrap();
                display.name = "HEADLESS-1".into();
                display
            }])
        })
        .unwrap()
        .unwrap();
    watcher.until(|picture| *picture == ((320, 240), GREEN));
    drop(watcher);

    // The same again, without a question.
    let kept: OwnedVariant = reply.1["restore_data"].try_clone().unwrap();
    assert_eq!(read::<u32>(&reply, "persist_mode"), 2);
    desk.owner.questions();
    let wish: Given = HashMap::from([
        ("types", Variant::from(1_u32)),
        ("persist_mode", Variant::from(2_u32)),
        ("restore_data", Variant::from(kept)),
    ]);
    desk.session("two", wish).await;
    let reply = desk.start("two").await;
    assert_eq!(reply.0, 0);
    assert!(desk.owner.questions().is_empty());
    assert_ne!(streams(&reply)[0].0, shared[0].0);
}

#[tokio::test]
async fn an_app_in_a_room_records_the_screen_as_the_owner_has_decided() {
    use doma_permissions::{App, Kind, Level};
    let mut desk = Desk::in_rooms(&["300x200"]).await;
    start_pipewire(&mut desk);
    let (service, heard) = permissions(&desk, &[]).await;
    let server = service.object_server();
    let service = server
        .interface::<_, Permissions>(doma_bus::PERMISSIONS.path)
        .await
        .unwrap();
    let decide = async |level| {
        let mut app = App::default();
        app.levels.insert(Kind::Screen, level);
        *service.get().await.app.lock().unwrap() = app;
    };
    let app = connect(&desk.address).await;
    let wish = || HashMap::from([("types", Variant::from(3_u32))]);
    let session = |token: &str| {
        let handle = handle("session", &app, token);
        let name = handle
            .as_str()
            .strip_prefix("/org/freedesktop/portal/desktop/");
        name.unwrap().to_owned()
    };
    // What it was told besides that the app wanted it.
    let changes = || {
        let told = heard.try_iter().map(|(_, what)| what);
        told.filter(|what| what.contains("change"))
            .collect::<Vec<_>>()
    };

    decide(Level::No).await;
    desk.session(&session("no"), wish()).await;
    assert_eq!(desk.start(&session("no")).await.0, 1);
    assert!(desk.owner.questions().is_empty(), "nobody is asked again");

    decide(Level::Ask).await;
    for always in [false, true] {
        let name = session(if always { "always" } else { "once" });
        desk.session(&name, wish()).await;
        desk.owner.says(share(&["screen-HEADLESS-1"], always));
        assert_eq!(desk.start(&name).await.0, 0);
        let asked = desk.owner.questions();
        let [Request::Share(asked)] = asked.as_slice() else {
            panic!("another question: {asked:?}");
        };
        assert!(asked.always && !asked.remember);
        let yes = r#"[{"change":"level","kind":"screen","level":"yes"}]"#;
        assert_eq!(changes(), if always { vec![yes] } else { vec![] });
    }

    decide(Level::Yes).await;
    desk.session(&session("yes"), wish()).await;
    let reply = desk.start(&session("yes")).await;
    assert_eq!(reply.0, 0);
    assert_eq!(
        streams(&reply)[0].1["size"],
        Variant::from((300, 200)).try_to_owned().unwrap(),
        "the whole screen"
    );
    assert!(desk.owner.questions().is_empty());

    // The owner changes the answer while the app records.
    let name = session("yes");
    let ends = zbus::Proxy::new(
        &desk.frontend,
        NAME,
        path(&name),
        "org.freedesktop.impl.portal.Session",
    )
    .await
    .unwrap();
    let mut ends = ends.receive_signal("Closed").await.unwrap();
    decide(Level::No).await;
    Permissions::permissions_changed(service.signal_emitter(), "org.example.Room")
        .await
        .unwrap();
    in_time(ends.next()).await.expect("the recording ends");

    // Pictures go the same way, whatever xdg-desktop-portal remembers.
    decide(Level::No).await;
    let checked: Given = HashMap::from([("permission_store_checked", Variant::from(true))]);
    let body = (handle("request", &app, "p"), "", "", checked);
    let reply = desk.call("Screenshot", "Screenshot", &body).await.unwrap();
    assert_eq!(reply.0, 1);
}

#[tokio::test]
async fn a_shared_window_ends_with_the_window() {
    let mut desk = Desk::new(&["300x200"]).await;
    start_pipewire(&mut desk);
    let mut app = desk.app();
    app.window("One", (100, 60), RED);
    let window = Screen::connect_to(&desk.folder.path().join("doma/wayland-shell"))
        .unwrap()
        .sources()
        .unwrap()
        .pop()
        .unwrap();
    desk.session("one", HashMap::from([("types", Variant::from(2_u32))]))
        .await;
    desk.owner.says(share(&[&window.id], false));
    let reply = desk.start("one").await;
    assert_eq!(reply.0, 0);
    assert_eq!(read::<u32>(&reply, "persist_mode"), 0);
    let watcher = Watcher::new(&desk, streams(&reply)[0].0);
    watcher.until(|picture| *picture == ((100, 60), RED));

    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.impl.portal.Session")
        .member("Closed")
        .build()
        .unwrap();
    let mut closed = zbus::MessageStream::for_match_rule(rule, &desk.frontend, None)
        .await
        .unwrap();
    app.close("One");
    let signal = in_time(closed.next()).await.unwrap().unwrap();
    assert_eq!(
        signal.header().path().unwrap().as_str(),
        path("one").as_str()
    );
}

/// Acceptance test 4 as far as the portal goes. The taskbar has tests of its own for what it shows of this.
#[tokio::test]
async fn the_owner_sees_who_watches_and_ends_it_by_hand_or_by_locking() {
    let mut desk = Desk::new(&["300x200"]).await;
    start_pipewire(&mut desk);
    let mut app = desk.app();
    app.window("One", (100, 60), RED);
    app.window("Two", (100, 60), GREEN);
    let sources = Screen::connect_to(&desk.folder.path().join("doma/wayland-shell"))
        .unwrap()
        .sources()
        .unwrap();
    let one = sources.iter().find(|source| source.name == "One").unwrap();
    let bus = connect(&desk.address).await;
    let sharing = doma_bus::SharingProxy::new(&bus).await.unwrap();
    let mut owners = sharing.inner().receive_owner_changed().await.unwrap();
    assert!(sharing.list().await.is_err(), "nothing is shared yet");
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.impl.portal.Session")
        .member("Closed")
        .build()
        .unwrap();
    let mut closed = zbus::MessageStream::for_match_rule(rule, &desk.frontend, None)
        .await
        .unwrap();

    for (name, locks) in [("byhand", false), ("bylock", true)] {
        desk.session(name, HashMap::from([("types", Variant::from(2_u32))]))
            .await;
        desk.owner.says(share(&[&one.id], false));
        let reply = desk.start(name).await;
        assert_eq!(reply.0, 0);
        // It is on the bus before the app has the stream.
        let list = sharing.list().await.unwrap();
        let list: Vec<doma_bus::types::Shared> = serde_json::from_str(&list).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].app, "org.example.Call");
        assert_eq!(list[0].sees, ["One"]);
        assert!(in_time(owners.next()).await.unwrap().is_some());

        let watcher = Watcher::new(&desk, streams(&reply)[0].0);
        watcher.until(|picture| *picture == ((100, 60), RED));
        if locks {
            desk.desktop.call(|state| state.cover()).unwrap();
        } else {
            sharing.stop("another").await.unwrap();
            sharing.stop(&list[0].id).await.unwrap();
        }
        let signal = in_time(closed.next()).await.unwrap().unwrap();
        assert_eq!(
            signal.header().path().unwrap().as_str(),
            path(name).as_str()
        );
        assert!(in_time(owners.next()).await.unwrap().is_none(), "{name}");
    }
}

#[tokio::test]
async fn closing_a_session_cancels_its_only_pending_screen_picker() {
    let desk = Desk::new(&["300x200"]).await;
    desk.session("one", HashMap::new()).await;
    let close = async {
        in_time(desk.owner.came.notified()).await;
        assert_eq!(
            desk.start("one").await.0,
            2,
            "a second Start cannot replace it"
        );
        let session = Some("org.freedesktop.impl.portal.Session");
        in_time(
            desk.frontend
                .call_method(Some(NAME), path("one"), session, "Close", &()),
        )
        .await
        .unwrap();
        in_time(desk.owner.dropped.notified()).await;
    };
    let (reply, ()) = tokio::join!(desk.start("one"), close);
    assert_eq!(reply.0, 2);
    assert_eq!(desk.owner.questions().len(), 1);
}

#[tokio::test]
async fn nothing_is_shared_without_a_yes_and_nothing_goes_on_without_the_portal() {
    let mut desk = Desk::new(&["300x200"]).await;
    // Without PipeWire, the app hears that it didn't work.
    desk.session("one", HashMap::new()).await;
    desk.owner.says(share(&["screen-HEADLESS-1"], false));
    assert_eq!(desk.start("one").await.0, 2);
    start_pipewire(&mut desk);
    desk.owner.says(Answer::No);
    assert_eq!(desk.start("one").await.0, 1);
    desk.owner.says(share(&["screen-nowhere"], false));
    assert_eq!(desk.start("one").await.0, 2);

    // It stays for as long as there is a session, and goes with xdg-desktop-portal.
    let short = Duration::from_millis(50);
    let rest = tokio::time::timeout(Duration::from_millis(400), desk.portal.rest(short));
    assert!(rest.await.is_err());
    desk.frontend.release_name(FRONTEND).await.unwrap();
    in_time(desk.portal.rest(short)).await;
}

impl Desk {
    /// Starts a program and waits until it has this name on the bus.
    async fn launch(&mut self, name: &'static str, command: &mut Command) {
        let bus = zbus::fdo::DBusProxy::new(&self.frontend).await.unwrap();
        let mut came = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        let child = command
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", self.folder.path())
            .env("XDG_RUNTIME_DIR", self.folder.path())
            .env("XDG_CURRENT_DESKTOP", "Doma")
            .env("XDG_DESKTOP_PORTAL_DIR", self.folder.path().join("portals"))
            .env("WAYLAND_DISPLAY", "wayland-app")
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("GSETTINGS_BACKEND", "memory")
            .spawn()
            .unwrap();
        self.children.push(child);
        in_time(came.next()).await.unwrap();
    }

    /// The program in place of the parts that run inside the test.
    async fn start_portal(&mut self) {
        assert!(self._served.release_name(NAME).await.unwrap());
        let mut program = Command::new(env!("CARGO_BIN_EXE_doma-portal"));
        self.launch(NAME, &mut program).await;
    }

    /// The real xdg-desktop-portal. Returns false if this computer has none.
    async fn start_frontend(&mut self) -> bool {
        let program = "/usr/libexec/xdg-desktop-portal";
        if !Path::new(program).exists() {
            eprintln!("Skipped: xdg-desktop-portal isn't installed");
            return false;
        }
        let folder = self.folder.path().join("portals");
        std::fs::create_dir_all(&folder).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        for file in ["doma.portal", "doma-portals.conf"] {
            std::fs::copy(data.join(file), folder.join(file)).unwrap();
        }
        self.launch(FRONTEND, Command::new(program).stderr(Stdio::null()))
            .await;
        true
    }

    /// Does this with the pointer and the keyboard, as `doma screen` does.
    async fn does(&self, steps: Vec<Action>) {
        let socket = self.folder.path().join("doma/screen.sock");
        let reply =
            tokio::task::spawn_blocking(move || Client::connect(&socket).unwrap().run(steps))
                .await
                .unwrap()
                .unwrap();
        assert!(reply.ok, "{:?}", reply.failure);
    }
}

fn control(id: &str) -> Target {
    Target {
        id: Some(id.into()),
        ..Target::default()
    }
}

/// Clicks a control as soon as it can be used.
fn click(id: &str) -> [Action; 2] {
    let ready = Until {
        disabled: Some(false),
        ..Until::default()
    };
    [
        Action::Wait {
            target: control(id),
            until: ready,
            timeout_ms: PATIENCE.as_millis() as u64,
        },
        Action::Click {
            target: control(id),
            button: Button::Left,
            count: None,
            held: vec![],
        },
    ]
}

/// The program as the bus starts it, not only the parts that it is made of.
#[tokio::test]
async fn the_program_answers_on_the_bus() {
    let mut desk = Desk::new(&["300x200"]).await;
    desk.start_portal().await;
    let checked: Given = HashMap::from([("permission_store_checked", Variant::from(true))]);
    let body = (path("request/1"), "org.example.Editor", "", checked);
    let reply = desk.call("Screenshot", "Screenshot", &body).await.unwrap();
    assert_eq!(reply.0, 0);
    let uri: String = read(&reply, "uri");
    let file = Path::new(uri.strip_prefix("file://").unwrap());
    assert!(file.starts_with(desk.folder.path()), "{uri}");
    assert_eq!(image::image_dimensions(file).unwrap(), (300, 200));
}

/// The answers of the real xdg-desktop-portal, as an app gets them.
async fn responses(app: &Connection) -> zbus::MessageStream {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .build()
        .unwrap();
    zbus::MessageStream::for_match_rule(rule, app, None)
        .await
        .unwrap()
}

async fn next(responses: &mut zbus::MessageStream) -> Reply {
    let response = in_time(responses.next()).await.unwrap().unwrap();
    response.body().deserialize().unwrap()
}

async fn open_file(app: &Connection, title: &str, options: Given<'_>) {
    let interface = Some("org.freedesktop.portal.FileChooser");
    app.call_method(
        Some(FRONTEND),
        PATH,
        interface,
        "OpenFile",
        &("", title, options),
    )
    .await
    .unwrap();
}

/// The real xdg-desktop-portal in front of ours, as an app sees it.
#[tokio::test]
async fn the_real_portal_passes_questions_on() {
    let mut desk = Desk::without_frontend(&["300x200"]).await;
    if !desk.start_frontend().await {
        return;
    }
    let scheme = desk
        .frontend
        .call_method(
            Some(FRONTEND),
            PATH,
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await
        .unwrap();
    let scheme: OwnedVariant = scheme.body().deserialize().unwrap();
    assert_eq!(u32::try_from(scheme).unwrap(), 2);

    let mut responses = responses(&desk.frontend).await;
    let file = desk.folder.path().join("letter.txt");
    std::fs::write(&file, "Dear Ana").unwrap();
    desk.owner.says(Answer::Files {
        files: vec![file.clone()],
        filter: None,
        choices: vec![],
    });
    open_file(&desk.frontend, "Open a letter", HashMap::new()).await;
    let reply = next(&mut responses).await;
    assert_eq!(reply.0, 0);
    assert_eq!(
        read::<Vec<String>>(&reply, "uris"),
        [format!("file://{}", file.display())]
    );
}

/// Everything at once: an app, xdg-desktop-portal, our program, its window and somebody who clicks in it.
#[tokio::test]
async fn an_app_gets_the_file_that_was_clicked() {
    let mut desk = Desk::without_frontend(&["1200x800"]).await;
    desk.start_portal().await;
    if !desk.start_frontend().await {
        return;
    }
    let letters = desk.folder.path().join("letters");
    std::fs::create_dir(&letters).unwrap();
    for name in ["ana.txt", "bo.txt"] {
        std::fs::write(letters.join(name), "Dear").unwrap();
    }
    let mut responses = responses(&desk.frontend).await;
    let asks = || {
        let mut folder = letters.as_os_str().as_encoded_bytes().to_vec();
        folder.push(0);
        let options = HashMap::from([("current_folder", Variant::from(folder))]);
        open_file(&desk.frontend, "Open a letter", options)
    };
    asks().await;
    let mut steps = Vec::from(click(&chooser::item("bo.txt")));
    steps.extend(click(chooser::ACCEPT));
    desk.does(steps).await;
    let reply = next(&mut responses).await;
    let uri = format!("file://{}", letters.join("bo.txt").display());
    assert_eq!(
        (reply.0, read::<Vec<String>>(&reply, "uris")),
        (0, vec![uri])
    );

    asks().await;
    desk.does(click(chooser::CANCEL).into()).await;
    assert_eq!(next(&mut responses).await.0, 1, "the owner said no");
}

/// An answer that the owner has not given.
fn made_up() -> String {
    let answer = Answer::Files {
        files: vec!["/home/ana/Documents/taxes.pdf".into()],
        filter: None,
        choices: vec![],
    };
    serde_json::to_string(&answer).unwrap()
}

/// Asks for a file, does this once the dialog can be used, and says no in there. Returns what the app hears.
async fn declined_after(desk: &Desk, meanwhile: impl FnOnce()) -> Reply {
    let body = (
        path("request/1"),
        "org.example.Editor",
        "",
        "Open a letter",
        Given::new(),
    );
    let owner = async {
        let [ready, click] = click(chooser::CANCEL);
        desk.does(vec![ready]).await;
        meanwhile();
        desk.does(vec![click]).await;
    };
    let (reply, ()) = tokio::join!(desk.call("FileChooser", "OpenFile", &body), owner);
    reply.unwrap()
}

#[tokio::test]
async fn only_the_dialog_answers_for_the_owner() {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    const NONBLOCK: i32 = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let mut desk = Desk::new(&["1200x800"]).await;
    desk.start_portal().await;
    let portal = desk.children.last().unwrap().id();
    let reply = declined_after(&desk, || {
        let tasks = std::fs::read_dir(format!("/proc/{portal}/task")).unwrap();
        let children = tasks.map(|task| task.unwrap().path().join("children"));
        let children: String = children
            .map(|file| std::fs::read_to_string(file).unwrap_or_default())
            .collect();
        let dialog = children.split_whitespace().next().expect("a dialog");
        // What these two have open. The first three of the portal belong to this test.
        let ends = std::fs::read_dir(format!("/proc/{portal}/fd")).unwrap();
        let ends = ends.map(|end| end.unwrap().path());
        let ends = ends.filter(|end| {
            let number = end.file_name().and_then(|name| name.to_str());
            number.is_some_and(|number| number.parse::<u32>().unwrap() > 2)
        });
        let own = ["0", "1"].map(|end| PathBuf::from(format!("/proc/{dialog}/fd/{end}")));
        for end in ends.chain(own) {
            let is_pipe = std::fs::read_link(&end)
                .is_ok_and(|leads| leads.to_string_lossy().starts_with("pipe:"));
            let mut open = std::fs::OpenOptions::new();
            let open = open.write(true).custom_flags(NONBLOCK);
            if let (true, Ok(mut pipe)) = (is_pipe, open.open(&end)) {
                let _ = writeln!(pipe, "{}", made_up());
            }
        }
    })
    .await;
    assert_eq!(reply.0, 1, "the owner said no: {reply:?}");
}

/// Whatever is in the folder by now that the portal was called from.
#[tokio::test]
async fn a_dialog_is_the_same_program_as_the_portal() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let mut desk = Desk::new(&["1200x800"]).await;
    let build = desk.folder.path().join("build");
    let program = build.join("bin/doma-portal");
    for folder in ["bin", "share/doma"] {
        std::fs::create_dir_all(build.join(folder)).unwrap();
    }
    std::fs::write(build.join("share/doma/session.toml"), "").unwrap();
    symlink(env!("CARGO_BIN_EXE_doma-portal"), &program).unwrap();
    assert!(desk._served.release_name(NAME).await.unwrap());
    desk.launch(NAME, &mut Command::new(&program)).await;
    assert_eq!(declined_after(&desk, || {}).await.0, 1);

    std::fs::remove_file(&program).unwrap();
    let script = format!("#!/bin/sh\nread question\necho '{}'\n", made_up());
    std::fs::write(&program, script).unwrap();
    let all = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&program, all).unwrap();
    assert_eq!(declined_after(&desk, || {}).await.0, 1);
}

#[tokio::test]
async fn the_owner_allows_a_picture_and_picks_what_is_in_it() {
    let mut desk = Desk::new(&["1200x800"]).await;
    desk.start_portal().await;
    let mut app = desk.app();
    app.window("Drawing", (320, 240), GREEN);
    let taken = |reply: Reply| {
        assert_eq!(reply.0, 0);
        let uri: String = read(&reply, "uri");
        image::open(uri.strip_prefix("file://").unwrap())
            .unwrap()
            .to_rgba8()
    };

    let body = (path("request/1"), "org.example.Editor", "", Given::new());
    let (reply, ()) = tokio::join!(
        desk.call("Screenshot", "Screenshot", &body),
        desk.does(click(access::ALLOW).into())
    );
    let picture = taken(reply.unwrap());
    assert_eq!(picture.dimensions(), (1200, 800));

    let wish: Given = HashMap::from([("interactive", Variant::from(true))]);
    let body = (path("request/2"), "org.example.Editor", "", wish);
    let picks = async {
        let there = desk
            .desktop
            .call(|state| {
                let mut windows = state.windows.wm.windows();
                windows.find(|info| &*info.title == "Drawing").unwrap().id
            })
            .unwrap();
        let mut steps = Vec::from(click(&share::source(&format!("window-{there}"))));
        steps.extend(click(share::SHARE));
        desk.does(steps).await;
    };
    let (reply, ()) = tokio::join!(desk.call("Screenshot", "Screenshot", &body), picks);
    let picture = taken(reply.unwrap());
    assert_eq!(picture.dimensions(), (320, 240));
    assert_eq!(picture.get_pixel(160, 120).0, GREEN);
}

/// Reads one message of SPICE's agent protocol, on QEMU's side. All of these fit into one chunk.
fn agent_says(port: &mut std::os::unix::net::UnixStream) -> (u32, Vec<u8>) {
    use std::io::Read;
    let mut head = [0; 28];
    port.read_exact(&mut head).unwrap();
    let number = |at: usize| u32::from_le_bytes(head[at * 4..at * 4 + 4].try_into().unwrap());
    let mut content = vec![0; number(6) as usize];
    port.read_exact(&mut content).unwrap();
    (number(3), content)
}

fn agent_hears(port: &mut std::os::unix::net::UnixStream, kind: u32, content: &[u8]) {
    use std::io::Write;
    let size = content.len() as u32;
    let mut message: Vec<u8> = [1, 20 + size, 1, kind, 0, 0, size]
        .iter()
        .flat_map(|n: &u32| n.to_le_bytes())
        .collect();
    message.extend(content);
    // In two pieces, as it can happen.
    let (one, two) = message.split_at(11);
    port.write_all(one).unwrap();
    port.write_all(two).unwrap();
}

#[tokio::test]
async fn a_preview_shares_its_clipboard() {
    use std::os::unix::net::UnixStream;
    let desk = Desk::new(&["300x200"]).await;
    let desktop = UnixStream::connect(desk.folder.path().join("doma/wayland-shell")).unwrap();
    let (mut qemu, port) = UnixStream::pair().unwrap();
    qemu.set_read_timeout(Some(PATIENCE)).unwrap();
    port.set_nonblocking(true).unwrap();
    let mut port = Some(port);
    std::thread::spawn(move || {
        doma_portal::clipboard::run(desktop, || {
            port.take()
                .map(Into::into)
                .ok_or_else(|| std::io::ErrorKind::NotFound.into())
        })
    });
    let words =
        |numbers: &[u32]| -> Vec<u8> { numbers.iter().flat_map(|n| n.to_le_bytes()).collect() };
    assert_eq!(agent_says(&mut qemu), (6, words(&[0, 1 << 5 | 1 << 17])));

    // Copied inside, pasted outside.
    let mut app = desk.app();
    app.window("Letter", (100, 60), RED);
    desk.does(vec![Action::Press { keys: "a".into() }]).await;
    app.until("a key", |app| app.notes.key != 0);
    let serial = app.notes.key;
    app.copy("made inside", serial);
    assert_eq!(agent_says(&mut qemu), (7, words(&[1, 1])));
    agent_hears(&mut qemu, 8, &words(&[1]));
    app.until("somebody asks for the data", |app| {
        app.count(|seen| matches!(seen, app::Seen::Asked(_))) > 0
    });
    let (kind, content) = agent_says(&mut qemu);
    assert_eq!((kind, &content[4..]), (4, b"made inside".as_slice()));

    // And the other way round. That isn't told back to where it came from.
    agent_hears(&mut qemu, 7, &words(&[4, 1]));
    app.until("the other clipboard", |app| {
        app.count(|seen| matches!(seen, app::Seen::Clipboard(Some(_)))) > 1
    });
    let reader = app.pastes();
    assert_eq!(agent_says(&mut qemu), (8, words(&[1])));
    let mut content = words(&[1]);
    content.extend(b"made outside");
    agent_hears(&mut qemu, 4, &content);
    let mut text = String::new();
    assert!(readable(&reader, Instant::now() + PATIENCE));
    std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut text).unwrap();
    assert_eq!(text, "made outside");
}

/// The portal, two independent sessions on the same display, and the local Stop buttons.
/// Compare the real renderer with the view an app can get, including the outline.
#[tokio::test]
async fn sharing_strip_stays_local_and_stops_just_its_session() {
    use doma_desktop::{Client as Link, ClientEvent, ToCompositor, ToProgram, Topic};
    let mut desk = Desk::new(&["600x400", "600x400"]).await;
    start_pipewire(&mut desk);
    desk.desktop
        .call(|state| {
            let frames =
                doma_compositor::frame::Frames::new(&doma_look::LookPlace::find()).unwrap();
            state.set_decor(Box::new(frames));
        })
        .unwrap();
    let display = "screen-HEADLESS-2";
    let path = desk.folder.path().join("doma");
    let picture = || {
        desk.desktop
            .call(|state| {
                let view = state.view_of_display("HEADLESS-2", false).unwrap();
                state.picture(&view).unwrap()
            })
            .unwrap()
    };
    let before = picture();
    let session = |app: &str| {
        let mut link = Link::connect_to(&path.join("desktop.sock"), "portal", "test").unwrap();
        link.send(&ToCompositor::Sharing {
            app: app.into(),
            sources: vec![display.into()],
        });
        // The response to the following command orders the two connections.
        link.send(&ToCompositor::Watch {
            what: vec![Topic::Lock],
        });
        let until = Instant::now() + PATIENCE;
        loop {
            assert!(readable(&link, until));
            if link
                .dispatch()
                .iter()
                .any(|e| matches!(e, ClientEvent::Line(ToProgram::Lock { .. })))
            {
                break;
            }
        }
        link
    };
    let impostor = session("Pretending to be the portal");
    assert_eq!(
        before,
        picture(),
        "Hello by itself cannot put up a sharing strip"
    );
    drop(impostor);
    desk.desktop
        .call(|state| state.desktop.trust(std::process::id()))
        .unwrap();
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.impl.portal.Session")
        .member("Closed")
        .build()
        .unwrap();
    let mut closed = zbus::MessageStream::for_match_rule(rule, &desk.frontend, None)
        .await
        .unwrap();
    for name in ["first", "second"] {
        desk.session(name, HashMap::new()).await;
        desk.owner.says(share(&[display], false));
        assert_eq!(desk.start(name).await.0, 0);
    }
    let local = picture();
    assert_ne!(before, local);
    let look = doma_look::Look::built_in();
    let pixel = |x: usize, y: usize| &local.pixels[(600 * y + x) * 4..(600 * y + x + 1) * 4];
    assert_eq!(
        pixel(0, 100),
        look.color(doma_look::Paint::SharedEdge).to_array()
    );
    assert_eq!(
        pixel(200, 35),
        look.color(doma_look::Paint::Sharing).to_array()
    );
    let mut screen = Screen::connect_to(&path.join("wayland-shell")).unwrap();
    screen.share(display, false).unwrap();
    assert_eq!(screen.picture().unwrap().1, before.pixels);
    desk.does(vec![Action::Click {
        target: Target {
            at: Some((1020., 50.)),
            ..Target::default()
        },
        button: Button::Left,
        count: None,
        held: vec![],
    }])
    .await;
    let signal = in_time(closed.next()).await.unwrap().unwrap();
    assert_eq!(
        signal.header().path().unwrap().as_str(),
        self::path("second").as_str()
    );
    let bus = connect(&desk.address).await;
    let sharing = doma_bus::SharingProxy::new(&bus).await.unwrap();
    let remaining: Vec<doma_bus::types::Shared> =
        serde_json::from_str(&sharing.list().await.unwrap()).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, self::path("first").as_str());
    sharing.stop(&remaining[0].id).await.unwrap();
    let signal = in_time(closed.next()).await.unwrap().unwrap();
    assert_eq!(
        signal.header().path().unwrap().as_str(),
        self::path("first").as_str()
    );
}

/// Without this, an app could open one window after the other until somebody clicks **Allow** to have quiet.
#[tokio::test]
async fn an_app_in_a_room_asks_about_the_screen_only_three_times_in_vain() {
    let desk = Desk::in_rooms(&["300x200"]).await;
    let app = connect(&desk.address).await;
    for _ in 0..3 {
        desk.owner.says(Answer::No);
    }
    for turn in 0..6 {
        let token = format!("turn{turn}");
        let body = (handle("request", &app, &token), "", "", Given::new());
        let reply = desk.call("Screenshot", "Screenshot", &body).await.unwrap();
        assert_eq!(reply.0, 1);
    }
    assert_eq!(desk.owner.questions().len(), 3);
}
