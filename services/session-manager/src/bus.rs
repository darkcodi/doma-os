//! `os.doma.Session1`, the session manager's interface on the session bus.

use crate::machine::{Answer, Code, How, Refusal, Request};
use crate::plan::{Kind, Plan};
use doma_bus::{Error, types};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, DBusError, Message};

/// What can be read without asking the session.
#[derive(Debug, Default)]
pub struct View {
    pub parts: Vec<types::Part>,
    pub locked: bool,
    pub build: PathBuf,
    /// What `Power` answers. Whoever changes it says so with `Session::power_changed`.
    pub power: types::PowerNow,
}

/// A request and where its answer goes.
pub struct Asked {
    pub request: Request,
    pub caller: Caller,
    pub answer: oneshot::Sender<Result<Answer, Refusal>>,
}

/// Who asked, for a session manager that takes over in the meantime and answers in place of this one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Caller {
    /// Its name on the bus, and the number of its question.
    pub name: String,
    pub serial: u32,
    /// The answer is a process ID.
    pub wants_pid: bool,
}

impl Caller {
    fn of(header: &Header<'_>) -> Caller {
        Caller {
            name: header
                .sender()
                .map(|name| name.to_string())
                .unwrap_or_default(),
            serial: header.primary().serial_num().get(),
            wants_pid: header.member().is_some_and(|member| member == "Open"),
        }
    }

    /// Answers what the caller asked the session manager before.
    pub async fn answer(
        self,
        bus: &Connection,
        answer: Result<Answer, Refusal>,
    ) -> zbus::Result<()> {
        let serial = self
            .serial
            .try_into()
            .map_err(|_| zbus::Error::InvalidSerial)?;
        // The question once more, as far as an answer refers to it.
        let question = Message::method_call(doma_bus::SESSION.path, "Asked")
            .sender(self.name)
            .serial(serial)
            .build(&())?;
        let question = question.header();
        let reply = match answer {
            Ok(answer) if self.wants_pid => {
                Message::method_return(&question).build(&pid(answer))?
            }
            Ok(_) => Message::method_return(&question).build(&())?,
            Err(refusal) => to_error(refusal).create_reply(&question)?,
        };
        bus.send(&reply).await
    }
}

fn pid(answer: Answer) -> u32 {
    match answer {
        Answer::Pid(pid) => pid,
        Answer::Done => 0,
    }
}

/// Served at `/os/doma/Session`.
#[derive(Clone)]
pub struct Session {
    pub view: Arc<Mutex<View>>,
    pub requests: mpsc::UnboundedSender<Asked>,
    /// Somebody wants to see the screen saver, and waits here for what the compositor says to that.
    pub previews: mpsc::UnboundedSender<oneshot::Sender<Result<(), String>>>,
    /// Where builds may be. `None`: anywhere.
    pub store: Option<PathBuf>,
}

impl Session {
    async fn ask(&self, request: Request, header: &Header<'_>) -> Result<Answer, Error> {
        let (tell, answer) = oneshot::channel();
        let gone = || Error::Unavailable("The session has ended.".into());
        let asked = Asked {
            request,
            caller: Caller::of(header),
            answer: tell,
        };
        self.requests.send(asked).map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?.map_err(to_error)
    }

    fn view(&self) -> std::sync::MutexGuard<'_, View> {
        // The data is a plain copy and whole at any time, even if a thread died while it had the lock.
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The error on the bus for a refusal.
pub fn to_error(refusal: Refusal) -> Error {
    let text = refusal.text;
    match refusal.code {
        Code::NotFound => Error::NotFound(text),
        Code::Refused => Error::Refused(text),
        Code::Busy => Error::Busy(text),
        Code::Unavailable => Error::Unavailable(text),
        Code::Failed => Error::Failed(text),
    }
}

/// What the words of `Leave` mean. With `-anyway`, programs that ask to wait are ignored.
pub fn parse_how(how: &str) -> Option<(How, bool)> {
    let (word, anyway) = match how.strip_suffix("-anyway") {
        Some(word) => (word, true),
        None => (how, false),
    };
    let how = match word {
        "sign-out" => How::SignOut,
        "restart" => How::Restart,
        "shut-down" => How::ShutDown,
        "sleep" => How::Sleep,
        _ => return None,
    };
    Some((how, anyway))
}

/// How long the picture of the screen saver may take to cover the displays.
const PREVIEW_WITHIN: Duration = Duration::from_secs(2);

/// What this version has a name for and can't do yet.
fn not_here(what: &str) -> Error {
    Error::Unavailable(format!("{what} isn't supported here."))
}

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn parts(&self) -> Result<String, Error> {
        serde_json::to_string(&self.view().parts).map_err(|e| Error::Failed(e.to_string()))
    }

