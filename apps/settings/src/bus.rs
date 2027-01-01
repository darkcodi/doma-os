//! The way to the real programs, over the message bus.
//!
//! It connects with the first question. If there is no bus, or nobody answers, the question fails, and the next one tries
//! again. Nothing here tries by itself.

use crate::page::Sender;
use crate::service::{Answer, Fault, FaultKind, News, Service};
use doma_bus::types::{Access, Applied, Cleared, GitAuthor, GitState, Repository, Secrets, Status};
use doma_bus::{Error, FoldersProxy, ProfileProxy, SessionProxy};
use doma_keys::Travel;
use doma_profile::{Change, Setup};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OnceCell, RwLock};
use zbus::Connection;
use zeroize::Zeroizing;

/// Whoever says nothing for this long won't. Asking a Git host far away takes the longest.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long **Preview** waits for a change that was made just before.
const SETTLED: Duration = Duration::from_secs(2);
/// Doma Keys says how it is at once, or the page goes on without it.
const KEYS_ANSWER: Duration = Duration::from_secs(3);
/// If the taskbar is away, list the system and saved icons without it.
const TRAY_ANSWER: Duration = Duration::from_secs(3);

#[derive(Clone, Default)]
pub struct Bus(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// Other buses than the usual ones. For tests.
    address: Option<String>,
    session: OnceCell<Connection>,
    system: OnceCell<Connection>,
    /// Held by whoever changes the profile, until that has answered.
    changing: RwLock<()>,
}

impl Bus {
    pub fn new() -> Bus {
        Bus::default()
    }

    /// Both buses at this address.
    pub fn at(address: impl Into<String>) -> Bus {
        Bus(Arc::new(Inner {
            address: Some(address.into()),
            ..Inner::default()
        }))
    }

    async fn session(&self) -> Result<&Connection, Fault> {
        let connect = || async {
            match &self.0.address {
                Some(address) => connect(address).await,
                None => Connection::session().await,
            }
        };
        self.0
            .session
            .get_or_try_init(connect)
            .await
            .map_err(nowhere)
    }

    async fn system(&self) -> Result<&Connection, Fault> {
        let connect = || async {
            match &self.0.address {
                Some(address) => connect(address).await,
                None => Connection::system().await,
            }
        };
        self.0
            .system
            .get_or_try_init(connect)
            .await
            .map_err(nowhere)
    }

    /// Asks the profile service something.
    fn ask<T, R, F>(
        &self,
        ask: impl FnOnce(ProfileProxy<'static>) -> F + Send + 'static,
        read: impl FnOnce(R) -> Result<T, Fault> + Send + 'static,
    ) -> Answer<T>
    where
        T: 'static,
        R: 'static,
        F: Future<Output = zbus::Result<R>> + Send + 'static,
    {
        let bus = self.clone();
        patient(async move {
            let profile = ProfileProxy::new(bus.session().await?).await;
            read(ask(profile.map_err(fault)?).await.map_err(fault)?)
        })
    }

    /// Asks the session manager for something that has no answer of its own.
    fn ask_session<F>(
        &self,
        ask: impl FnOnce(SessionProxy<'static>) -> F + Send + 'static,
    ) -> Answer<()>
    where
        F: Future<Output = zbus::Result<()>> + Send + 'static,
    {
        let bus = self.clone();
        patient(async move {
            let session = SessionProxy::new(bus.session().await?).await;
            ask(session.map_err(fault)?).await.map_err(fault)
        })
    }

    async fn listen(&self, tell: &Sender<News>) -> Result<(), Fault> {
        let profile = ProfileProxy::new(self.session().await?)
            .await
            .map_err(fault)?;
        let mut changed = profile.receive_changed().await.map_err(fault)?;
        let mut status = profile.receive_status_changed().await.map_err(fault)?;
        let mut jobs = profile.receive_job_changed().await.map_err(fault)?;
        let mut owner = profile
            .inner()
            .receive_owner_changed()
            .await
            .map_err(fault)?;
        loop {
            let news = tokio::select! {
                // The end of a program comes after its last words.
                biased;
                Some(_) = changed.next() => News::Changed,
                Some(_) = status.next() => News::Status,
                Some(job) = jobs.next() => match job.args().map(|args| json(args.job.clone())) {
                    Ok(Ok(job)) => News::Job(Box::new(job)),
                    _ => continue,
                },
                Some(owner) = owner.next() => match owner {
                    Some(_) => News::Back,
                    None => News::Gone,
                },
                else => return Ok(()),
            };
            tell.send(news);
        }
    }
}

fn nowhere(error: zbus::Error) -> Fault {
    tracing::error!("There is no message bus: {error}");
    Fault::gone()
}

async fn connect(address: &str) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(address).build().await
}

fn patient<T: 'static>(
    answer: impl Future<Output = Result<T, Fault>> + Send + 'static,
) -> Answer<T> {
    Box::pin(async move {
        match tokio::time::timeout(PATIENCE, answer).await {
            Ok(answer) => answer,
            Err(_) => Err(Fault::new("Doma got no answer. Try again in a moment.")),
        }
    })
}

