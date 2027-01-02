//! A computer in a temporary folder: a message bus of its own, the real service, and stand-ins for the owner and the balloons.
//!
//! The service knows its callers by the program they run. So these tests start themselves again as `doma-room`, `doma-settings` or
//! `doma-portal`: a link to this very program with that name, which does what the test tells it, see [`act`].

use doma_bus::{ASK, Error, PERMISSIONS};
use doma_permissions::{
    Answer, App, Change, Everywhere, FirstStart, Kind, Level, Question, Request, Start, Started,
    Verdict,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
pub mod ends;
use ends::{Bus, Temporary};

/// Nothing here takes this long. It only ends a test that hangs.
pub const DEADLINE: Duration = Duration::from_secs(60);
const ACTS: &str = "DOMA_TEST_ACTS";

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    let done = tokio::time::timeout(DEADLINE, wait).await;
    done.unwrap_or_else(|_| panic!("never happened: {what}"))
}

pub struct Computer {
    bus: Bus,
    pub folder: Temporary,
    service: Option<Child>,
    pub connection: zbus::Connection,
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.kill();
    }
}

impl Computer {
    /// Without the service. No system is there, as on a new computer.
    pub async fn new() -> Computer {
        let folder = Temporary::new();
        let root = folder.path();
        for place in ["home", "run", "bin", "profiles", "data/applications"] {
            fs::create_dir_all(root.join(place)).unwrap();
        }
        link(
            Path::new(env!("CARGO_BIN_EXE_doma-permission-service")),
            &root.join("bin/doma-permission-service"),
        );
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            root.display()
        );
        fs::write(root.join("bus.conf"), config).unwrap();
        let bus = Bus::start(&root.join("bus.conf"), |_| {});
        let connection = connect(&bus.address).await;
        Computer {
            bus,
            folder,
            service: None,
            connection,
        }
    }

    pub async fn started() -> Computer {
        let mut computer = Computer::new().await;
        computer.start(&[]).await;
        computer
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    pub fn answers(&self, file: &str) -> PathBuf {
        self.path("home/.local/state/doma/permissions").join(file)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(self.path("bin").join(program));
        command
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .env("HOME", self.path("home"))
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("XDG_DATA_DIRS", self.path("data"))
            .env("DOMA_SCREEN", "test")
            .env_remove("DOMA_STATE")
            .env_remove("XDG_DATA_HOME");
        command
    }

    pub fn spawn(&mut self, args: &[&str]) {
        let mut service = self.command("doma-permission-service");
        self.service = Some(service.args(args).spawn().unwrap());
    }

    /// Starts the service, and returns once it has its name.
    pub async fn start(&mut self, args: &[&str]) {
        let mut args = args.to_vec();
        // On a computer that is busy, a test may take longer than the service usually waits.
        if !args.contains(&"--linger") {
            args.extend(["--linger", "300"]);
        }
        self.spawn(&args);
        self.until_there(true).await;
    }

    async fn until_there(&self, there: bool) {
        let dbus = zbus::fdo::DBusProxy::new(&self.connection).await.unwrap();
        let mut changes = dbus
            .receive_name_owner_changed_with_args(&[(0, PERMISSIONS.bus)])
            .await
            .unwrap();
        let name = || zbus::names::BusName::try_from(PERMISSIONS.bus).unwrap();
        while dbus.name_has_owner(name()).await.unwrap() != there {
            soon("the service", futures_util::StreamExt::next(&mut changes)).await;
        }
    }

    /// Without any chance to say something.
    pub fn kill(&mut self) {
        if let Some(mut service) = self.service.take() {
            let _ = service.kill();
            let _ = service.wait();
        }
    }

    /// Returns once it has ended itself.
    pub async fn has_ended(&mut self) {
        let mut service = self.service.take().unwrap();
        let ended = tokio::task::spawn_blocking(move || service.wait().unwrap());
        assert!(
            soon("the end of the service", ended)
                .await
                .unwrap()
                .success()
        );
    }

    pub async fn proxy(&self) -> doma_bus::PermissionsProxy<'static> {
        doma_bus::PermissionsProxy::new(&self.connection)
            .await
            .unwrap()
    }

    pub async fn app(&self, app: &str) -> App {
        serde_json::from_str(&self.proxy().await.app(app).await.unwrap()).unwrap()
    }

    /// A program with this name that the test can tell what to ask.
    pub async fn program(&self, name: &str) -> Program {
        let place = self.path("bin").join(name);
        if !place.exists() {
            link(&std::env::current_exe().unwrap(), &place);
        }
        let mut command = self.command(name);
        command
            .args(["acts", "--exact", "--nocapture"])
            .env(ACTS, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let waiting: Waiting = Arc::default();
        let (ready, is_ready) = oneshot::channel();
        waiting.lock().unwrap().insert(0, ready);
        let input = Mutex::new(child.stdin.take());
        let answers = Arc::clone(&waiting);
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let Some((_, said)) = line.split_once("@@ ") else {
                    continue;
                };
                let (id, answer): (u64, Value) = serde_json::from_str(said).unwrap();
                if let Some(waits) = answers.lock().unwrap().remove(&id) {
                    let _ = waits.send(answer);
                }
            }
            // Whoever still waits hears that there is no answer.
            answers.lock().unwrap().clear();
        });
        soon("the program", is_ready).await.unwrap();
        Program {
            pid: child.id(),
            child,
            input,
            waiting,
            last: AtomicU64::new(0),
        }
    }

    pub async fn room(&self) -> Program {
        self.program("doma-room").await
    }

    /// Changes something, as Control Panel does.
    pub async fn change(&self, app: &str, changes: &[Change]) -> Result<Value, String> {
        let settings = self.program("doma-settings").await;
        let changes = serde_json::to_string(changes).unwrap();
        settings.call("Change", &[app, &changes]).await
    }

    pub async fn set_everywhere(&self, everywhere: &Everywhere) {
        let settings = self.program("doma-settings").await;
        let everywhere = serde_json::to_string(everywhere).unwrap();
        settings
            .call("SetEverywhere", &[&everywhere])
            .await
            .unwrap();
    }

    /// An app that the owner has started before, with a question for everything.
    pub async fn knows(&self, app: &str) {
        let levels = Kind::ALL.map(|kind| Change::Level {
            kind,
            level: Level::Ask,
        });
        let changes = [&[Change::AllowListed][..], &levels].concat();
        self.change(app, &changes).await.unwrap();
        let path = self.answers(&format!("{app}.json"));
        assert!(path.exists());
    }
}