    async fn restart(&self, part: String, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        let request = Request::Restart { part };
        self.ask(request, &header).await.map(drop)
    }

    async fn open(
        &self,
        app: String,
        files: Vec<String>,
        token: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<u32, Error> {
        let request = Request::Open { app, files, token };
        self.ask(request, &header).await.map(pid)
    }

    async fn end(&self, pid: u32, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.ask(Request::End { pid }, &header).await.map(drop)
    }

    async fn replace(
        &self,
        build: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let store = self.store.clone();
        let plan = tokio::task::spawn_blocking(move || load(&build, store.as_deref()))
            .await
            .map_err(|e| Error::Failed(e.to_string()))??;
        let request = Request::Replace {
            plan: Arc::new(plan),
        };
        self.ask(request, &header).await.map(drop)
    }

    async fn lock(&self, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.ask(Request::Lock, &header).await.map(drop)
    }

    async fn leave(&self, how: String, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        let Some((how, anyway)) = parse_how(&how) else {
            return Err(Error::Refused(format!(
                "\"{how}\" isn't a way to leave. Use restart, shut-down, sleep or sign-out."
            )));
        };
        let request = Request::Leave { how, anyway };
        self.ask(request, &header).await.map(drop)
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.view().locked
    }

    /// The Doma build that the desktop runs from.
    #[zbus(property)]
    fn build(&self) -> String {
        self.view().build.to_string_lossy().into_owned()
    }

    async fn preview_screen_saver(&self) -> Result<(), Error> {
        let (tell, answer) = oneshot::channel();
        // A compositor from before the preview doesn't answer at all.
        let answer = match self.previews.send(tell) {
            Ok(()) => tokio::time::timeout(PREVIEW_WITHIN, answer).await,
            Err(_) => return Err(Error::Unavailable("The session has ended.".into())),
        };
        match answer {
            Ok(Ok(answer)) => answer.map_err(Error::Unavailable),
            _ => Err(not_here("The preview")),
        }
    }

    /// The JSON of a `types::PowerNow`.
    fn power(&self) -> Result<String, Error> {
        serde_json::to_string(&self.view().power).map_err(|e| Error::Failed(e.to_string()))
    }

    async fn save_power(&self, _on: bool) -> Result<(), Error> {
        Err(not_here("Saving power"))
    }

    async fn charge_fully(&self, _on: bool) -> Result<(), Error> {
        Err(not_here("Charging less than fully"))
    }

    async fn stay_on(&self) -> Result<(), Error> {
        Err(not_here("A warning about the battery"))
    }

    #[zbus(signal)]
    pub async fn power_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    /// `part` is the JSON of a `types::Part`.
    #[zbus(signal)]
    pub async fn part_changed(emitter: &SignalEmitter<'_>, part: String) -> zbus::Result<()>;
}

/// Reads the desktop of a build that somebody named.
fn load(build: &str, store: Option<&Path>) -> Result<Plan, Error> {
    let path = Path::new(build);
    let missing = || Error::NotFound(format!("There is no Doma build at {build}."));
    if !path.is_absolute() {
        return Err(missing());
    }
    // Links are followed now, so that nothing changes under a running desktop when one is moved.
    let path = path.canonicalize().map_err(|_| missing())?;
    if store.is_some_and(|store| path.parent() != Some(store)) {
        return Err(Error::Refused(format!(
            "{build} isn't a package in the Nix store, so it could change while the desktop runs."
        )));
    }
    Plan::load(&path, Kind::Session).map_err(|e| Error::Refused(format!("{e:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ways_to_leave() {
        assert_eq!(parse_how("sign-out"), Some((How::SignOut, false)));
        assert_eq!(parse_how("restart-anyway"), Some((How::Restart, true)));
        assert_eq!(parse_how("shut-down"), Some((How::ShutDown, false)));
        assert_eq!(parse_how("sleep"), Some((How::Sleep, false)));
        for wrong in ["", "-anyway", "Restart", "reboot", "sleep-anyway-anyway"] {
            assert_eq!(parse_how(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_build_is_a_package_in_the_store() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let store = root.join("store");
        std::fs::create_dir_all(store.join("a/bin")).unwrap();
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), store.join("link")).unwrap();
        let error = |build: &str| format!("{:?}", load(build, Some(&store)).unwrap_err());
        let at = |path: &str| root.join(path).to_string_lossy().into_owned();
        assert!(error("store/a").contains("There is no Doma build"));
        assert!(error(&at("store/b")).contains("There is no Doma build"));
        for outside in [
            "elsewhere",
            "store/link",
            "store/../elsewhere",
            "store/a/bin",
        ] {
            assert!(error(&at(outside)).contains("Nix store"), "{outside}");
        }
        // This one is in the store, and has no desktop in it.
        assert!(error(&at("store/a")).contains("doma-compositor is missing"));
    }
}
