//! A computer for a room: a message bus, a permission service that says what the test wants, and an owner with a home folder.

#![allow(dead_code)]

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

use doma_permissions::{App, Everywhere, Request, Start, Started, Verdict};
use ends::{Bus, Temporary};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

pub const WITHIN: Duration = Duration::from_secs(60);

/// What the service has and heard.
#[derive(Default)]
pub struct Said {
    pub app: App,
    pub everywhere: Everywhere,
    /// The owner clicks **Cancel** at the first start.
    pub cancel: bool,
    pub started: Vec<Start>,
    pub asked: Vec<Request>,
    pub chosen: Vec<String>,
    /// What the owner answers to every question.
    pub answer: Option<Verdict>,
}

struct Service(Arc<Mutex<Said>>);

#[zbus::interface(name = "os.doma.Permissions1")]
impl Service {
    fn start(&self, start: &str) -> String {
        let mut said = self.0.lock().unwrap();
        let start: Start = serde_json::from_str(start).unwrap();
        let app = App {
            app: start.app.clone(),
            ..said.app.clone()
        };
        said.started.push(start);
        let started = Started {
            start: !said.cancel,
            run: "1".into(),
            app,
            everywhere: said.everywhere.clone(),
        };
        serde_json::to_string(&started).unwrap()
    }

    fn app(&self, _app: &str) -> String {
        serde_json::to_string(&self.0.lock().unwrap().app).unwrap()
    }

    fn everywhere(&self) -> String {
        serde_json::to_string(&self.0.lock().unwrap().everywhere).unwrap()
    }

    fn ask(&self, _run: &str, request: &str) -> String {
        let mut said = self.0.lock().unwrap();
        said.asked.push(serde_json::from_str(request).unwrap());
        serde_json::to_string(&said.answer.unwrap_or(Verdict::No)).unwrap()
    }

    fn chosen(&self, _run: &str, files: &str) {
        self.0.lock().unwrap().chosen.push(files.into());
    }

    fn used(&self, _run: &str, _requests: &str) {}

    #[zbus(signal)]
    async fn permissions_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        app: &str,
    ) -> zbus::Result<()>;
}

pub struct Computer {
    folder: Temporary,
    pub bus: Bus,
    pub said: Arc<Mutex<Said>>,
    _service: zbus::Connection,
}

/// Every connection may do everything, as on the bus of a session.
const CONFIG: &str = r#"<busconfig><type>session</type><listen>unix:path=PLACE/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>"#;

impl Computer {
    /// `None`, and a line that says so, where no room can be made: in a build of Nix, and in some containers.
    pub async fn new() -> Option<Computer> {
        let devices = ["/dev/net/tun", "/dev/fuse", "/nix/var/nix"];
        let missing = devices.iter().find(|path| !Path::new(path).exists());
        let namespaces = std::process::Command::new("unshare")
            .args(["--user", "--net", "true"])
            .stderr(Stdio::null())
            .status();
        if missing.is_some() || !namespaces.is_ok_and(|status| status.success()) {
            eprintln!("skipped: no rooms can be made here ({missing:?})");
            return None;
        }
        doma_log::start("debug");
        let folder = Temporary::new();
        let path = folder.path().to_owned();
        for name in ["home/.ssh", "run"] {
            std::fs::create_dir_all(path.join(name)).unwrap();
        }
        std::fs::write(path.join("home/.ssh/id"), "the owner's key").unwrap();
        std::fs::write(
            path.join("bus.conf"),
            CONFIG.replace("PLACE", path.join("run").to_str().unwrap()),
        )
        .unwrap();
        let bus = Bus::start(&path.join("bus.conf"), |_| {});
        let said = Arc::new(Mutex::new(Said::default()));
        let service = zbus::connection::Builder::address(bus.address.as_str())
            .serve_at("/os/doma/Permissions", Service(said.clone()))
            .name("os.doma.Permissions")
            .build()
            .await
            .unwrap();
        Some(Computer {
            folder,
            bus,
            said,
            _service: service,
        })
    }