async fn connect(address: &str) -> zbus::Connection {
    let builder = zbus::connection::Builder::address(address);
    builder.build().await.unwrap()
}

/// The kernel names a program by the link it was started with.
fn link(from: &Path, to: &Path) {
    if fs::hard_link(from, to).is_err() {
        // `cp` writes it, because a program that this process has open for writing can't be started.
        assert!(
            Command::new("cp")
                .arg(from)
                .arg(to)
                .status()
                .unwrap()
                .success()
        );
    }
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// One of Doma's programs, as far as the service can tell.
pub struct Program {
    pub pid: u32,
    child: Child,
    input: Mutex<Option<ChildStdin>>,
    waiting: Waiting,
    last: AtomicU64,
}

impl Program {
    /// Calls a method. The error is the name of it. The question is on its way when this returns, and not only once somebody waits for
    /// the answer.
    pub fn ask(&self, method: &str, args: &[&str]) -> oneshot::Receiver<Value> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (waits, answer) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, waits);
        let line = json!([id, method, args]).to_string();
        let mut input = self.input.lock().unwrap();
        writeln!(input.as_mut().unwrap(), "{line}").unwrap();
        answer
    }

    pub async fn call(&self, method: &str, args: &[&str]) -> Result<Value, String> {
        outcome(self.ask(method, args)).await
    }

    pub fn starts(&self, start: &Start) -> oneshot::Receiver<Value> {
        self.ask("Start", &[&serde_json::to_string(start).unwrap()])
    }

    /// Starts an app that needs no window for that.
    pub async fn run(&self, app: &str) -> Started {
        let started = started(self.starts(&start(app))).await;
        assert!(started.start);
        started
    }

    pub fn wants(&self, run: &str, request: &Request) -> oneshot::Receiver<Value> {
        self.ask("Ask", &[run, &serde_json::to_string(request).unwrap()])
    }

    pub async fn used(&self, run: &str, requests: &[Request]) {
        let requests = serde_json::to_string(requests).unwrap();
        self.call("Used", &[run, &requests]).await.unwrap();
    }

    /// It ends, and with it its connection.
    pub fn ends(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn outcome(answer: oneshot::Receiver<Value>) -> Result<Value, String> {
    let answer = soon("an answer", answer)
        .await
        .expect("the program has ended");
    match answer.get("error") {
        Some(error) => Err(error.as_str().unwrap().into()),
        None => Ok(answer["ok"].clone()),
    }
}

pub async fn started(answer: oneshot::Receiver<Value>) -> Started {
    let answer = outcome(answer).await.unwrap();
    serde_json::from_str(answer.as_str().unwrap()).unwrap()
}

pub async fn verdict(answer: oneshot::Receiver<Value>) -> Verdict {
    let answer = outcome(answer).await.unwrap();
    serde_json::from_str(answer.as_str().unwrap()).unwrap()
}

pub fn start(app: &str) -> Start {
    Start {
        app: app.into(),
        name: app.to_uppercase(),
        ..Start::default()
    }
}

/// What a [`Program`] does: it reads lines with calls, makes them all at once, and writes down the answers. It ends with its input.
pub fn act() {
    if std::env::var_os(ACTS).is_none() {
        return;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let bus = zbus::Connection::session().await.unwrap();
        println!("@@ [0, null]");
        let (lines, mut calls) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let _ = lines.send(line);
            }
        });
        while let Some(line) = calls.recv().await {
            let (id, method, args): (u64, String, Vec<String>) =
                serde_json::from_str(&line).unwrap();
            let bus = bus.clone();
            tokio::spawn(async move {
                let to = (
                    Some(PERMISSIONS.bus),
                    PERMISSIONS.path,
                    Some(PERMISSIONS.interface),
                );
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let method = method.as_str();
                let answer = match args[..] {
                    [] => bus.call_method(to.0, to.1, to.2, method, &()).await,
                    [one] => bus.call_method(to.0, to.1, to.2, method, &(one,)).await,
                    [one, two] => bus.call_method(to.0, to.1, to.2, method, &(one, two)).await,
                    [run, request, deadline] if method == "AskUntil" => {
                        let deadline = deadline.parse::<u64>().unwrap();
                        bus.call_method(to.0, to.1, to.2, method, &(run, request, deadline))
                            .await
                    }
                    _ => panic!("no method has so many"),
                };
                let answer = match answer {
                    Ok(answer) => {
                        let body = answer.body();
                        let text = body.deserialize::<String>().map(Value::from);
                        let yes = || body.deserialize::<bool>().map(Value::from);
                        json!({"ok": text.or_else(|_| yes()).unwrap_or_default()})
                    }
                    Err(zbus::Error::MethodError(name, _, _)) => json!({"error": name.as_str()}),
                    Err(error) => json!({"error": error.to_string()}),
                };
                println!("@@ {}", json!([id, answer]));
            });
        }
    });
    std::process::exit(0);
}

