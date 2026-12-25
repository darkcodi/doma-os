//! `os.doma.Session1`, the session manager's interface on the session bus.

use crate::machine::{Answer, Code, How, Refusal, Request};
use crate::plan::{Kind, Plan};
use doma_bus::{Error, types};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};
use zbus::object_server::SignalEmitter;

/// What can be read without asking the session.
#[derive(Debug, Default)]
pub struct View {
    pub parts: Vec<types::Part>,
    pub locked: bool,
    pub build: PathBuf,
}

/// A request and where its answer goes.
pub type Asked = (Request, oneshot::Sender<Result<Answer, Refusal>>);

/// Served at `/os/doma/Session`.
pub struct Session {
    pub view: Arc<Mutex<View>>,
    pub requests: mpsc::UnboundedSender<Asked>,
    /// Where builds may be. `None`: anywhere.
    pub store: Option<PathBuf>,
}

impl Session {
    async fn ask(&self, request: Request) -> Result<Answer, Error> {
        let (tell, answer) = oneshot::channel();
        let gone = || Error::Unavailable("The session has ended.".into());
        self.requests.send((request, tell)).map_err(|_| gone())?;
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

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn parts(&self) -> Result<String, Error> {
        serde_json::to_string(&self.view().parts).map_err(|e| Error::Failed(e.to_string()))
    }

    async fn restart(&self, part: String) -> Result<(), Error> {
        self.ask(Request::Restart { part }).await.map(drop)
    }

    async fn open(&self, app: String, files: Vec<String>, token: String) -> Result<u32, Error> {
        let request = Request::Open {
            app,
            files,
            token,
            again: false,
        };
        match self.ask(request).await? {
            Answer::Pid(pid) => Ok(pid),
            Answer::Done => Ok(0),
        }
    }

    async fn replace(&self, build: String) -> Result<(), Error> {
        let store = self.store.clone();
        let plan = tokio::task::spawn_blocking(move || load(&build, store.as_deref()))
            .await
            .map_err(|e| Error::Failed(e.to_string()))??;
        self.ask(Request::Replace {
            plan: Arc::new(plan),
        })
        .await
        .map(drop)
    }

    async fn lock(&self) -> Result<(), Error> {
        self.ask(Request::Lock).await.map(drop)
    }

    async fn leave(&self, how: String) -> Result<(), Error> {
        let Some((how, anyway)) = parse_how(&how) else {
            return Err(Error::Refused(format!(
                "\"{how}\" isn't a way to leave. Use restart, shut-down, sleep or sign-out."
            )));
        };
        self.ask(Request::Leave { how, anyway }).await.map(drop)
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
