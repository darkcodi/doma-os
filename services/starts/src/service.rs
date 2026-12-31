//! The list on the system bus, as `os.doma.Starts1`. Every program of the owner can ask here, and most of what it does is about who
//! does.

use crate::keeper::{Keeper, Key};
use crate::kept::{State, Vouched};
use crate::look::Below;
use crate::words;
use doma_bus::{Error, STARTS};
use doma_guard::proof::Bus;
use doma_guard::{Answer, By, Entry, Guard, Kind, Question};
use doma_who::{Chain, Reader};
use std::collections::BTreeSet;
use std::fmt::Display;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};
use zbus::Connection;
use zbus::message::Header;
use zbus::names::UniqueName;
use zbus::object_server::SignalEmitter;

/// Ends the program after this much time without work. The bus starts it again when somebody asks.
const IDLE: Duration = Duration::from_secs(30);
/// Nobody has more to allow at once.
const MOST: usize = 5000;

/// The windows where a click is about this list.
const WINDOWS: [&str; 2] = ["doma-notifications", "doma-settings"];
/// What writes files into the home folder because the owner has asked for it. One that the session starts, such as a window, is known by that.
/// One that systemd starts has to call `doma_guard::prove(&connection, Bus::System)` before `declare`, on the connection that it uses for it,
/// and runs in a unit of its own name (`doma_who::Chain::service_of_doma`).
const WRITERS: [&str; 3] = ["doma-profile-service", "doma-settings", "doma-notepad"];

/// Whoever has sent a message.
pub struct Caller {
    pub user: u32,
    /// A real part of Doma's desktop, such as `doma-settings`, or a service of it that has proven this connection to be its own.
    pub part: Option<String>,
    /// The owner has typed `doma-starts` in a terminal.
    pub typed: bool,
    /// For the log.
    pub by: By,
    /// The process itself, for the guard.
    pub held: OwnedFd,
}

