//! The programs of a made-up build. The same test program plays all of them, in processes of their own.
//!
//! | `FAKE_DOES` | |
//! | --- | --- |
//! | `crash` | Ends right after the start |
//! | `fail` | Says why, then ends |
//! | `hang` | Never gets ready |
//! | `stubborn` | Ignores `SIGTERM` |
//! | `uncover` | A compositor that shows windows although it was started with `--locked` |
//! | `old` | An app proxy that can't make room for another one |
//! | `no-x11` | A compositor without a display for older apps |
//! | `die-covering` | A compositor that dies right after it wrote that it covers |
//! | `know-no-preview` | A compositor from before the preview of the screen saver, which doesn't answer |
//! | `give-up`, `panic` | A session manager that says it can take over, and then can't |
//! | `break-socket` | A compositor that shuts down and removes the socket it was lent |

use doma_session_manager::process::Environment;
use doma_session_manager::session;
use doma_session_manager::successor::{self, Notes};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{broadcast, mpsc};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// Plays the part that the environment names. Returns at once if it names none.
pub fn run() {
    if env("FAKE_NAME").is_empty() {
        return;
    }
    // Before anything else is opened: what did the session manager leave open?
    let mut open = Vec::new();
    for entry in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
        let number: RawFd = entry.file_name().to_str().unwrap().parse().unwrap();
        // The folder itself is gone by the time its link is read.
        if number > 2 && std::fs::read_link(entry.path()).is_ok() {
            open.push(number);
        }
    }
    open.retain(|number| std::fs::read_link(format!("/proc/self/fd/{number}")).is_ok());
    let code = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(play(open));
    std::process::exit(code);
}

/// Before `main`, because a test runs beside the main thread, and only that one can become the real session manager.
#[used]
// SAFETY: the linker puts functions of exactly this kind there.
#[unsafe(link_section = ".init_array")]
static BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn play() {
        if env("FAKE_NAME") == "session-manager" {
            take_over();
            std::process::exit(1);
        }
    }
    play
};

/// Another session manager that breaks at the last moment, and lets the real one go on.
fn take_over() {
    let args: Vec<String> = env("FAKE_ARGS").lines().map(str::to_owned).collect();
    if let Some(at) = args.iter().position(|a| a == successor::ANSWER) {
        take_file(args[at + 1].clone())
            .write_all(b"{\"can\": true}")
            .unwrap();
        return;
    }
    let notes = Notes::take_over(args[1].parse().unwrap()).unwrap();
    if env("FAKE_DOES") == "panic" {
        panic!("I can't.");
    }
    // As the real one does it, but its state can't be there.
    let mut environment: Environment = std::env::vars_os().collect();
    environment.insert("DOMA_STATE".into(), "/dev/null/state".into());
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(session::go_on(notes, environment));
    successor::go_back(&format!("{:#}", result.unwrap_err()));
}

