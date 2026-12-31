//! The helper on the system bus, as `os.doma.Folders1`.
//!
//! Everything here is about who asks and how long it takes. What happens to the files is in [`Helper`].

use crate::error::{Code, Error, Say};
use crate::helper::Helper;
use crate::job::{Cancel, Phase, Report, Why};
use crate::path::HomePath;
use crate::people::Person;
use crate::protected::Protected;
use doma_bus::GuardFilesProxy;
use doma_who::Reader;
use futures_util::StreamExt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use zbus::names::{BusName, UniqueName};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, connection, message};

/// More folders than anybody has, and few enough to check in an instant.
const MOST_PATHS: usize = 10_000;

/// Ends the program after this much time without work. The bus starts it again when somebody asks.
const IDLE: Duration = Duration::from_secs(30);

/// So long the guard can take to say what is protected.
const PATIENCE: Duration = Duration::from_secs(5);

/// The windows where a click is about what was cleared away.
const WINDOWS: [&str; 2] = ["doma-explorer", "doma-settings"];

/// Finds out whether a click of the owner has sent a message.
pub type Judge = Arc<
    dyn Fn(Connection, UniqueName<'static>) -> Pin<Box<dyn Future<Output = bool> + Send>>
        + Send
        + Sync,
>;

pub fn judge() -> Judge {
    Arc::new(|bus, sender| {
        Box::pin(async move {
            let caller = doma_guard::caller(&bus, &Reader::default(), &sender).await;
            caller.is_some_and(|(chain, _)| {
                chain
                    .part_of_doma()
                    .is_some_and(|part| WINDOWS.contains(&part))
            })
        })
    })
}

/// The object that serves requests.
pub struct Folders {
    helper: Arc<Helper>,
    judge: Judge,
    work: Arc<Work>,
}

/// How many requests are being answered, and a bell for when that changes.
#[derive(Default)]
struct Work {
    running: AtomicU32,
    changed: Notify,
}

/// Counts one request for as long as it lives.
struct Running(Arc<Work>);

impl Running {
    fn new(work: &Arc<Work>) -> Self {
        work.running.fetch_add(1, Ordering::SeqCst);
        work.changed.notify_one();
        Running(work.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_one();
    }
}

/// One line of progress.
type Moving = (String, Phase, u64, u64, String);

/// Passes progress on from the thread that does the work.
struct Channel(mpsc::UnboundedSender<Moving>);

impl Report for Channel {
    fn moving(&self, path: &str, phase: Phase, done: u64, total: u64, detail: &str) {
        // Nobody listens any more once the caller is gone.
        let _ = self
            .0
            .send((path.to_string(), phase, done, total, detail.to_string()));
    }
}

impl Folders {
    /// The bus knows the user ID of every connection, and nobody can fake it.
    async fn user(
        &self,
        header: &message::Header<'_>,
        bus: &Connection,
    ) -> crate::error::Result<u32> {
        let unknown = || Error::denied("The bus doesn't say who asks.");
        let sender = header.sender().ok_or_else(unknown)?.to_owned();
        zbus::fdo::DBusProxy::new(bus)
            .await
            .map_err(|_| unknown())?
            .get_connection_unix_user(BusName::from(sender))
            .await
            .map_err(|_| unknown())
    }

    /// Finds out who asks.
    async fn person(
        &self,
        header: &message::Header<'_>,
        bus: &Connection,
    ) -> crate::error::Result<Person> {
        let uid = self.user(header, bus).await?;
        self.run(move |helper| helper.caller(uid)).await
    }

    /// What whoever asks has to leave alone. `None` for a click of the owner, and for root, who gets at all of it anyway.
    async fn limits(
        &self,
        header: &message::Header<'_>,
        bus: &Connection,
    ) -> crate::error::Result<Option<Protected>> {
        let sender = header
            .sender()
            .ok_or_else(|| Error::denied("The bus doesn't say who asks."))?;
        // Not the process: that can have become another one since it has connected.
        let is_root = self.user(header, bus).await? == 0;
        if is_root || (self.judge)(bus.clone(), sender.to_owned()).await {
            return Ok(None);
        }
        let ask = async { GuardFilesProxy::new(bus).await?.state().await };
        let why = match tokio::time::timeout(PATIENCE, ask).await {
            Ok(Ok(state)) => return Ok(Some(Protected::said(&state))),
            Ok(Err(e)) => e.to_string(),
            Err(_) => "it takes too long".into(),
        };
        tracing::warn!("The guard doesn't say what is protected, so the usual things are: {why}");
        Ok(Some(Protected::default()))
    }

    /// Runs something on a thread of its own, so that a slow disk never holds up another request.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Helper) -> crate::error::Result<T> + Send + 'static,
    ) -> crate::error::Result<T> {
        let helper = self.helper.clone();
        tokio::task::spawn_blocking(move || work(&helper))
            .await
            .unwrap_or_else(|_| Err(Error::failed("The folder helper has a mistake in it.")))
    }

    /// Does something that takes long. Its progress goes to the caller and to nobody else, because names of folders
    /// are private. If the caller goes away, the move is interrupted, and the next boot finishes it.
    async fn run_long(
        &self,
        header: &message::Header<'_>,
        emitter: &SignalEmitter<'_>,
        work: impl FnOnce(&Helper, &dyn Report, &Arc<Cancel>) -> crate::error::Result<()>
        + Send
        + 'static,
    ) -> crate::error::Result<()> {
        let sender = header
            .sender()
            .ok_or_else(|| Error::denied("The bus doesn't say who asks."))?
            .to_owned();
        let cancel = Arc::new(Cancel::new().or_say(|| "Too many files are open".into())?);
        let (send, mut progress) = mpsc::unbounded_channel();
        let gone = tokio::spawn(wait_until_gone(
            emitter.connection().clone(),
            sender.to_owned(),
            cancel.clone(),
        ));
        let emitter = emitter.to_owned().set_destination(sender.into());
        let result = {
            let work = self.run(move |helper| work(helper, &Channel(send), &cancel));
            tokio::pin!(work);
            loop {
                tokio::select! {
                    // Progress first, so that the caller has heard everything before the answer comes.
                    biased;
                    Some((path, phase, done, total, detail)) = progress.recv() => {
                        let name = phase.name().to_string();
                        if let Err(e) = Self::moving(&emitter, path, name, done, total, detail).await {
                            tracing::debug!("Progress can't be sent: {e}");
                        }
                    }
                    result = &mut work => break result,
                }
            }
        };
        gone.abort();
        while let Ok((path, phase, done, total, detail)) = progress.try_recv() {
            let name = phase.name().to_string();
            let _ = Self::moving(&emitter, path, name, done, total, detail).await;
        }
        result
    }
}

/// Interrupts the move when this connection leaves the bus.
async fn wait_until_gone(bus: Connection, caller: UniqueName<'static>, cancel: Arc<Cancel>) {
    let watch = async {
        let proxy = zbus::fdo::DBusProxy::new(&bus).await?;
        let name = caller.as_str();
        let mut changes = proxy
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await?;
        // It may have left before anybody watched.
        if proxy.name_has_owner(BusName::from(caller.clone())).await? {
            while let Some(change) = changes.next().await {
                if change.args()?.new_owner().is_none() {
                    break;
                }
            }
        }
        zbus::Result::Ok(())
    };
    match watch.await {
        Ok(()) => cancel.cancel(Why::Interrupted),
        Err(e) => tracing::warn!("The caller can't be watched: {e}"),
    }
}

fn read_paths(paths: &[String]) -> crate::error::Result<Vec<HomePath>> {
    if paths.len() > MOST_PATHS {
        return Err(Error::refused("The list has too many entries."));
    }
    paths.iter().map(|p| HomePath::parse(p)).collect()
}

#[zbus::interface(name = "os.doma.Folders1")]
impl Folders {
    /// Moves a folder of the caller into persistent storage and mounts it in place.
    async fn keep(
        &self,
        path: String,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let path = HomePath::parse(&path)?;
        let person = self.person(&header, emitter.connection()).await?;
        let work = move |helper: &Helper, report: &dyn Report, cancel: &Arc<Cancel>| {
            helper.keep(&person, &path, report, cancel)
        };
        Ok(self.run_long(&header, &emitter, work).await?)
    }

    /// Takes the rule away. The folder stays until the next restart.
    async fn stop_keeping(
        &self,
        path: String,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let path = HomePath::parse(&path)?;
        let person = self.person(&header, bus).await?;
        Ok(self
            .run(move |helper| helper.stop_keeping(&person, &path))
            .await?)
    }

    /// Replaces the list. New folders are moved, and missing ones are stopped.
    async fn set_list(
        &self,
        paths: Vec<String>,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let paths = read_paths(&paths)?;
        let person = self.person(&header, emitter.connection()).await?;
        let work = move |helper: &Helper, report: &dyn Report, cancel: &Arc<Cancel>| {
            helper.set_list(&person, &paths, report, cancel)
        };
        Ok(self.run_long(&header, &emitter, work).await?)
    }

    /// The folders that the next boot mounts.
    async fn list(
        &self,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<Vec<String>, doma_bus::Error> {
        let _running = Running::new(&self.work);
        let person = self.person(&header, bus).await?;
        let list = self.run(move |helper| helper.list(&person)).await?;
        Ok(list.folders.iter().map(ToString::to_string).collect())
    }

    /// Replaces the list of files outside of kept folders that come along to the next boot.
    async fn set_carried(
        &self,
        paths: Vec<String>,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let paths = read_paths(&paths)?;
        let person = self.person(&header, bus).await?;
        Ok(self
            .run(move |helper| helper.set_carried(&person, paths))
            .await?)
    }

    async fn set_carried_files(
        &self,
        paths: Vec<String>,
        regular: Vec<String>,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let paths = read_paths(&paths)?;
        let regular = read_paths(&regular)?;
        let person = self.person(&header, bus).await?;
        Ok(self
            .run(move |helper| helper.set_carried_files(&person, paths, regular))
            .await?)
    }

    /// Temporary files of earlier boots, as a JSON list of `doma_bus::types::Cleared`.
    async fn cleared(
        &self,
        folder: String,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<String, doma_bus::Error> {
        let _running = Running::new(&self.work);
        let folder = HomePath::parse(&folder)?;
        let person = self.person(&header, bus).await?;
        let cleared = self
            .run(move |helper| {
                let cleared = helper.cleared(&person, &folder)?;
                serde_json::to_string(&cleared).map_err(|e| Error::failed(format!("{e}.")))
            })
            .await?;
        Ok(cleared)
    }

    /// Brings one back, and returns where it is now.
    async fn bring_back(
        &self,
        id: String,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<String, doma_bus::Error> {
        let _running = Running::new(&self.work);
        let person = self.person(&header, bus).await?;
        let limits = self.limits(&header, bus).await?;
        Ok(self
            .run(move |helper| {
                if let Some(protected) = &limits {
                    helper.needs_no_click(&person, &id, protected)?;
                }
                helper.bring_back(&person, &id)
            })
            .await?)
    }

    /// Erases these for good.
    async fn erase(
        &self,
        mut ids: Vec<String>,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let person = self.person(&header, bus).await?;
        let limits = self.limits(&header, bus).await?;
        Ok(self
            .run(move |helper| {
                if let Some(protected) = &limits {
                    let mut there = Vec::new();
                    for id in ids {
                        match helper.needs_no_click(&person, &id, protected) {
                            Ok(()) => there.push(id),
                            Err(e) if e.code == Code::NotFound => {}
                            Err(e) => return Err(e),
                        }
                    }
                    ids = there;
                }
                helper.erase(&person, &ids)
            })
            .await?)
    }

    /// Erases what was cleared more than this many days ago, now and at every boot from now on.
    async fn tidy(
        &self,
        days: u32,
        #[zbus(header)] header: message::Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), doma_bus::Error> {
        let _running = Running::new(&self.work);
        let person = self.person(&header, bus).await?;
        Ok(self.run(move |helper| helper.tidy(&person, days)).await?)
    }

    /// Goes to the caller that started the move.
    #[zbus(signal)]
    async fn moving(
        emitter: &SignalEmitter<'_>,
        path: String,
        phase: String,
        done: u64,
        total: u64,
        detail: String,
    ) -> zbus::Result<()>;
}

/// Serves requests on this bus until there has been nothing to do for a while, or until `stop` ends. Then interrupts
/// what is still going on.
pub async fn serve(
    helper: Arc<Helper>,
    bus: connection::Builder<'_>,
    stop: impl Future<Output = ()>,
) -> zbus::Result<()> {
    serve_until(helper, bus, stop, IDLE).await
}

/// Like [`serve`], with another time to wait.
pub async fn serve_until(
    helper: Arc<Helper>,
    bus: connection::Builder<'_>,
    stop: impl Future<Output = ()>,
    idle: Duration,
) -> zbus::Result<()> {
    serve_with(helper, bus, stop, idle, judge()).await
}

/// Like [`serve_until`], with somebody else who says what a click is.
pub async fn serve_with(
    helper: Arc<Helper>,
    bus: connection::Builder<'_>,
    stop: impl Future<Output = ()>,
    idle: Duration,
    judge: Judge,
) -> zbus::Result<()> {
    let work = Arc::new(Work::default());
    let folders = Folders {
        helper: helper.clone(),
        judge,
        work: work.clone(),
    };
    let names = doma_bus::FOLDERS;
    let connection = bus
        .serve_at(names.path, folders)
        .name(names.bus)
        .build()
        .await?;
    // Moves that the helper before this one left in the middle.
    let going_on = {
        let (helper, running) = (helper.clone(), Running::new(&work));
        tokio::task::spawn_blocking(move || {
            helper.go_on();
            drop(running);
        })
    };
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            () = connection.closed() => break,
            () = quiet(&work, idle) => {
                // Give the name back first. Whoever asks from now on gets a new helper, and requests that are already on
                // their way arrive before the bus confirms this.
                connection.release_name(names.bus).await?;
                if work.running.load(Ordering::SeqCst) == 0 {
                    break;
                }
                connection.request_name(names.bus).await?;
            }
        }
    }
    helper.interrupt();
    let _ = going_on.await;
    while work.running.load(Ordering::SeqCst) > 0 {
        work.changed.notified().await;
    }
    // Sends the last answers.
    connection.graceful_shutdown().await;
    Ok(())
}

/// Ends once nothing has been going on for this long.
async fn quiet(work: &Work, idle: Duration) {
    loop {
        while work.running.load(Ordering::SeqCst) > 0 {
            work.changed.notified().await;
        }
        tokio::select! {
            () = tokio::time::sleep(idle) => return,
            () = work.changed.notified() => {}
        }
    }
}