pub type Asking = Pin<Box<dyn Future<Output = Option<Caller>> + Send>>;
/// Finds out which program has sent a message.
pub type Judge = Arc<dyn Fn(Connection, UniqueName<'static>) -> Asking + Send + Sync>;

pub fn judge() -> Judge {
    Arc::new(|bus, sender| {
        Box::pin(async move {
            let (chain, held) = doma_guard::caller(&bus, &Reader::default(), &sender).await?;
            // systemd starts the balloons and the profile service. Their names alone prove nothing.
            let is_proven = chain.service_of_doma().is_some()
                && doma_guard::is_proven(&bus, Bus::System, &sender).await;
            let typed = doma_guard::typed_part(&bus, &chain, &held).await;
            Some(Caller::of(&chain, held, is_proven, typed))
        })
    })
}

impl Caller {
    /// `is_proven`: if this is a service of Doma, then the connection is really its own. `typed`: what `doma_guard::typed_part` says.
    pub fn of(chain: &Chain, held: OwnedFd, is_proven: bool, typed: Option<&str>) -> Caller {
        let service = chain.service_of_doma().filter(|_| is_proven);
        Caller {
            user: chain.first().user,
            part: chain.part_of_doma().or(service).map(Into::into),
            typed: typed == Some("doma-starts"),
            by: By::of(chain),
            held,
        }
    }

    /// Whether the owner does it, by a click in one of these or by typing it.
    fn is_owner(&self, parts: &[&str]) -> Option<Answer> {
        match &self.part {
            Some(part) if parts.contains(&part.as_str()) => Some(Answer::Click),
            // Root can write the list itself. Whoever has become root was asked before that.
            _ if self.typed || self.user == 0 => Some(Answer::Typed),
            _ => None,
        }
    }
}

pub struct Service {
    keeper: Arc<Mutex<Keeper>>,
    /// The owner. Nobody else has anything to do with this.
    user: u32,
    judge: Judge,
    /// Is there as long as the owner hasn't heard about something new.
    note: PathBuf,
    work: Arc<Work>,
}

#[derive(Default)]
struct Work {
    running: AtomicU32,
    changed: Notify,
}

struct Running(Arc<Work>);

impl Running {
    fn new(work: &Arc<Work>) -> Running {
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

fn failed(error: impl Display) -> Error {
    Error::Failed(format!("{error}"))
}

/// Is there while the start of the computer is looked at, and after that only if nobody has got to the end.
pub fn unfinished(note: &Path) -> PathBuf {
    note.with_file_name("unfinished")
}

/// Tells a session that there is something to say, without starting any program for it (`nix/modules/starts.nix`).
pub fn write_note(note: &Path, state: Option<&State>) {
    let has_news = state.is_some_and(|state| words::news(state).is_some());
    let result = match has_news {
        true => std::fs::write(note, ""),
        false => std::fs::remove_file(note),
    };
    if let Err(error) = result
        && has_news
    {
        tracing::warn!("Nobody will hear about this: {error}");
    }
}

impl Service {
    async fn caller(&self, bus: &Connection, header: &Header<'_>) -> Result<Caller, Error> {
        let denied = || Error::Denied("Only the owner of this computer can do that.".into());
        let sender = header.sender().ok_or_else(denied)?.to_owned();
        let caller = (self.judge)(bus.clone(), sender).await.ok_or_else(denied)?;
        match [0, self.user].contains(&caller.user) {
            true => Ok(caller),
            false => Err(denied()),
        }
    }

    /// Files take their time, and others shouldn't wait for them.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Keeper) -> std::io::Result<T> + Send + 'static,
    ) -> Result<T, Error> {
        let keeper = self.keeper.clone().lock_owned().await;
        let done = tokio::task::spawn_blocking(move || work(&keeper)).await;
        done.map_err(failed)?.map_err(failed)
    }

    async fn state(&self) -> Result<Option<State>, Error> {
        let mut state = self.run(Keeper::state).await?;
        if let Some(state) = &mut state
            && unfinished(&self.note).exists()
        {
            state.trouble = Some("It took too long.".into());
        }
        Ok(state)
    }

    async fn changed(&self, bus: &Connection) {
        write_note(&self.note, self.state().await.ok().flatten().as_ref());
        if let Ok(emitter) = SignalEmitter::new(bus, STARTS.path) {
            let _ = Self::starts_changed(&emitter).await;
        }
    }

    /// A line for the owner's log. Without the guard, there is the journal.
    async fn log(&self, bus: &Connection, caller: &Caller, answer: Answer, what: String) {
        let entry = Entry {
            at: jiff::Timestamp::now(),
            kind: Kind::Start,
            program: "Starts by Itself".into(),
            what,
            by: caller.by.clone(),
            answer,
            ..Entry::default()
        };
        let written = async { Guard::on(bus).await?.write(&entry).await };
        if let Err(error) = written.await {
            tracing::debug!("The log doesn't have it: {error}");
        }
    }
}

#[zbus::interface(name = "os.doma.Starts1")]
impl Service {
    async fn list(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<String, Error> {
        let _running = Running::new(&self.work);
        self.caller(bus, &header).await?;
        let state = self.state().await?;
        serde_json::to_string(&words::starts(state.as_ref())).map_err(failed)
    }

    async fn news(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<String, Error> {
        let _running = Running::new(&self.work);
        self.caller(bus, &header).await?;
        let state = self.state().await?;
        serde_json::to_string(&state.as_ref().and_then(words::news)).map_err(failed)
    }

    async fn told(
        &self,
        ids: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let _running = Running::new(&self.work);
        let caller = self.caller(bus, &header).await?;
        // Another program could make sure that nobody hears about it.
        if caller.is_owner(&WINDOWS).is_none() {
            return Err(Error::Denied("Only Doma's balloons say that.".into()));
        }
        let news = self.state().await?.as_ref().and_then(words::news);
        let _ = std::fs::remove_file(unfinished(&self.note));
        self.run(move |keeper| keeper.told(&ids)).await?;
        if let Some(news) = news {
            self.log(bus, &caller, Answer::NotAllowed, news.text).await;
        }
        self.changed(bus).await;
        Ok(())
    }

    async fn allow(
        &self,
        ids: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let _running = Running::new(&self.work);
        let caller = self.caller(bus, &header).await?;
        if ids.len() > MOST {
            return Err(Error::Refused("That is too much at once.".into()));
        }
        let state = self.state().await?.unwrap_or_default();
        let all = words::starts(Some(&state)).away;
        let named: Vec<_> = all
            .iter()
            .filter(|one| one.ids.iter().any(|id| ids.contains(id)))
            .collect();
        let Some(first) = named.first() else {
            return Err(Error::NotFound("That isn't put away any more.".into()));
        };
        let what = match named.len() {
            1 => first.name.clone(),
            many => format!("{} and {} more", first.name, many - 1),
        };
        let answer = match caller.is_owner(&WINDOWS) {
            Some(answer) => answer,
            None => {
                let question = Question {
                    kind: Kind::Start,
                    title: "Starts by Itself".into(),
                    icon: "shield-warning".into(),
                    wants: format!("let this start by itself: {what}"),
                    facts: vec![("File".into(), first.path.clone())],
                    program: "Starts by Itself".into(),
                    what: what.clone(),
                    ..Question::default()
                };
                let verdict = Guard::on(bus).await?.ask(&question, &caller.held).await?;
                if !verdict.answer.is_yes() {
                    return Err(Error::Denied(format!("You didn't allow this: {what}.")));
                }
                Answer::Other
            }
        };
        let results = self.run(move |keeper| keeper.allow(&ids)).await?;
        // The guard has already written down what it has asked.
        if answer != Answer::Other {
            self.log(bus, &caller, answer, what).await;
        }
        self.changed(bus).await;
        match results.into_iter().find_map(Result::err) {
            Some(error) => Err(Error::Failed(doma_guard::clean(&error, 300))),
            None => Ok(()),
        }
    }

    async fn take_back(
        &self,
        ids: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let _running = Running::new(&self.work);
        let caller = self.caller(bus, &header).await?;
        if caller.is_owner(&WINDOWS).is_none() {
            return Err(Error::Denied(
                "Do this in Control Panel, or type it in Terminal.".into(),
            ));
        }
        self.run(move |keeper| {
            let state = keeper.state()?.unwrap_or_default();
            let all = state.allowed.iter();
            let keys: Vec<Key> = all
                .filter(|one| ids.contains(&words::id(&one.path, one.setting.as_ref())))
                .map(|one| (one.path.clone(), one.setting.clone()))
                .collect();
            keeper.take_back(&keys)
        })
        .await?;
        self.changed(bus).await;
        Ok(())
    }

    async fn declare(
        &self,
        paths: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let _running = Running::new(&self.work);
        let caller = self.caller(bus, &header).await?;
        if caller
            .part
            .as_deref()
            .is_none_or(|part| !WRITERS.contains(&part))
        {
            return Err(Error::Denied("Only a window of Doma can say that.".into()));
        }
        let paths = paths.iter().take(MOST);
        let paths: BTreeSet<Below> = paths
            .filter_map(|path| Some(Below::of(Path::new(path.strip_prefix("~/")?))))
            .collect();
        self.run(move |keeper| keeper.declare(&paths)).await?;
        self.changed(bus).await;
        Ok(())
    }

    async fn vouch(
        &self,
        all: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let _running = Running::new(&self.work);
        if self.caller(bus, &header).await?.user != 0 {
            return Err(Error::Denied("Only the guard says that.".into()));
        }
        let all: Vec<Vouched> = serde_json::from_str(&all).map_err(failed)?;
        self.run(move |keeper| keeper.vouch(&all)).await?;
        self.changed(bus).await;
        Ok(())
    }

    #[zbus(signal)]
    async fn starts_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Serves requests on this bus until there has been nothing to do for a while, or until `stop` ends.
pub async fn serve(
    keeper: Keeper,
    user: u32,
    judge: Judge,
    note: PathBuf,
    bus: zbus::connection::Builder<'_>,
    stop: impl Future<Output = ()>,
) -> zbus::Result<()> {
    let work = Arc::new(Work::default());
    let service = Service {
        keeper: Arc::new(Mutex::new(keeper)),
        user,
        judge,
        note,
        work: work.clone(),
    };
    let connection = bus
        .serve_at(STARTS.path, service)
        .name(STARTS.bus)
        .build()
        .await?;
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            () = connection.closed() => break,
            () = quiet(&work) => {
                // Whoever asks from now on gets a new one, and requests that are on their way arrive before the bus confirms this.
                connection.release_name(STARTS.bus).await?;
                if work.running.load(Ordering::SeqCst) == 0 {
                    break;
                }
                connection.request_name(STARTS.bus).await?;
            }
        }
    }
    while work.running.load(Ordering::SeqCst) > 0 {
        work.changed.notified().await;
    }
    connection.graceful_shutdown().await;
    Ok(())
}

async fn quiet(work: &Work) {
    loop {
        while work.running.load(Ordering::SeqCst) > 0 {
            work.changed.notified().await;
        }
        tokio::select! {
            () = tokio::time::sleep(IDLE) => return,
            () = work.changed.notified() => {}
        }
    }
}
