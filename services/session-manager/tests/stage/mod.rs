//! A stage for the real session manager: a store with builds in it, whose programs are played by this test program, and a
//! private message bus with a made-up logind and systemd. Nothing in here can reach the computer it runs on.

pub mod fake;

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use zbus::OwnedObjectPath;

/// Long enough for a busy computer. Nothing waits for it unless a test fails.
const DEADLINE: Duration = Duration::from_secs(20);

/// Something that a part or a made-up service reports.
#[derive(Debug, Clone)]
pub struct Heard {
    pub who: String,
    pub build: String,
    pub pid: u32,
    pub what: String,
    pub data: Value,
}

impl Heard {
    /// The argument after this option.
    pub fn option(&self, name: &str) -> Option<&str> {
        let arguments = self.data["args"].as_array()?;
        let at = arguments.iter().position(|a| a == name)?;
        arguments.get(at + 1)?.as_str()
    }

    pub fn has(&self, argument: &str) -> bool {
        self.data["args"]
            .as_array()
            .is_some_and(|all| all.iter().any(|a| a == argument))
    }

    pub fn env(&self, name: &str) -> &str {
        self.data["env"][name].as_str().unwrap_or_default()
    }
}

type Orders = Arc<Mutex<HashMap<u32, mpsc::UnboundedSender<Value>>>>;

pub struct Stage {
    pub root: PathBuf,
    pub bus: zbus::Connection,
    heard: mpsc::UnboundedReceiver<Heard>,
    /// What nobody has waited for yet.
    backlog: Vec<Heard>,
    orders: Orders,
    pub manager: Option<Child>,
    pub world: World,
    /// How many seconds there are to answer when the battery is nearly empty. `None`: a minute.
    pub answer_within: Option<u32>,
    _daemon: Child,
    _folder: tempfile::TempDir,
    /// The session managers of the builds. Links to one file, because it is a large one.
    managers: tempfile::TempDir,
}

/// What, who, why, mode, user and process, as logind lists them.
pub type Inhibitor = (String, String, String, String, u32, u32);

/// What the made-up services answer.
#[derive(Clone, Default)]
pub struct World {
    pub inhibitors: Arc<Mutex<Vec<Inhibitor>>>,
    pub systemd: Arc<Mutex<Vec<String>>>,
    /// The other ends of the inhibitors that the session holds, by what they delay.
    pub delays: Arc<Mutex<HashMap<String, OwnedFd>>>,
    /// The computer is about to sleep, and logind has said so.
    pub sleeps: Arc<Mutex<bool>>,
    /// What logind lets nobody do at the moment, see [`Stage::block`].
    pub blocked: Arc<Mutex<String>>,
    /// See [`Stage::plug`].
    pub on_battery: Arc<Mutex<bool>>,
    /// It has no battery at all. Only before the sign-in.
    pub no_battery: Arc<Mutex<bool>>,
    /// See [`Stage::battery`].
    pub percent: Arc<Mutex<f64>>,
    /// How fast the computer is, in the words of power-profiles-daemon.
    pub mode: Arc<Mutex<String>>,
}

pub const PARTS: &[&str] = &[
    "profile-service",
    "app-proxy",
    "compositor",
    "lock",
    "taskbar",
    "explorer",
    "settings",
    "welcome",
    "greeter",
];