    pub fn home(&self) -> PathBuf {
        self.folder.path().join("home")
    }

    pub fn runtime(&self) -> PathBuf {
        self.folder.path().join("run")
    }

    pub fn own_home(&self, app: &str) -> PathBuf {
        self.home()
            .join(".local/share/doma/rooms")
            .join(app)
            .join("home")
    }

    /// What is left of rooms in the runtime folder, without the locks, which stay.
    pub fn rooms(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.runtime().join("doma/rooms"))
            .into_iter()
            .flatten()
            .flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_none())
            .map(|path| path.display().to_string())
            .collect()
    }

    /// `doma-room run` for the app of these tests, `examples/probe.rs`.
    pub fn probe(&self, app: &str, options: &[&str], words: &[&str]) -> Running {
        let folder = examples();
        let mut all = vec!["--app-dir", folder.to_str().unwrap()];
        all.extend(options);
        let probe = folder.join("probe");
        self.run(app, &all, &probe, words)
    }

    /// `doma-room run`, not started yet.
    pub fn command(&self, app: &str, options: &[&str], program: &Path, words: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-room"));
        command
            .args(["run", "--app", app])
            .args(options)
            .arg("--")
            .arg(program)
            .args(words);
        let keep = [
            "PATH",
            "DOMA_ROOM_TOOLS",
            "LD_LIBRARY_PATH",
            "DOMA_LOG",
            "RUST_BACKTRACE",
        ];
        let kept = keep
            .into_iter()
            .filter_map(|name| Some((name, std::env::var_os(name)?)));
        command
            .env_clear()
            .envs(kept)
            .env("HOME", self.home())
            // The answers of Nix don't have to be worked out for each test.
            .env("XDG_CACHE_HOME", env!("CARGO_TARGET_TMPDIR"))
            .env("USER", "ana")
            .env("LANG", "C.UTF-8")
            .env("GITHUB_TOKEN", "secret")
            .env("SSH_AUTH_SOCK", self.runtime().join("agent"))
            .env("XDG_RUNTIME_DIR", self.runtime())
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .current_dir(self.home())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    pub fn run(&self, app: &str, options: &[&str], program: &Path, words: &[&str]) -> Running {
        let mut command = self.command(app, options, program, words);
        let mut child = command.spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Running { child, lines }
    }
}

pub fn examples() -> PathBuf {
    let room = Path::new(env!("CARGO_BIN_EXE_doma-room"));
    let folder = room.parent().unwrap().join("examples");
    let changed = |path: PathBuf| {
        std::fs::metadata(path)
            .and_then(|about| about.modified())
            .ok()
    };
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/probe.rs");
    // `cargo test --test rooms` makes no examples. An old one knows only some of the questions, and that looks like a hole.
    assert!(
        changed(folder.join("probe")).is_some_and(|made| Some(made) > changed(source)),
        "first: cargo build -p doma-room --example probe"
    );
    folder
}

pub struct Running {
    pub child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Running {
    /// The next line that the app says, `name=value`.
    pub async fn line(&mut self) -> Option<(String, String)> {
        let line = tokio::time::timeout(WITHIN, self.lines.next_line())
            .await
            .expect("the app says something");
        let line = line.unwrap()?;
        let (name, value) = line.split_once('=').unwrap();
        Some((name.to_owned(), value.to_owned()))
    }

    /// Everything until it ends, and what it ends with.
    pub async fn end(mut self) -> (std::collections::BTreeMap<String, String>, i32) {
        let mut all = std::collections::BTreeMap::new();
        while let Some((name, value)) = self.line().await {
            all.insert(name, value);
        }
        let status = tokio::time::timeout(WITHIN, self.child.wait())
            .await
            .expect("it ends")
            .unwrap();
        (all, status.code().unwrap_or(-1))
    }
}
