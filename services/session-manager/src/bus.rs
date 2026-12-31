//! `os.doma.Session1`, the session manager's interface on the session bus.

use crate::machine::{Answer, Code, How, Refusal, Request};
use crate::plan::{Kind, Plan};
use crate::power::{Ask, seconds_until, today};
use doma_bus::types::StaysAwake;
use doma_bus::{Error, types};
use doma_profile::{PowerMode, SoundChoice, SoundEvent};
use serde::{Deserialize, Serialize};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    /// When what its warning says happens.
    pub due: Option<Instant>,
}

/// A request and where its answer goes.
pub struct Asked {
    pub request: Wish,
    pub caller: Caller,
    pub answer: oneshot::Sender<Result<Answer, Refusal>>,
}

pub enum Wish {
    Session(Request),
    Power(Ask),
    /// Something has happened that has a sound.
    Sound(SoundEvent),
    /// Somebody wants to hear this one.
    Hear(SoundEvent, SoundChoice),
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
    /// Another program than one that the owner clicks or types in.
    pub is_program: bool,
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
            is_program: false,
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
    /// Who gives tabs of Terminal a group of their own.
    pub tabs: mpsc::UnboundedSender<u32>,
}

impl Session {
    async fn ask(&self, request: Request, header: &Header<'_>) -> Result<Answer, Error> {
        self.wish(Wish::Session(request), header).await
    }

    async fn wish(&self, request: Wish, header: &Header<'_>) -> Result<Answer, Error> {
        self.wish_of(request, Caller::of(header)).await
    }

    async fn wish_of(&self, request: Wish, caller: Caller) -> Result<Answer, Error> {
        let (tell, answer) = oneshot::channel();
        let gone = || Error::Unavailable("The session has ended.".into());
        let asked = Asked {
            request,
            caller,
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
        #[zbus(connection)] bus: &Connection,
    ) -> Result<u32, Error> {
        let request = Request::Open { app, files, token };
        let caller = Caller {
            is_program: !is_of_the_owner(bus, &header).await,
            ..Caller::of(&header)
        };
        let answer = self.wish_of(Wish::Session(request), caller).await;
        answer.map(pid)
    }

    async fn end(&self, pid: u32, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.ask(Request::End { pid }, &header).await.map(drop)
    }

    fn separate_tab(&self, pid: u32) {
        // On a virtual screen nobody listens, because there are no groups.
        let _ = self.tabs.send(pid);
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
        let view = self.view();
        let mut now = view.power.clone();
        if let Some(warning) = &mut now.warning {
            warning.seconds = seconds_until(view.due, Instant::now());
        }
        serde_json::to_string(&now).map_err(|e| Error::Failed(e.to_string()))
    }

    async fn choose_power_mode(
        &self,
        mode: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let known = PowerMode::ALL.into_iter().find(|one| one.name() == mode);
        let Some(mode) = known else {
            return Err(Error::Refused(format!(
                "\"{mode}\" isn't a power mode. Use power-saver, balanced or performance."
            )));
        };
        let wish = Wish::Power(Ask::Mode(mode));
        self.wish(wish, &header).await.map(drop)
    }

    async fn charge_fully(
        &self,
        on: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let wish = Wish::Power(Ask::ChargeFully(on));
        self.wish(wish, &header).await.map(drop)
    }

    async fn stay_on(&self, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        self.wish(Wish::Power(Ask::StayOn), &header).await.map(drop)
    }

    async fn stay_awake(
        &self,
        on: bool,
        minutes: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let awake = on.then(|| StaysAwake::since(today(), minutes));
        self.wish(Wish::Power(Ask::StayAwake(awake)), &header)
            .await
            .map(drop)
    }

    async fn stay_awake_with_closed_lid(
        &self,
        on: bool,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let wish = Wish::Power(Ask::ClosedLid(on));
        self.wish(wish, &header).await.map(drop)
    }

    async fn sound(&self, event: String, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        let wish = Wish::Sound(event_called(&event)?);
        self.wish(wish, &header).await.map(drop)
    }

    async fn hear(
        &self,
        event: String,
        sound: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let wish = Wish::Hear(event_called(&event)?, sound.into());
        self.wish(wish, &header).await.map(drop)
    }

    #[zbus(signal)]
    pub async fn power_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    /// `part` is the JSON of a `types::Part`.
    #[zbus(signal)]
    pub async fn part_changed(emitter: &SignalEmitter<'_>, part: String) -> zbus::Result<()>;
}

fn event_called(name: &str) -> Result<SoundEvent, Error> {
    let unknown = || Error::NotFound(format!("Doma has no sound for \"{name}\"."));
    SoundEvent::named(name).ok_or_else(unknown)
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
    // Whoever is the desktop answers for the owner when a program wants to be root (`services/guard/src/window.rs`).
    if is_the_real_one() && !doma_who::is_installed(&path) {
        return Err(Error::Denied(format!(
            "{build} belongs to no system that is installed here, so it can't take over the desktop."
        )));
    }
    Plan::load(&path, Kind::Session).map_err(|e| Error::Refused(format!("{e:#}")))
}

/// Whether the owner is behind a message: they have clicked in a part of Doma, or typed `doma`. Where this session belongs to no installed
/// system, that counts for everybody.
async fn is_of_the_owner(bus: &Connection, header: &Header<'_>) -> bool {
    if !is_the_real_one() {
        return true;
    }
    let ask = async {
        let sender = header.sender()?.to_owned();
        let known = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        let pid = known.get_connection_unix_process_id(sender.into()).await;
        let held = doma_who::hold(i32::try_from(pid.ok()?).ok()?)?;
        let chain = doma_who::Reader::default().of_pidfd(held.as_fd())?;
        Some((chain, held))
    };
    let Some((chain, held)) = ask.await else {
        return false;
    };
    if chain.part_of_doma().is_some() || chain.typed_part_of_doma().is_none() {
        return chain.part_of_doma().is_some();
    }
    // A line in `~/.bashrc` can type, too, and the guard knows whether somebody has changed that file.
    let ask = async {
        let system = Connection::system().await?;
        let guard = doma_bus::GuardProxy::new(&system).await?;
        guard.changed(held.as_fd().into()).await
    };
    match tokio::time::timeout(Duration::from_secs(3), ask).await {
        Ok(Ok(changed)) => changed.is_empty(),
        // Without the guard, nobody has anything against it.
        _ => true,
    }
}

/// Whether this is the session of an installed system, and no virtual screen or test.
fn is_the_real_one() -> bool {
    let me = i32::try_from(std::process::id()).ok();
    let chain = me.and_then(|me| doma_who::Reader::default().of_pid(me));
    chain.is_some_and(|chain| chain.part_of_doma().is_some())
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