impl Stage {
    /// An empty stage, with the bus running.
    pub async fn new() -> Stage {
        // Told apart from the tests by its environment. A fake that opened a stage could start more and more of them.
        assert!(
            std::env::var_os("FAKE_NAME").is_none(),
            "a fake part must not run tests"
        );
        let folder = tempfile::Builder::new().prefix("sm").tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for name in ["run", "home", "store", "services", "system/doma"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();

        let (tell, heard) = mpsc::unbounded_channel();
        let orders = Orders::default();
        let hub = UnixListener::bind(root.join("hub")).unwrap();
        tokio::spawn(listen(hub, tell.clone(), orders.clone()));

        let address = format!("unix:path={}", root.join("bus").display());
        std::fs::write(
            root.join("bus.conf"),
            format!(
                "<busconfig><type>session</type><listen>{address}</listen><servicedir>{}</servicedir>\
                 <policy context=\"default\"><allow send_destination=\"*\"/><allow receive_sender=\"*\"/>\
                 <allow own=\"*\"/></policy></busconfig>",
                root.join("services").display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", root.join("bus.conf").display()))
            .args(["--nofork", "--print-address"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("these tests need dbus-daemon");
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .await
            .unwrap();

        let world = World::default();
        *world.percent.lock().unwrap() = 80.0;
        *world.mode.lock().unwrap() = "balanced".into();
        let bus = zbus::connection::Builder::address(address.as_str())
            .serve_at(
                "/org/freedesktop/systemd1",
                Systemd {
                    tell: tell.clone(),
                    world: world.clone(),
                },
            )
            .serve_at(
                "/org/freedesktop/login1",
                Login {
                    tell: tell.clone(),
                    world: world.clone(),
                },
            )
            .serve_at(
                "/org/freedesktop/login1/session/_31",
                LoginSession { tell: tell.clone() },
            )
            .serve_at(
                "/org/freedesktop/timedate1",
                Timedate { tell: tell.clone() },
            )
            .serve_at("/org/freedesktop/UPower", Upower(world.clone()))
            .serve_at(
                "/org/freedesktop/UPower/devices/DisplayDevice",
                Batteries(world.clone()),
            )
            .serve_at(
                "/org/freedesktop/UPower/devices/battery_BAT0",
                Battery {
                    tell: tell.clone(),
                    limited: false,
                },
            )
            .serve_at(
                "/org/freedesktop/UPower/PowerProfiles",
                Profiles {
                    tell: tell.clone(),
                    world: world.clone(),
                },
            )
            .name("org.freedesktop.UPower.PowerProfiles")
            .serve_at("/org/freedesktop/Notifications", Notifications { tell })
            .name("org.freedesktop.UPower")
            .name("org.freedesktop.systemd1")
            .name("org.freedesktop.login1")
            .name("org.freedesktop.timedate1")
            .name("org.freedesktop.Notifications")
            .build()
            .await
            .unwrap();
        Stage {
            root,
            bus,
            heard,
            backlog: Vec::new(),
            orders,
            manager: None,
            world,
            answer_within: None,
            _daemon: daemon,
            _folder: folder,
            managers: tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Makes a build with these parts and a session manager of its own. `part=behaviour` says what a part does, see [`fake`].
    pub fn build(&self, name: &str, parts: &[&str]) -> PathBuf {
        let build = self.path("store").join(name);
        std::fs::create_dir_all(build.join("bin")).unwrap();
        for part in parts {
            let (part, does) = part.split_once('=').unwrap_or((part, ""));
            let program = build.join("bin").join(format!("doma-{part}"));
            self.program(&program, part, name, does);
        }
        let manager = self.managers.path().join(name).join("doma-session-manager");
        if !manager.exists() {
            std::fs::create_dir_all(manager.parent().unwrap()).unwrap();
            std::fs::hard_link(env!("CARGO_BIN_EXE_doma-session-manager"), &manager).unwrap();
            // A link, as in the package.
            std::os::unix::fs::symlink(manager, build.join("bin/doma-session-manager")).unwrap();
        }
        build
    }

    /// Gives a build another session manager: a script.
    pub fn manager_of(&self, build: &str, script: &str) {
        let program = self
            .path("store")
            .join(build)
            .join("bin/doma-session-manager");
        let new = program.with_extension("new");
        std::fs::write(&new, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(new, program).unwrap();
    }

    /// Lets the session manager of a build wait when it takes over: see [`Stage::between`].
    pub fn manager_waits(&self, build: &str) {
        let real = self.managers.path().join(build);
        let (is, go) = (self.path("between"), self.path("go-on"));
        for pipe in [&is, &go] {
            let made = std::process::Command::new("mkfifo").arg(pipe).status();
            assert!(made.unwrap().success());
        }
        let script = format!(
            "[ $# -gt 2 ] || {{ echo > {}; read -r _ < {}; }}\nexec {}/doma-session-manager \"$@\"",
            is.display(),
            go.display(),
            real.display()
        );
        self.manager_of(build, &script);
    }

    /// Waits for the moment in which the old session manager is gone and the new one hasn't begun. Call the result to go on.
    pub async fn between(&self) -> impl FnOnce() + use<> {
        let (is, go) = (self.path("between"), self.path("go-on"));
        let reached = tokio::task::spawn_blocking(move || std::fs::read(is).unwrap());
        if tokio::time::timeout(DEADLINE, reached).await.is_err() {
            self.fail("no session manager has taken over");
        }
        move || std::fs::write(go, "\n").unwrap()
    }

    /// The programs that the session manager has started, by process ID, with the state of each.
    pub fn children(&self) -> Vec<(u32, char)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir("/proc").unwrap().flatten() {
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            // `12 (name) S 11 …`, and a name can have anything in it.
            let mut rest = stat.rsplit(") ").next().unwrap().split(' ');
            let state = rest.next().unwrap().chars().next().unwrap();
            if rest.next().and_then(|parent| parent.parse().ok()) == Some(self.pid()) {
                let pid = entry.file_name().to_str().unwrap().parse().unwrap();
                found.push((pid, state));
            }
        }
        found
    }

    /// The build whose session manager is running.
    pub fn manager_from(&self) -> String {
        let program = std::fs::read_link(format!("/proc/{}/exe", self.pid())).unwrap();
        let folder = program.parent().unwrap().file_name().unwrap();
        folder.to_string_lossy().into_owned()
    }

    /// A program that is played by [`fake::run`].
    pub fn program(&self, path: &Path, name: &str, build: &str, does: &str) {
        let me = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\n\
             FAKE_ARGS=$(for a in \"$@\"; do printf '%s\\n' \"$a\"; done)\n\
             export FAKE_ARGS FAKE_NAME='{name}' FAKE_BUILD='{build}' FAKE_DOES='{does}' FAKE_ROOT='{}'\n\
             exec '{}' --exact fake_part --ignored --nocapture >/dev/null\n",
            self.root.display(),
            me.display()
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Another thread could be starting a program right now, and would inherit a file that is open for writing.
        let new = path.with_extension("new");
        std::fs::write(&new, script).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(new, path).unwrap();
    }

    /// Gives a build a `session.toml` that differs from the usual one: every `(old, new)` is replaced.
    pub fn describe(&self, build: &str, changes: &[(&str, &str)]) {
        let mut text = include_str!("../../session.toml").to_owned();
        for (old, new) in changes {
            assert!(text.contains(old), "{old}");
            text = text.replace(old, new);
        }
        let folder = self.path("store").join(build).join("share/doma");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("session.toml"), text).unwrap();
    }

    /// What the profile service answers.
    pub fn setup(&self, setup: Value) {
        // As a whole: the service may be reading it right now, and an empty one says that the night light is off.
        let new = self.path("setup.new");
        std::fs::write(&new, setup.to_string()).unwrap();
        std::fs::rename(new, self.path("setup.json")).unwrap();
    }

    fn command(&self, build: &str) -> Command {
        let address = format!("unix:path={}", self.path("bus").display());
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("log"))
            .unwrap();
        let mut own = self
            .path("store")
            .join(build)
            .join("bin/doma-session-manager");
        if !own.exists() {
            own = env!("CARGO_BIN_EXE_doma-session-manager").into();
        }
        let mut command = Command::new(own);
        command
            // Nothing of the owner's session gets in, above all not the address of a bus.
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("HOME", self.path("home"))
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("XDG_DATA_DIRS", self.path("share"))
            .env("XDG_SESSION_ID", "1")
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
            .env("NOTIFY_SOCKET", "/nobody/should/get/this")
            .envs(
                self.answer_within
                    .map(|seconds| ("DOMA_LOW_BATTERY_SECONDS", seconds.to_string())),
            )
            .arg("--build")
            .arg(self.path("store").join(build))
            .arg("--system")
            .arg(self.path("system"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(log)
            .kill_on_drop(true);
        command
    }

    /// As a developer starts it, from inside another desktop.
    pub fn command_in_a_window(&self, build: &str) -> Command {
        let mut command = self.command(build);
        command
            .env("WAYLAND_DISPLAY", "outer-0")
            .env("DISPLAY", ":99");
        command
    }

    /// Starts the session of somebody who signed in.
    pub async fn sign_in(&mut self, build: &str) {
        self.start(build, &["--store", self.path("store").to_str().unwrap()])
            .await;
    }

    pub async fn start(&mut self, build: &str, arguments: &[&str]) {
        let child = self.command(build).args(arguments).spawn().unwrap();
        self.manager = Some(child);
    }

    /// Runs it to its end, and returns whether it was content and what it wrote.
    pub async fn run(&self, build: &str, arguments: &[&str]) -> (bool, String) {
        let output = self
            .command(build)
            .args(arguments)
            .stderr(std::process::Stdio::piped())
            .output();
        let output = tokio::time::timeout(DEADLINE, output)
            .await
            .expect("it didn't end")
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// Waits until the session manager has ended. Returns whether it was content.
    pub async fn ended(&mut self) -> bool {
        let mut manager = self.manager.take().unwrap();
        match tokio::time::timeout(DEADLINE, manager.wait()).await {
            Ok(status) => status.unwrap().success(),
            Err(_) => self.fail("the session manager didn't end"),
        }
    }

    pub fn pid(&self) -> u32 {
        self.manager.as_ref().unwrap().id().unwrap()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.path("log")).unwrap_or_default()
    }

    fn fail(&self, why: &str) -> ! {
        let mut text = format!("{why}\n--- what nobody waited for\n");
        for heard in &self.backlog {
            let data = heard.data.to_string();
            let short: String = data.chars().take(160).collect();
            let _ = writeln!(
                text,
                "{}/{} {}: {short}",
                heard.build, heard.who, heard.what
            );
        }
        let _ = write!(text, "--- log\n{}", self.log());
        panic!("{text}");
    }

    /// Waits for the first report that fits, and takes it.
    pub async fn find(&mut self, what: &str, fits: impl Fn(&Heard) -> bool) -> Heard {
        let deadline = tokio::time::Instant::now() + DEADLINE;
        loop {
            if let Some(at) = self.backlog.iter().position(&fits) {
                return self.backlog.remove(at);
            }
            match tokio::time::timeout_at(deadline, self.heard.recv()).await {
                Ok(Some(heard)) => self.backlog.push(heard),
                _ => self.fail(&format!("waited in vain for {what}")),
            }
        }
    }

    pub async fn wait(&mut self, who: &str, what: &str) -> Heard {
        self.find(&format!("{who}: {what}"), |h| {
            h.who == who && h.what == what
        })
        .await
    }

    pub async fn started(&mut self, who: &str) -> Heard {
        self.wait(who, "started").await
    }

    /// Whether something like this has been reported by now and nobody has taken it.
    pub fn has_heard(&mut self, fits: impl Fn(&Heard) -> bool) -> bool {
        while let Ok(heard) = self.heard.try_recv() {
            self.backlog.push(heard);
        }
        self.backlog.iter().any(fits)
    }

    /// Everything that has been reported so far and not taken, in order.
    pub fn rest(&mut self) -> Vec<Heard> {
        while let Ok(heard) = self.heard.try_recv() {
            self.backlog.push(heard);
        }
        std::mem::take(&mut self.backlog)
    }

    /// Tells a fake part to do something.
    pub fn order(&self, part: &Heard, order: Value) {
        let orders = self.orders.lock().unwrap();
        orders[&part.pid].send(order).unwrap();
    }

    /// Another program holds something up in logind, or nobody does any more.
    pub async fn block(&self, what: &str) {
        *self.world.blocked.lock().unwrap() = what.into();
        let server = self.bus.object_server();
        let login = server.interface::<_, Login>("/org/freedesktop/login1");
        let login = login.await.unwrap();
        let changed = login.get().await;
        changed
            .block_inhibited_changed(login.signal_emitter())
            .await
            .unwrap();
    }

    /// A computer that has to be plugged in all the time. Only before the sign-in.
    pub fn has_no_battery(&self) {
        *self.world.no_battery.lock().unwrap() = true;
    }

    /// Puts the plug in, or takes it out.
    pub async fn plug(&self, plugged_in: bool) {
        *self.world.on_battery.lock().unwrap() = !plugged_in;
        let server = self.bus.object_server();
        let upower = server.interface::<_, Upower>("/org/freedesktop/UPower");
        let upower = upower.await.unwrap();
        let changed = upower.get().await;
        changed
            .on_battery_changed(upower.signal_emitter())
            .await
            .unwrap();
    }

    /// How full the battery is.
    pub async fn battery(&self, percent: f64) {
        *self.world.percent.lock().unwrap() = percent;
        let server = self.bus.object_server();
        let all = server.interface::<_, Batteries>("/org/freedesktop/UPower/devices/DisplayDevice");
        let all = all.await.unwrap();
        let changed = all.get().await;
        changed
            .percentage_changed(all.signal_emitter())
            .await
            .unwrap();
    }

    /// The compositor says something to the session manager.
    pub fn say(&self, compositor: &Heard, line: Value) {
        self.order(compositor, json!({"say": line}));
    }

    pub async fn session(&self) -> doma_bus::SessionProxy<'static> {
        self.named(doma_bus::SESSION.bus).await;
        doma_bus::SessionProxy::new(&self.bus).await.unwrap()
    }

    /// Waits until somebody has this name on the bus.
    pub async fn named(&self, name: &str) {
        let bus = zbus::fdo::DBusProxy::new(&self.bus).await.unwrap();
        let mut changes = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        while !bus.name_has_owner(name.try_into().unwrap()).await.unwrap() {
            use futures_util::StreamExt;
            if tokio::time::timeout(DEADLINE, changes.next())
                .await
                .is_err()
            {
                self.fail(&format!("nobody is {name} on the bus"));
            }
        }
    }

    pub async fn parts(&self) -> HashMap<String, doma_bus::types::Part> {
        let json = self.session().await.parts().await.unwrap();
        serde_json::from_str::<Vec<doma_bus::types::Part>>(&json)
            .unwrap()
            .into_iter()
            .map(|part| (part.name.clone(), part))
            .collect()
    }

    /// Waits until a part runs, as the bus tells it.
    pub async fn running(&self, name: &str) -> doma_bus::types::Part {
        use futures_util::StreamExt;
        let session = self.session().await;
        let mut changes = session.receive_part_changed().await.unwrap();
        loop {
            if let Some(part) = self.parts().await.remove(name)
                && part.state == "running"
            {
                return part;
            }
            if tokio::time::timeout(DEADLINE, changes.next())
                .await
                .is_err()
            {
                self.fail(&format!("{name} doesn't run"));
            }
        }
    }

    /// Connects like a third-party app.
    pub async fn app(&self) -> App {
        self.connect("run/wayland-doma-0").await
    }

    pub async fn connect(&self, socket: &str) -> App {
        let stream = UnixStream::connect(self.path(socket)).await.unwrap();
        App {
            stream: BufReader::new(stream),
        }
    }

    /// Waits until the session has let go of what delays this.
    /// Waits until the session doesn't hold this any more.
    pub async fn let_go(&self, what: &str) {
        let fd = self
            .world
            .delays
            .lock()
            .unwrap()
            .remove(what)
            .expect("nothing delays this");
        let mut end = tokio::net::unix::pipe::Receiver::from_owned_fd(fd).unwrap();
        let mut buffer = [0; 1];
        let read = tokio::time::timeout(DEADLINE, end.read(&mut buffer)).await;
        assert_eq!(read.expect("it still holds on").unwrap(), 0);
    }

    pub fn delays(&self, what: &str) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let delays = self.world.delays.lock().unwrap();
        let Some(fd) = delays.get(what) else {
            return false;
        };
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&now)).unwrap() == 0
    }
}

/// The connection of a third-party app.
pub struct App {
    stream: BufReader<UnixStream>,
}

impl App {
    /// Says something and returns the answer: who took it.
    pub async fn talk(&mut self) -> String {
        self.write("hello").await;
        self.read().await
    }

    pub async fn write(&mut self, line: &str) {
        let line = format!("{line}\n");
        self.stream
            .get_mut()
            .write_all(line.as_bytes())
            .await
            .unwrap();
    }

    pub async fn read(&mut self) -> String {
        let mut line = String::new();
        tokio::time::timeout(DEADLINE, self.stream.read_line(&mut line))
            .await
            .expect("nobody answers the app")
            .unwrap();
        line.trim().to_owned()
    }
}

/// Collects the reports of all fake parts.
async fn listen(hub: UnixListener, tell: mpsc::UnboundedSender<Heard>, orders: Orders) {
    while let Ok((stream, _)) = hub.accept().await {
        let (tell, orders) = (tell.clone(), orders.clone());
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut lines = BufReader::new(read).lines();
            let Ok(Some(first)) = lines.next_line().await else {
                return;
            };
            let first: Value = serde_json::from_str(&first).unwrap();
            let heard = |what: &str, data: Value| Heard {
                who: first["name"].as_str().unwrap().into(),
                build: first["build"].as_str().unwrap().into(),
                pid: first["pid"].as_u64().unwrap() as u32,
                what: what.into(),
                data,
            };
            let (order, mut waiting) = mpsc::unbounded_channel::<Value>();
            orders
                .lock()
                .unwrap()
                .insert(heard("", Value::Null).pid, order);
            tokio::spawn(async move {
                while let Some(order) = waiting.recv().await {
                    let _ = write.write_all(format!("{order}\n").as_bytes()).await;
                }
            });
            let _ = tell.send(heard("started", first.clone()));
            while let Ok(Some(line)) = lines.next_line().await {
                let data: Value = serde_json::from_str(&line).unwrap();
                let _ = tell.send(heard(data["what"].as_str().unwrap(), data.clone()));
            }
            let _ = tell.send(heard("gone", Value::Null));
        });
    }
}

fn report(tell: &mpsc::UnboundedSender<Heard>, who: &str, what: &str, data: Value) {
    let _ = tell.send(Heard {
        who: who.into(),
        build: String::new(),
        pid: 0,
        what: what.into(),
        data,
    });
}

struct Systemd {
    tell: mpsc::UnboundedSender<Heard>,
    world: World,
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    #[zbus(property)]
    fn environment(&self) -> Vec<String> {
        self.world.systemd.lock().unwrap().clone()
    }

    fn set_environment(&self, assignments: Vec<String>) {
        let mut now = self.world.systemd.lock().unwrap();
        for new in assignments {
            let name = format!("{}=", new.split_once('=').unwrap().0);
            now.retain(|old| !old.starts_with(&name));
            now.push(new);
        }
        report(&self.tell, "systemd", "environment", json!(*now));
    }

    fn unset_and_set_environment(&self, names: Vec<String>, assignments: Vec<String>) {
        self.world.systemd.lock().unwrap().retain(|old| {
            !names
                .iter()
                .any(|name| old.split_once('=').unwrap().0 == name)
        });
        self.set_environment(assignments);
    }

    fn start_unit(&self, name: String, _mode: String) -> OwnedObjectPath {
        report(&self.tell, "systemd", "start", json!(name));
        OwnedObjectPath::try_from("/job/1").unwrap()
    }

    fn stop_unit(&self, name: String, _mode: String) -> OwnedObjectPath {
        report(&self.tell, "systemd", "stop", json!(name));
        OwnedObjectPath::try_from("/job/2").unwrap()
    }

    async fn start_transient_unit(
        &self,
        name: String,
        _mode: String,
        properties: Vec<(String, zbus::OwnedVariant)>,
        _aux: Vec<(String, Vec<(String, zbus::OwnedVariant)>)>,
        #[zbus(signal_emitter)] signals: zbus::object_server::SignalEmitter<'_>,
    ) -> OwnedObjectPath {
        let names: Vec<_> = properties.iter().map(|(name, _)| name).collect();
        report(
            &self.tell,
            "systemd",
            "scope",
            json!({"name": name, "properties": names}),
        );
        let job = OwnedObjectPath::try_from("/job/3").unwrap();
        let done = Systemd::job_removed(&signals, 3, job.clone(), name, "done".into());
        done.await.unwrap();
        job
    }

    fn subscribe(&self) {}

    #[zbus(signal)]
    async fn job_removed(
        signals: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        job: OwnedObjectPath,
        unit: String,
        result: String,
    ) -> zbus::Result<()>;
}

struct Upower(World);

#[zbus::interface(name = "org.freedesktop.UPower")]
impl Upower {
    #[zbus(property)]
    fn on_battery(&self) -> bool {
        *self.0.on_battery.lock().unwrap()
    }

    #[zbus(property)]
    fn lid_is_present(&self) -> bool {
        true
    }

    fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
        let there = !*self.0.no_battery.lock().unwrap();
        let path = "/org/freedesktop/UPower/devices/battery_BAT0";
        let path = there.then(|| OwnedObjectPath::try_from(path).unwrap());
        path.into_iter().collect()
    }
}

struct Batteries(World);

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl Batteries {
    #[zbus(property)]
    fn is_present(&self) -> bool {
        !*self.0.no_battery.lock().unwrap()
    }

    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn percentage(&self) -> f64 {
        *self.0.percent.lock().unwrap()
    }
}

/// The only one. It can stop charging at 80%.
struct Battery {
    tell: mpsc::UnboundedSender<Heard>,
    limited: bool,
}

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl Battery {
    #[zbus(property)]
    fn native_path(&self) -> &str {
        "BAT0"
    }

    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn power_supply(&self) -> bool {
        true
    }

    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn percentage(&self) -> f64 {
        50.0
    }

    #[zbus(property)]
    fn charge_threshold_supported(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn charge_threshold_enabled(&self) -> bool {
        self.limited
    }

    #[zbus(property)]
    fn charge_end_threshold(&self) -> u32 {
        80
    }

    async fn enable_charge_threshold(
        &mut self,
        on: bool,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        report(&self.tell, "upower", "limit", json!(on));
        self.limited = on;
        self.charge_threshold_enabled_changed(&emitter)
            .await
            .unwrap();
    }
}

struct Profiles {
    tell: mpsc::UnboundedSender<Heard>,
    world: World,
}

#[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl Profiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.world.mode.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn set_active_profile(&self, name: String) {
        report(&self.tell, "modes", "runs", json!(name));
        *self.world.mode.lock().unwrap() = name;
    }

    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, zbus::OwnedVariant>> {
        let one = |name: &str| {
            let text = |text: &str| zbus::Variant::from(text.to_owned()).try_into().unwrap();
            HashMap::from([
                ("Profile".into(), text(name)),
                ("CpuDriver".into(), text("intel_pstate")),
            ])
        };
        ["power-saver", "balanced"].map(one).into()
    }
}