/// Something that the owner sees.
pub enum Sees {
    Question(Question, oneshot::Sender<Answer>),
    FirstStart(FirstStart, oneshot::Sender<FirstStart>),
    /// The windows of this app went away by themselves.
    Gone(String),
    Balloon {
        title: String,
        text: String,
        address: String,
    },
}

/// Stands in for `doma-ask` and the balloons.
pub struct Owner {
    sees: mpsc::UnboundedReceiver<Sees>,
    _connection: zbus::Connection,
}

struct Windows(mpsc::UnboundedSender<Sees>);

#[zbus::interface(name = "os.doma.Ask1")]
impl Windows {
    async fn ask(&self, question: String) -> Result<String, Error> {
        let (click, clicked) = oneshot::channel();
        let question = serde_json::from_str(&question).unwrap();
        self.0.send(Sees::Question(question, click)).unwrap();
        // A test that lets go of it never answers.
        let Ok(answer) = clicked.await else {
            return std::future::pending().await;
        };
        Ok(serde_json::to_string(&answer).unwrap())
    }

    async fn first_start(&self, first: String) -> Result<String, Error> {
        let (click, clicked) = oneshot::channel();
        let first = serde_json::from_str(&first).unwrap();
        self.0.send(Sees::FirstStart(first, click)).unwrap();
        let Ok(answer) = clicked.await else {
            return std::future::pending().await;
        };
        Ok(serde_json::to_string(&answer).unwrap())
    }

    async fn gone(&self, app: String) {
        self.0.send(Sees::Gone(app)).unwrap();
    }
}

struct Balloons(mpsc::UnboundedSender<Sees>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Balloons {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        hints: HashMap<String, zbus::OwnedVariant>,
        _expires: i32,
    ) -> u32 {
        let address = hints["x-doma-address"].try_clone().unwrap();
        let address = String::try_from(address).unwrap();
        self.0
            .send(Sees::Balloon {
                title,
                text,
                address,
            })
            .unwrap();
        1
    }
}

impl Owner {
    pub async fn at(computer: &Computer) -> Owner {
        let (tell, sees) = mpsc::unbounded_channel();
        let connection = zbus::connection::Builder::address(computer.bus.address.as_str())
            .serve_at(ASK.path, Windows(tell.clone()))
            .serve_at("/org/freedesktop/Notifications", Balloons(tell))
            .name(ASK.bus)
            .name("org.freedesktop.Notifications")
            .build()
            .await
            .unwrap();
        Owner {
            sees,
            _connection: connection,
        }
    }

    pub async fn sees(&mut self) -> Sees {
        soon("something to see", self.sees.recv()).await.unwrap()
    }

    pub async fn question(&mut self) -> (Question, oneshot::Sender<Answer>) {
        match self.sees().await {
            Sees::Question(question, click) => (question, click),
            other => panic!("no question but {}", other.name()),
        }
    }

    pub async fn first_start(&mut self) -> (FirstStart, oneshot::Sender<FirstStart>) {
        match self.sees().await {
            Sees::FirstStart(first, click) => (first, click),
            other => panic!("no first start but {}", other.name()),
        }
    }

    pub async fn sees_go(&mut self, app: &str) {
        match self.sees().await {
            Sees::Gone(gone) => assert_eq!(gone, app),
            other => panic!("{} instead of nothing", other.name()),
        }
    }

    /// Whatever the service has begun until now would be here.
    pub fn sees_nothing(&mut self) {
        if let Ok(other) = self.sees.try_recv() {
            panic!("nobody asked for {}", other.name());
        }
    }
}

impl Sees {
    fn name(&self) -> String {
        match self {
            Sees::Question(question, _) => format!("the question {question:?}"),
            Sees::FirstStart(first, _) => format!("the first start of {}", first.app),
            Sees::Gone(app) => format!("the end of the windows of {app}"),
            Sees::Balloon { title, .. } => format!("the balloon \"{title}\""),
        }
    }
}