fn json<T: DeserializeOwned>(text: String) -> Result<T, Fault> {
    serde_json::from_str(&text).map_err(|error| {
        // Two builds that are too far apart. Nobody can do anything about the details.
        tracing::error!("The profile service said something that can't be read: {error}");
        Fault::new(
            "Control Panel and the rest of Doma come from different versions. Sign out and in again.",
        )
    })
}

fn done<T>(_: T) -> Result<(), Fault> {
    Ok(())
}

/// Something for the other side to read once. Its text isn't in the message, and whoever listens on the bus could still read it: see [`aside`].
fn secret(text: &str) -> zbus::Result<OwnedFd> {
    let (reader, mut writer) = std::io::pipe()?;
    // Far less than a pipe holds, so this doesn't wait for a reader.
    writer.write_all(text.as_bytes())?;
    Ok(reader.into())
}

/// The 24 words. Every program of the owner that listens on the bus gets a copy of each open file, and so of what is in a pipe. So only the place goes
/// over the bus where the profile service hears them.
fn aside(words: Zeroizing<String>) -> zbus::Result<OwnedFd> {
    let is_it = |pid| doma_who::is_fellow_service(pid, "doma-profile-service");
    secret(&doma_keys::aside::offer(words, is_it)?)
}

/// What an error on the bus means for the owner.
fn fault(error: zbus::Error) -> Fault {
    let (kind, text) = match Error::from(error) {
        Error::Bus(error) => return from_the_bus(error),
        Error::Unavailable(text) => (FaultKind::Failed, text),
        Error::NotFound(text) => (FaultKind::NotFound, text),
        Error::Refused(text)
        | Error::Denied(text)
        | Error::Busy(text)
        | Error::Timeout(text)
        | Error::NeedsAnswer(text)
        | Error::NeedsChanges(text)
        | Error::Changed(text)
        | Error::InvalidProfile(text)
        | Error::NewerSchema(text)
        | Error::BuildFailed(text)
        | Error::Cancelled(text)
        | Error::Failed(text) => (FaultKind::Failed, text),
    };
    Fault {
        kind,
        text: match text.trim() {
            "" => "That didn't work.".into(),
            text => text.into(),
        },
    }
}

fn from_the_bus(error: zbus::Error) -> Fault {
    let name = match &error {
        zbus::Error::FDO(known) => zbus::DBusError::name(known.as_ref()).as_str().to_owned(),
        zbus::Error::MethodError(name, _, _) => name.as_str().to_owned(),
        zbus::Error::InputOutput(_) => return Fault::gone(),
        _ => String::new(),
    };
    tracing::warn!("The bus says: {error}");
    let name = name.strip_prefix("org.freedesktop.DBus.Error.");
    match name.unwrap_or_default() {
        "UnknownMethod" | "UnknownInterface" | "UnknownObject" | "InvalidArgs" => {
            Fault::new("Doma can't do this yet. Sign out and in again after an update.")
        }
        "ServiceUnknown" | "NameHasNoOwner" | "NoReply" | "Disconnected" | "NoServer"
        | "TimedOut" => Fault::gone(),
        name if name.starts_with("Spawn.") => Fault::gone(),
        _ => Fault::new("That didn't work. The log of this session says more."),
    }
}