async fn play(open: Vec<RawFd>) -> i32 {
    let (mut name, build, does) = (env("FAKE_NAME"), env("FAKE_BUILD"), env("FAKE_DOES"));
    let root = PathBuf::from(env("FAKE_ROOT"));
    let args: Vec<String> = env("FAKE_ARGS")
        .lines()
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    // The icons on the desktop are drawn by the same program as Explorer.
    if args.iter().any(|a| a == "--desktop") {
        name = "desktop".into();
    }
    let option = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let mut terminate = signal(SignalKind::terminate()).unwrap();
    let mut retire = signal(SignalKind::user_defined1()).unwrap();

    let state = option("--state").map(PathBuf::from);
    let saved = state
        .as_ref()
        .and_then(|folder| std::fs::read_to_string(folder.join("trace")).ok())
        .unwrap_or_default();
    let vars: HashMap<String, String> = std::env::vars()
        .filter(|(name, _)| !name.starts_with("FAKE_"))
        .collect();

    let hub = UnixStream::connect(root.join("hub")).await.unwrap();
    let (read, mut write) = hub.into_split();
    let mut orders = BufReader::new(read).lines();
    let hello = json!({"name": name, "build": build, "pid": std::process::id(), "args": args, "env": vars,
                       "fds": open, "saved": saved});
    write
        .write_all(format!("{hello}\n").as_bytes())
        .await
        .unwrap();
    let (report, mut reports) = mpsc::unbounded_channel::<Value>();

    let mut ready = option("--ready-fd").map(take_file);
    let mut say_ready = |line: Value| {
        if let Some(mut file) = ready.take() {
            file.write_all(format!("{line}\n").as_bytes()).unwrap();
        }
    };
    match does.as_str() {
        "crash" => return 1,
        "fail" => {
            say_ready(json!({"failed": "No display is connected."}));
            return 1;
        }
        "break-socket" => {
            let number: RawFd = option("--wayland-fd").unwrap().parse().unwrap();
            // SAFETY: the option names a descriptor that is open, and nobody else in this process uses it.
            let socket = unsafe { OwnedFd::from_raw_fd(number) };
            rustix::net::shutdown(&socket, rustix::net::Shutdown::Both).unwrap();
            std::fs::remove_file(root.join("run/wayland-doma-0")).unwrap();
            return 1;
        }
        _ => {}
    }

    // The compositor's side of `desktop.sock`.
    let locked = args.iter().any(|a| a == "--locked") && does != "uncover";
    let lock = if locked { "abandoned" } else { "open" };
    let lock = Arc::new(Mutex::new(lock.to_owned()));
    let (say, _) = broadcast::channel::<String>(64);
    if let Some(listener) = option("--desktop-fd").map(take_listener) {
        let (report, say, lock, does) = (report.clone(), say.clone(), lock.clone(), does.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                let mut say = say.subscribe();
                let (report, lock, does) = (report.clone(), lock.clone(), does.clone());
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            line = lines.next_line() => {
                                let Ok(Some(line)) = line else { return };
                                let line: Value = serde_json::from_str(&line).unwrap();
                                let kind = line["type"].as_str().unwrap().to_owned();
                                let _ = report.send(json!({"what": kind, "line": line}));
                                if kind == "lock" {
                                    *lock.lock().unwrap() = "abandoned".into();
                                }
                                let wants_windows = line["what"].to_string().contains("windows");
                                if wants_windows {
                                    let list = json!([{"id": 4, "title": "Home"},
                                                      {"id": 7, "title": "Notes", "active": true}]);
                                    let list = json!({"type": "windows", "list": list});
                                    let _ = write.write_all(format!("{list}\n").as_bytes()).await;
                                }
                                if kind == "lock" || (kind == "watch" && !wants_windows) {
                                    let state = json!({"type": "lock", "state": *lock.lock().unwrap()});
                                    let _ = write.write_all(format!("{state}\n").as_bytes()).await;
                                }
                                if kind == "lock" && does == "die-covering" {
                                    std::process::abort();
                                }
                                // One from before the preview says nothing at all.
                                if kind == "preview" && does != "know-no-preview" {
                                    let done = json!({"type": "done", "request": line["request"], "ok": true});
                                    let _ = write.write_all(format!("{done}\n").as_bytes()).await;
                                }
                                if kind == "token" {
                                    let token = json!({"type": "done", "request": line["request"], "ok": true,
                                                       "result": {"token": "token-from-compositor"}});
                                    let _ = write.write_all(format!("{token}\n").as_bytes()).await;
                                }
                            }
                            Ok(line) = say.recv() => {
                                let _ = write.write_all(format!("{line}\n").as_bytes()).await;
                            }
                        }
                    }
                });
            }
        });
    }
    // Apps get the name of whoever took their connection.
    let apps = Arc::new(Mutex::new(0));
    let mut listeners = Vec::new();
    for name_of_option in ["--wayland-fd", "--listen-fd"] {
        if let Some(listener) = option(name_of_option).map(take_listener) {
            let answer = format!("{build}/{name}\n");
            let (apps, report) = (apps.clone(), report.clone());
            let task = tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let (answer, apps, report) = (answer.clone(), apps.clone(), report.clone());
                    *apps.lock().unwrap() += 1;
                    tokio::spawn(async move {
                        let (read, mut write) = stream.into_split();
                        let mut lines = BufReader::new(read).lines();
                        while let Ok(Some(_)) = lines.next_line().await {
                            let _ = write.write_all(answer.as_bytes()).await;
                        }
                        *apps.lock().unwrap() -= 1;
                        let _ = report.send(json!({"what": "an app has left"}));
                    });
                }
            });
            listeners.push(task.abort_handle());
        }
    }

    // What some parts offer on the bus.
    let mut services = Vec::new();
    if name == "profile-service" && does != "hang" {
        let service = zbus::connection::Builder::session()
            .serve_at(
                "/os/doma/Profile",
                Profile {
                    root: root.clone(),
                    report: report.clone(),
                },
            )
            .name("os.doma.Profile")
            .build()
            .await;
        match service {
            Ok(service) => services.push(service),
            Err(_) => return 1,
        }
    }
    // Whoever opens Explorer talks to the desktop part, unless an Explorer of its own takes the name.
    let is_desktop = name == "desktop";
    if is_desktop || ["explorer", "search", "taskbar"].contains(&&*name) && does != "deaf" {
        let own = if is_desktop { "explorer" } else { &*name };
        let app = Application {
            report: report.clone(),
        };
        let service = zbus::connection::Builder::session()
            .serve_at(format!("/os/doma/App/{own}"), app)
            .name(format!("os.doma.App.{own}"))
            .allow_name_replacements(true)
            .replace_existing_names(!is_desktop)
            .build()
            .await;
        services.extend(service);
    }

    if does == "no-x11" {
        say_ready(json!({}));
    } else if does != "hang" {
        let retires = name == "app-proxy" && does != "old";
        say_ready(
            json!({"x11": ":7", "pid": std::process::id(), "something": "new", "retires": retires}),
        );
    }
    let mut retired = false;

    loop {
        tokio::select! {
            Some(line) = reports.recv() => {
                if write.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                    return 0;
                }
                if retired && *apps.lock().unwrap() == 0 {
                    return 0;
                }
            }
            _ = retire.recv() => {
                retired = true;
                listeners.drain(..).for_each(|listener| listener.abort());
                let _ = report.send(json!({"what": "retired"}));
            }
            order = orders.next_line() => {
                // The test is over.
                let Ok(Some(order)) = order else { return 0 };
                let order: Value = serde_json::from_str(&order).unwrap();
                if let Some(code) = order["exit"].as_i64() {
                    return code as i32;
                }
                if order["crash"].is_boolean() {
                    std::process::abort();
                }
                if order["say"].is_object() {
                    if let Some(state) = order["say"]["state"].as_str() {
                        *lock.lock().unwrap() = state.to_owned();
                    }
                    let _ = say.send(order["say"].to_string());
                }
                if let Some(keys) = order["changed"].as_array() {
                    let keys: Vec<String> = keys.iter().map(|k| k.as_str().unwrap().into()).collect();
                    let server = services[0].object_server();
                    let profile = server.interface::<_, Profile>("/os/doma/Profile").await.unwrap();
                    Profile::changed(profile.signal_emitter(), keys).await.unwrap();
                }
            }
            _ = terminate.recv() => {
                let _ = write.write_all(b"{\"what\":\"asked to stop\"}\n").await;
                if does == "stubborn" {
                    continue;
                }
                if let Some(state) = &state {
                    let mut trace = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(state.join("trace"))
                        .unwrap();
                    writeln!(trace, "{build}").unwrap();
                }
                return 0;
            }
            // Far beyond any test, in case the hub never closes.
            () = tokio::time::sleep(Duration::from_secs(600)) => return 9,
        }
    }
}