struct Login {
    tell: mpsc::UnboundedSender<Heard>,
    world: World,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    #[zbus(property)]
    fn block_inhibited(&self) -> String {
        self.world.blocked.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        *self.world.sleeps.lock().unwrap()
    }

    #[zbus(property)]
    fn preparing_for_shutdown(&self) -> bool {
        false
    }

    fn can_reboot(&self) -> String {
        "yes".into()
    }

    fn can_power_off(&self) -> String {
        "yes".into()
    }

    fn can_suspend(&self) -> String {
        "yes".into()
    }

    fn list_inhibitors(&self) -> Vec<Inhibitor> {
        self.world.inhibitors.lock().unwrap().clone()
    }

    fn inhibit(&self, what: String, who: String, why: String, mode: String) -> zbus::OwnedFd {
        let (read, write) = std::io::pipe().unwrap();
        self.world
            .delays
            .lock()
            .unwrap()
            .insert(what.clone(), read.into());
        report(
            &self.tell,
            "logind",
            "inhibit",
            json!([what, who, why, mode]),
        );
        OwnedFd::from(write).into()
    }

    fn get_session(&self, id: String) -> OwnedObjectPath {
        assert_eq!(id, "1");
        OwnedObjectPath::try_from("/org/freedesktop/login1/session/_31").unwrap()
    }