impl Service for Bus {
    fn setup(&self) -> Answer<Setup> {
        self.ask(|profile| async move { profile.setup().await }, json)
    }

    fn status(&self) -> Answer<Status> {
        self.ask(|profile| async move { profile.status().await }, json)
    }

    fn tray_icons(&self) -> Answer<Vec<doma_taskbar::tray_icons::Row>> {
        let bus = self.clone();
        patient(async move {
            let icons = doma_taskbar::tray_icons::apps(bus.session().await?);
            match tokio::time::timeout(TRAY_ANSWER, icons).await {
                Ok(answer) => answer.map_err(fault),
                Err(_) => Ok(Vec::new()),
            }
        })
    }

    fn apply(&self, changes: Vec<Change>) -> Answer<Applied> {
        self.apply_in("", changes)
    }

    fn closed_page(&self, page: &'static str) {
        // The window thread has no Tokio runtime. As with other requests, use the toolkit worker.
        // If the last window quits first, the service also watches for our bus name to disappear.
        let _runtime = doma_toolkit::enter_runtime();
        let bus = self.clone();
        tokio::spawn(async move {
            let _ = bus
                .ask(
                    move |profile| async move { profile.closed_page(page).await },
                    done,
                )
                .await;
        });
    }

    fn apply_in(&self, page: &'static str, changes: Vec<Change>) -> Answer<Applied> {
        let changes = serde_json::json!(changes).to_string();
        let bus = self.clone();
        Box::pin(async move {
            let _changing = bus.0.changing.read().await;
            bus.ask(
                move |profile| async move {
                    if !page.is_empty() {
                        match profile.apply_in(page, &changes).await {
                            Err(zbus::Error::MethodError(name, _, _))
                                if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" => {}
                            result => return result,
                        }
                    }
                    profile.apply(&changes).await
                },
                json,
            )
            .await
        })
    }

    fn build(&self) -> Answer<()> {
        self.ask(|profile| async move { profile.build().await }, done)
    }

    fn keep_version(&self) -> Answer<()> {
        self.ask(|profile| async move { profile.keep_version().await }, done)
    }

    fn access(&self) -> Answer<Access> {
        self.ask(|profile| async move { profile.access().await }, json)
    }

    fn secrets(&self) -> Answer<Secrets> {
        self.ask(|profile| async move { profile.secrets().await }, json)
    }

    fn set_recovery_key(&self, words: Zeroizing<String>) -> Answer<()> {
        self.ask(
            move |profile| async move { profile.set_recovery_key(aside(words)?.into()).await },
            Ok,
        )
    }

    fn recover(&self, words: Zeroizing<String>) -> Answer<()> {
        self.ask(
            move |profile| async move { profile.recover(aside(words)?.into()).await },
            Ok,
        )
    }

    fn keys_have_words(&self) -> Answer<bool> {
        Box::pin(async {
            let ask = tokio::task::spawn_blocking(|| {
                let status = doma_keys::Client::connect().and_then(|mut keys| keys.status());
                let travel = status.ok().filter(|status| status.is_open());
                matches!(
                    travel.map(|status| status.travel),
                    Some(Travel::OnlyHere { .. } | Travel::Together { .. })
                )
            });
            let answer = tokio::time::timeout(KEYS_ANSWER, ask).await;
            Ok(answer.is_ok_and(Result::unwrap_or_default))
        })
    }

    fn git_author(&self) -> Answer<GitAuthor> {
        self.ask(|profile| async move { profile.git_author().await }, json)
    }