fn take(number: String) -> OwnedFd {
    let number: RawFd = number.parse().unwrap();
    // SAFETY: the option names a descriptor that the session manager left open for this process, and each is taken once.
    let fd = unsafe { OwnedFd::from_raw_fd(number) };
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC).unwrap();
    fd
}

fn take_file(number: String) -> std::fs::File {
    take(number).into()
}

fn take_listener(number: String) -> UnixListener {
    let listener: std::os::unix::net::UnixListener = take(number).into();
    // Promised to be non-blocking already.
    UnixListener::from_std(listener).unwrap()
}

/// Answers with what the test wrote to `setup.json` and `displays.json`. Without the first, there is no profile. With a file
/// `broken`, the profile has a problem, and the setup is the copy of the running system.
struct Profile {
    root: PathBuf,
    report: mpsc::UnboundedSender<Value>,
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    fn setup(&self) -> Result<String, doma_bus::Error> {
        std::fs::read_to_string(self.root.join("setup.json"))
            .map_err(|_| doma_bus::Error::NotFound("There is no profile yet.".into()))
    }

    fn problems(&self) -> &'static str {
        match self.root.join("broken").exists() {
            true => r#"[{"text": "unknown key"}]"#,
            false => "[]",
        }
    }

    fn displays(&self) -> String {
        std::fs::read_to_string(self.root.join("displays.json")).unwrap_or("[]".into())
    }

    fn projection(&self) -> String {
        std::fs::read_to_string(self.root.join("projection.json")).unwrap_or("{}".into())
    }

    fn status(&self) -> String {
        json!({"incoming": [], "newest": null, "looked": null, "pending": [], "restart": null, "uncommitted": [],
               "unpushed": [], "visiting": null, "computer": "thinkpad", "computers": ["thinkpad", "desk"], "notice": null})
        .to_string()
    }

    fn apply(&self, changes: &str) -> &'static str {
        let changes: Value = serde_json::from_str(changes).unwrap_or_default();
        let _ = self
            .report
            .send(json!({"what": "apply", "changes": changes}));
        "{}"
    }

    #[zbus(signal)]
    async fn changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        keys: Vec<String>,
    ) -> zbus::Result<()>;
}

struct Application {
    report: mpsc::UnboundedSender<Value>,
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _about: HashMap<String, zbus::OwnedVariant>) {
        let _ = self.report.send(json!({"what": "activate"}));
    }

    fn activate_action(
        &self,
        name: String,
        _values: Vec<zbus::OwnedVariant>,
        _about: HashMap<String, zbus::OwnedVariant>,
    ) {
        let _ = self.report.send(json!({"what": "action", "name": name}));
    }

    fn open(&self, files: Vec<String>, about: HashMap<String, zbus::OwnedVariant>) {
        let token = about.contains_key("activation-token");
        let _ = self
            .report
            .send(json!({"what": "open", "explorer": files, "token": token}));
    }
}