    fn reboot(&self, _interactive: bool) {
        report(&self.tell, "logind", "reboot", Value::Null);
    }

    fn power_off(&self, _interactive: bool) {
        report(&self.tell, "logind", "power-off", Value::Null);
    }

    fn power_off_with_flags(&self, flags: u64) {
        report(&self.tell, "logind", "power-off", json!(flags));
    }

    fn suspend(&self, _interactive: bool) {
        report(&self.tell, "logind", "suspend", Value::Null);
    }

    fn suspend_with_flags(&self, flags: u64) {
        report(&self.tell, "logind", "suspend", json!(flags));
    }
}

struct LoginSession {
    tell: mpsc::UnboundedSender<Heard>,
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LoginSession {
    fn set_locked_hint(&self, locked: bool) {
        report(&self.tell, "logind", "locked-hint", json!(locked));
    }

    fn set_idle_hint(&self, idle: bool) {
        report(&self.tell, "logind", "idle-hint", json!(idle));
    }
}

struct Timedate {
    tell: mpsc::UnboundedSender<Heard>,
}

#[zbus::interface(name = "org.freedesktop.timedate1")]
impl Timedate {
    /// Only heard. What this computer has in `/etc/localtime` stays.
    fn set_timezone(&self, name: String, _interactive: bool) {
        report(&self.tell, "timedated", "time-zone", json!(name));
    }
}

struct Notifications {
    tell: mpsc::UnboundedSender<Heard>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        _hints: HashMap<String, zbus::OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        report(
            &self.tell,
            "notifications",
            "notify",
            json!(format!("{summary}: {body}")),
        );
        1
    }
}