    fn set_git_author(&self, author: GitAuthor) -> Answer<()> {
        self.ask(
            move |profile| async move { profile.set_git_author(&author.name, &author.email).await },
            Ok,
        )
    }

    fn git(&self) -> Answer<GitState> {
        self.ask(|profile| async move { profile.git_state().await }, json)
    }

    fn check_repository(&self, address: String) -> Answer<Repository> {
        self.ask(
            move |profile| async move { profile.check_repository(&address).await },
            json,
        )
    }

    fn choose_git_key(&self, path: String) -> Answer<()> {
        self.ask(
            move |profile| async move { profile.choose_git_key(&path).await },
            Ok,
        )
    }

    fn git_key(&self) -> Answer<String> {
        self.ask(|profile| async move { profile.git_key().await }, Ok)
    }

    fn cleared(&self) -> Answer<Vec<Cleared>> {
        let bus = self.clone();
        patient(async move {
            let folders = FoldersProxy::new(bus.system().await?).await;
            let answer = folders.map_err(fault)?.cleared("~/").await;
            json(answer.map_err(fault)?)
        })
    }

    fn open(&self, app: String, files: Vec<String>) -> Answer<()> {
        let bus = self.clone();
        patient(async move {
            let session = SessionProxy::new(bus.session().await?).await;
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            let answer = session.map_err(fault)?.open(&app, &files, "").await;
            answer.map_err(fault).and_then(done)
        })
    }

    fn preview_screen_saver(&self) -> Answer<()> {
        let bus = self.clone();
        Box::pin(async move {
            // Whoever has just chosen something wants to see that, and the lock screen reads it from the profile.
            let _ = tokio::time::timeout(SETTLED, bus.0.changing.write()).await;
            bus.ask_session(|session| async move { session.preview_screen_saver().await })
                .await
        })
    }

    fn hear(&self, event: String, sound: String) -> Answer<()> {
        let bus = self.clone();
        patient(async move {
            let session = SessionProxy::new(bus.session().await?).await;
            let answer = session.map_err(fault)?.hear(&event, &sound).await;
            answer.map_err(fault)
        })
    }

    fn lock(&self) -> Answer<()> {
        self.ask_session(|session| async move { session.lock().await })
    }

    fn watch(&self, tell: Sender<News>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let bus = self.clone();
        Box::pin(async move {
            if bus.listen(&tell).await.is_err() {
                tell.send(News::Gone);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Fake;
    use doma_bus::{FOLDERS, PROFILE, SESSION};
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;
    use zbus::object_server::SignalEmitter;

    /// No test here waits for anything but answers.
    const DEADLINE: Duration = Duration::from_secs(30);

    /// A message bus of its own, which can start nothing.
    struct Private {
        daemon: Child,
        address: String,
        _folder: tempfile::TempDir,
    }

    impl Private {
        fn start() -> Private {
            let folder = tempfile::tempdir().unwrap();
            let config = folder.path().join("bus.conf");
            let text = format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                folder.path().join("bus").display()
            );
            std::fs::write(&config, text).unwrap();
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut address = String::new();
            BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .unwrap();
            Private {
                daemon,
                address: address.trim().into(),
                _folder: folder,
            }
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    struct Closed(tokio::sync::mpsc::UnboundedSender<String>);

    #[zbus::interface(name = "os.doma.Profile1")]
    impl Closed {
        async fn closed_page(&self, page: String) {
            self.0.send(page).unwrap();
        }
    }

    #[tokio::test]
    async fn closing_a_page_from_the_window_thread_reaches_the_service() {
        let private = Private::start();
        let (send, mut received) = tokio::sync::mpsc::unbounded_channel();
        let _service = zbus::connection::Builder::address(private.address.as_str())
            .serve_at(PROFILE.path, Closed(send))
            .name(PROFILE.bus)
            .build()
            .await
            .unwrap();
        let bus = Bus::at(&private.address);
        // The window thread is outside Tokio, even when another page stays open.
        std::thread::spawn(move || bus.closed_page("git"))
            .join()
            .unwrap();
        let page = tokio::time::timeout(DEADLINE, received.recv())
            .await
            .unwrap();
        assert_eq!(page.as_deref(), Some("git"));
    }

    struct Profile(Fake);
    struct Session(Fake);
    struct Folders(Fake);

    fn error(fault: Fault) -> Error {
        match fault.kind {
            FaultKind::Gone => Error::Unavailable(fault.text),
            FaultKind::NotFound => Error::NotFound(fault.text),
            _ => Error::Refused(fault.text),
        }
    }

    fn text<T: serde::Serialize>(answer: Result<T, Fault>) -> Result<String, Error> {
        answer
            .map(|answer| serde_json::json!(answer).to_string())
            .map_err(error)
    }

    fn read(fd: zbus::Fd<'_>) -> Zeroizing<String> {
        let fd = std::os::fd::AsFd::as_fd(&fd).try_clone_to_owned().unwrap();
        let mut text = Zeroizing::default();
        std::fs::File::from(fd).read_to_string(&mut text).unwrap();
        text
    }

    /// As the profile service does it.
    fn heard(fd: zbus::Fd<'_>) -> Zeroizing<String> {
        let place = read(fd).as_bytes().to_vec();
        let words = doma_keys::aside::hear(Zeroizing::new(place)).unwrap();
        Zeroizing::new(String::from_utf8(words.to_vec()).unwrap())
    }

    #[zbus::interface(name = "os.doma.Profile1")]
    impl Profile {
        async fn setup(&self) -> Result<String, Error> {
            text(self.0.setup().await)
        }
        async fn status(&self) -> Result<String, Error> {
            text(self.0.status().await)
        }
        async fn apply(&self, changes: &str) -> Result<String, Error> {
            text(self.0.apply(serde_json::from_str(changes).unwrap()).await)
        }
        async fn build(&self) -> Result<String, Error> {
            self.0.build().await.map(|()| "job-1".into()).map_err(error)
        }
        async fn keep_version(&self) -> Result<String, Error> {
            self.0
                .keep_version()
                .await
                .map(|()| "abc".into())
                .map_err(error)
        }
        async fn access(&self) -> Result<String, Error> {
            text(self.0.access().await)
        }
        async fn secrets(&self) -> Result<String, Error> {
            text(self.0.secrets().await)
        }
        async fn set_recovery_key(&self, words: zbus::Fd<'_>) -> Result<(), Error> {
            let answer = self.0.set_recovery_key(heard(words));
            answer.await.map_err(error)
        }
        async fn recover(&self, words: zbus::Fd<'_>) -> Result<(), Error> {
            let answer = self.0.recover(heard(words));
            answer.await.map_err(error)
        }
        async fn git_state(&self) -> Result<String, Error> {
            text(self.0.git().await)
        }
        async fn check_repository(&self, address: String) -> Result<String, Error> {
            text(self.0.check_repository(address).await)
        }
        async fn choose_git_key(&self, path: String) -> Result<(), Error> {
            self.0.choose_git_key(path).await.map_err(error)
        }
        async fn git_key(&self) -> Result<String, Error> {
            self.0.git_key().await.map_err(error)
        }
        #[zbus(signal)]
        async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
    }

    #[zbus::interface(name = "os.doma.Session1")]
    impl Session {
        async fn open(&self, app: String, files: Vec<String>, token: String) -> Result<u32, Error> {
            assert_eq!(token, "");
            self.0.open(app, files).await.map(|()| 7).map_err(error)
        }

        async fn preview_screen_saver(&self) -> Result<(), Error> {
            self.0.preview_screen_saver().await.map_err(error)
        }

        async fn lock(&self) -> Result<(), Error> {
            self.0.lock().await.map_err(error)
        }
    }

    #[zbus::interface(name = "os.doma.Folders1")]
    impl Folders {
        async fn cleared(&self, folder: String) -> Result<String, Error> {
            assert_eq!(folder, "~/");
            text(self.0.cleared().await)
        }
    }

    async fn serve(address: &str, fake: &Fake) -> Connection {
        zbus::connection::Builder::address(address)
            .serve_at(PROFILE.path, Profile(fake.clone()))
            .serve_at(SESSION.path, Session(fake.clone()))
            .serve_at(FOLDERS.path, Folders(fake.clone()))
            .name(PROFILE.bus)
            .name(SESSION.bus)
            .name(FOLDERS.bus)
            .build()
            .await
            .unwrap()
    }

    /// Every program of the owner can listen on the bus, and gets a copy of each open file. It can look into a pipe without anybody noticing.
    #[tokio::test]
    async fn whoever_listens_on_the_bus_hears_no_words() {
        let test = async {
            let private = Private::start();
            let service = zbus::connection::Builder::address(private.address.as_str());
            // It hears what comes, and reads nothing. Otherwise the two would race.
            let _service = service.name(PROFILE.bus);
            let _service = _service.build().await.unwrap();
            let listens = zbus::connection::Builder::address(private.address.as_str());
            let listens = listens.build().await.unwrap();
            let monitor = zbus::fdo::MonitoringProxy::new(&listens).await.unwrap();
            monitor.become_monitor(&[], 0).await.unwrap();
            let mut heard = zbus::MessageStream::from(&listens);
            let bus = Bus::at(&private.address);
            for wants in ["SetRecoveryKey", "Recover"] {
                let words = Zeroizing::new("abandon ability able".to_string());
                let asks = match wants {
                    "Recover" => bus.recover(words),
                    _ => bus.set_recovery_key(words),
                };
                let asks = tokio::spawn(asks);
                let message = loop {
                    let message = heard.next().await.unwrap().unwrap();
                    let header = message.header();
                    if header.member().is_some_and(|member| member == wants) {
                        break message;
                    }
                };
                let body = message.body();
                let words: zbus::Fd<'_> = body.deserialize().unwrap();
                let words = read(words);
                assert!(
                    words.starts_with("doma-aside:"),
                    "{wants} says {}",
                    words.as_str()
                );
                asks.abort();
            }
        };
        tokio::time::timeout(DEADLINE, test).await.unwrap();
    }

    #[tokio::test]
    async fn asks_everything_over_a_real_bus() {
        let test = async {
            let private = Private::start();
            let fake = Fake::new();
            let _services = serve(&private.address, &fake).await;
            let bus = Bus::at(&private.address);

            assert_eq!(bus.setup().await.unwrap().name, "Animation studio");
            assert_eq!(bus.status().await.unwrap().computers.len(), 1);
            let change = Change::Set {
                key: "services.printing".into(),
                value: false.into(),
                computers: doma_profile::Computers::All,
            };
            assert!(bus.apply(vec![change]).await.unwrap().changed);
            bus.build().await.unwrap();
            bus.keep_version().await.unwrap();
            assert_eq!(bus.access().await.unwrap(), Access::Allowed);
            assert!(bus.secrets().await.unwrap().notices.is_empty());
            let words = Zeroizing::new("one two three".to_string());
            bus.set_recovery_key(words.clone()).await.unwrap();
            bus.recover(words).await.unwrap();
            assert_eq!(fake.sent("set_recovery_key"), ["one two three"]);
            assert_eq!(fake.sent("recover"), ["one two three"]);
            assert!(bus.git().await.unwrap().key.is_some());
            assert!(bus.check_repository("x".into()).await.unwrap().reachable);
            bus.choose_git_key("~/.ssh/id_studio".into()).await.unwrap();
            assert!(bus.git_key().await.unwrap().starts_with("ssh-ed25519 "));
            assert!(bus.cleared().await.unwrap().is_empty());
            bus.open("explorer".into(), vec!["~/x".into()])
                .await
                .unwrap();
            assert_eq!(fake.sent("open"), ["explorer ~/x"]);
            // Not before the last change is in the profile, because that is what it shows.
            let changing = bus.0.changing.read().await;
            let mut preview = bus.preview_screen_saver();
            assert!(futures_util::poll!(&mut preview).is_pending());
            drop(changing);
            preview.await.unwrap();
            assert_eq!(fake.sent("preview_screen_saver"), [""]);
            bus.lock().await.unwrap();
            assert_eq!(fake.sent("lock"), [""]);
        };
        tokio::time::timeout(DEADLINE, test).await.unwrap();
    }

    #[tokio::test]
    async fn a_refusal_keeps_its_sentence_and_a_missing_program_has_one() {
        let test = async {
            let private = Private::start();
            let bus = Bus::at(&private.address);
            assert_eq!(bus.setup().await, Err(Fault::gone()));
            let fake = Fake::new();
            let _services = serve(&private.address, &fake).await;
            fake.refuse("apply", "Another program keeps changing the profile.");
            let refused = bus.apply(vec![]).await.unwrap_err();
            assert_eq!(refused.text, "Another program keeps changing the profile.");
            assert_eq!(refused.kind, FaultKind::Failed);
            let nowhere = Bus::at("unix:path=/nonexistent/bus");
            assert_eq!(nowhere.status().await, Err(Fault::gone()));
        };
        tokio::time::timeout(DEADLINE, test).await.unwrap();
    }

    #[tokio::test]
    async fn hears_of_a_service_that_somebody_else_starts() {
        let test = async {
            let fake = Fake::new();
            // The service can come before anybody listens. Each round gives the listener some more time.
            for round in 1.. {
                let private = Private::start();
                let bus = Bus::at(&private.address);
                let (sender, mut heard) = tokio::sync::mpsc::unbounded_channel();
                let sender = Mutex::new(sender);
                let watch = tokio::spawn(bus.watch(Sender::new(move |news| {
                    let _ = sender.lock().unwrap().send(news);
                })));
                for _ in 0..round {
                    assert_eq!(bus.setup().await, Err(Fault::gone()));
                }
                let _services = serve(&private.address, &fake).await;
                let news = tokio::time::timeout(Duration::from_millis(300), heard.recv()).await;
                watch.abort();
                if let Ok(news) = news {
                    assert_eq!(news, Some(News::Back));
                    return;
                }
            }
        };
        tokio::time::timeout(DEADLINE, test).await.unwrap();
    }

    #[tokio::test]
    async fn hears_changes_and_the_end_of_the_service() {
        let test = async {
            let private = Private::start();
            let fake = Fake::new();
            let services = serve(&private.address, &fake).await;
            let bus = Bus::at(&private.address);
            let (sender, mut heard) = tokio::sync::mpsc::unbounded_channel();
            let sender = Mutex::new(sender);
            let watch = tokio::spawn(bus.watch(Sender::new(move |news| {
                let _ = sender.lock().unwrap().send(news);
            })));
            // The signal can come before anybody listens, so it is sent until it is heard.
            let emitter = SignalEmitter::new(&services, PROFILE.path).unwrap();
            let deadline = Duration::from_secs(20);
            let first = tokio::time::timeout(deadline, async {
                loop {
                    Profile::changed(&emitter, vec!["services.printing".into()])
                        .await
                        .unwrap();
                    tokio::select! {
                        news = heard.recv() => break news.unwrap(),
                        _ = bus.status() => {}
                    }
                }
            });
            assert_eq!(first.await.unwrap(), News::Changed);
            services.close().await.unwrap();
            let gone = tokio::time::timeout(deadline, async {
                loop {
                    if heard.recv().await.unwrap() == News::Gone {
                        break;
                    }
                }
            });
            gone.await.unwrap();
            let _services = serve(&private.address, &fake).await;
            let back = tokio::time::timeout(deadline, heard.recv()).await.unwrap();
            assert_eq!(back, Some(News::Back));
            watch.abort();
        };
        tokio::time::timeout(DEADLINE, test).await.unwrap();
    }
}
