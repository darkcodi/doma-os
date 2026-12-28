//! Keeps a [`Mirror`] of a service up to date, from its signals alone.
//!
//! The service is read once when it appears. After that, nothing happens until it says that something changed. It may be
//! slow, go away and come back at any time: what it says late still counts, and what is older than what is known doesn't.

use crate::mirror::{Mirror, Values};
use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, SelectAll};
use futures_util::{FutureExt, StreamExt};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use zbus::message::{Message, Sequence, Type};
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, fdo::DBusProxy};

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// Signals that may wait while the service is being read. With more than that, reading starts over.
const EARLY: usize = 4096;

/// What to follow.
pub(crate) struct Plan {
    /// Its name on the bus.
    pub service: &'static str,
    pub source: Source,
    /// Everything else that the service shows is ignored.
    pub interfaces: &'static [&'static str],
    pub details: Option<Details>,
}

/// Where the objects are.
#[derive(Clone)]
pub(crate) enum Source {
    /// Below an `ObjectManager` at this path, which lists them.
    Tree(&'static str),
    /// These, each with one interface.
    Objects(Vec<(String, &'static str)>),
    /// Those that a service without an `ObjectManager` names when it is asked.
    Listed(Listed),
}

/// Of these, `manager` and `more` are always there, each with one interface.
#[derive(Clone, Copy)]
pub(crate) struct Listed {
    pub manager: (&'static str, &'static str),
    /// A method of the manager. It takes nothing and gives the paths of all others.
    pub method: &'static str,
    /// Signals of the manager that say that there is one more, or one less.
    pub changed: &'static [&'static str],
    pub more: (&'static str, &'static str),
    /// All others are below this path and have the interface of `more`.
    pub below: &'static str,
}

/// Something that a service gives out only when asked, for every object with an interface. It has the form
/// `a{sa{sv}}`, and each part of it is in the mirror as an interface called [`part`].
#[derive(Clone, Copy)]
pub(crate) struct Details {
    pub interface: &'static str,
    pub method: &'static str,
    /// The signal that says they are different now.
    pub changed: &'static str,
}

/// The name in the mirror for a part of the [`Details`].
macro_rules! part {
    ($name:literal) => {
        concat!("details:", $name)
    };
}
pub(crate) use part;

const PART: &str = "details:";

/// Takes the news. It runs between two signals, so it must not wait.
pub(crate) trait Listener: Send + 'static {
    /// How things are now. `None` while the service isn't there.
    fn update(&mut self, mirror: Option<&Mirror>);
    /// Any other signal of the service.
    fn signal(&mut self, _message: &Message) {}
}

/// A running task that ends with this value.
#[derive(Debug)]
pub(crate) struct Task(JoinHandle<()>);

impl Task {
    pub fn spawn(work: impl Future<Output = ()> + Send + 'static) -> Task {
        Task(tokio::spawn(work))
    }

    /// The same for somebody who isn't inside of the runtime, such as a window.
    pub fn spawn_on(runtime: &Handle, work: impl Future<Output = ()> + Send + 'static) -> Task {
        let _inside = runtime.enter();
        Task::spawn(work)
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A service that is being followed, for as long as this value is there.
#[derive(Debug)]
pub(crate) struct Following {
    mirror: Arc<Mutex<Mirror>>,
    known: watch::Receiver<bool>,
    owner: watch::Receiver<Option<String>>,
    _task: Task,
}

impl Following {
    pub fn start(connection: &Connection, plan: Plan, listener: impl Listener) -> Following {
        let mirror = Arc::default();
        let (tell_known, known) = watch::channel(false);
        let (tell_owner, owner) = watch::channel(None);
        let run = run(
            connection.clone(),
            plan,
            Arc::clone(&mirror),
            tell_known,
            tell_owner,
            listener,
        );
        let task = Task::spawn(async move {
            if let Err(e) = run.await {
                tracing::warn!("a service can't be followed on the bus: {e}");
            }
        });
        Following {
            mirror,
            known,
            owner,
            _task: task,
        }
    }

    /// The name of the connection that the service has now.
    pub fn owner(&self) -> Option<String> {
        self.owner.borrow().clone()
    }

    /// Waits until the service has been read or is known to be missing, but not longer than this.
    pub async fn known(&self, patience: Duration) {
        let mut known = self.known.clone();
        let _ = tokio::time::timeout(patience, known.wait_for(|known| *known)).await;
    }

    pub fn mirror(&self) -> MutexGuard<'_, Mirror> {
        lock(&self.mirror)
    }
}

fn lock(mirror: &Mutex<Mirror>) -> MutexGuard<'_, Mirror> {
    // Every change to a mirror is complete, so it is whole even if a thread died while it had the lock.
    mirror.lock().unwrap_or_else(|e| e.into_inner())
}

/// What reading a service gave.
struct Read {
    /// The connection that answered.
    from: Option<String>,
    /// Path, interface and properties, and when that was true.
    parts: Vec<(String, String, Values, Sequence)>,
}

type Parts = HashMap<String, Values>;

struct Follower<L> {
    connection: Connection,
    plan: Plan,
    mirror: Arc<Mutex<Mirror>>,
    known: watch::Sender<bool>,
    listener: L,
    /// The connection that the service has now. Signals from others don't count.
    owner: watch::Sender<Option<String>>,
    /// The mirror holds what the service said.
    there: bool,
    reading: Option<BoxFuture<'static, zbus::Result<Read>>>,
    /// Signals that came while reading.
    early: Vec<Message>,
    asking: FuturesUnordered<BoxFuture<'static, (String, u64, zbus::Result<Parts>)>>,
    /// The latest request for the details of each object. Answers to earlier ones are out of date.
    asked: HashMap<String, u64>,
    count: u64,
}

/// What a signal leads to. Of several, the greatest counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Effect {
    Nothing,
    Changed,
    ReadAgain,
}

async fn run(
    connection: Connection,
    plan: Plan,
    mirror: Arc<Mutex<Mirror>>,
    known: watch::Sender<bool>,
    owner: watch::Sender<Option<String>>,
    mut listener: impl Listener,
) -> zbus::Result<()> {
    // Listen first and read then, so that nothing falls in between.
    let listening = async {
        let bus = DBusProxy::new(&connection).await?;
        let owners = bus
            .receive_name_owner_changed_with_args(&[(0, plan.service)])
            .await?;
        zbus::Result::Ok((owners, signals(&connection, &plan).await?))
    };
    let (mut owners, mut signals) = match listening.await {
        Ok(streams) => streams,
        Err(e) => {
            listener.update(None);
            known.send_replace(true);
            return Err(e);
        }
    };
    let mut follower = Follower {
        connection,
        plan,
        mirror,
        known,
        listener,
        owner,
        there: false,
        reading: None,
        early: Vec::new(),
        asking: FuturesUnordered::new(),
        asked: HashMap::new(),
        count: 0,
    };
    follower.read();
    loop {
        tokio::select! {
            biased;
            change = owners.next() => {
                let Some(change) = change else { break };
                if let Ok(args) = change.args() {
                    let owner = args.new_owner().as_ref().map(|name| name.to_string());
                    follower.owner_changed(owner);
                }
            }
            read = async { follower.reading.as_mut().expect("checked below").await },
                if follower.reading.is_some() => {
                follower.reading = None;
                follower.has_read(read);
            }
            Some((path, count, parts)) = follower.asking.next() => {
                follower.has_details(path, count, parts);
            }
            message = signals.next() => {
                let Some(message) = message else { break };
                // Services often send several changes at once. They make one update.
                let mut messages = vec![message];
                while let Some(Some(message)) = signals.next().now_or_never() {
                    messages.push(message);
                }
                // Each object has a queue of its own. This puts them back in the order in which they were sent.
                messages.sort_by_key(|message| message.as_ref().ok().map(Message::recv_position));
                let effects = messages.into_iter().map(|message| follower.message(message));
                let effect = effects.max().unwrap_or(Effect::Nothing);
                follower.after(effect);
            }
        }
    }
    follower.gone();
    Ok(())
}

/// Everything that the service sends, or everything about the objects that count if they are known.
async fn signals(connection: &Connection, plan: &Plan) -> zbus::Result<SelectAll<MessageStream>> {
    let rule = || {
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(plan.service)
    };
    let rules = match &plan.source {
        Source::Tree(_) => vec![rule().build()?],
        Source::Listed(listed) => vec![
            rule().path(listed.manager.0).build()?,
            rule().path_namespace(listed.below).build()?,
        ],
        Source::Objects(objects) => {
            let mut paths: Vec<&str> = objects.iter().map(|(path, _)| path.as_str()).collect();
            paths.sort_unstable();
            paths.dedup();
            paths
                .into_iter()
                .map(|path| rule().path(path).build())
                .collect::<zbus::Result<_>>()?
        }
    };
    let mut signals = SelectAll::new();
    for rule in rules {
        signals
            .push(MessageStream::for_match_rule(rule, connection, NonZeroUsize::new(256)).await?);
    }
    Ok(signals)
}

impl<L: Listener> Follower<L> {
    /// Starts to read everything. This has no deadline: a service that answers late is there from then on.
    fn read(&mut self) {
        let connection = self.connection.clone();
        let service = self.plan.service;
        self.early.clear();
        self.reading = Some(match self.plan.source.clone() {
            Source::Tree(root) => {
                read_tree(connection, service, root, self.plan.interfaces).boxed()
            }
            Source::Objects(objects) => read_objects(connection, service, objects).boxed(),
            Source::Listed(listed) => read_listed(connection, service, listed).boxed(),
        });
    }

    fn has_read(&mut self, read: zbus::Result<Read>) {
        let read = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::info!("{} doesn't answer: {e}", self.plan.service);
                self.early.clear();
                self.gone();
                return;
            }
        };
        self.owner.send_replace(read.from);
        let mut as_of = HashMap::new();
        let mut mirror = Mirror::default();
        for (path, interface, values, position) in read.parts {
            mirror.put(&path, &interface, values);
            as_of.insert(path, position);
        }
        *lock(&self.mirror) = mirror;
        self.there = true;
        self.asked.clear();
        self.asking.clear();
        if let Some(details) = self.plan.details {
            let paths: Vec<String> = lock(&self.mirror)
                .with(details.interface)
                .map(|object| object.path.to_owned())
                .collect();
            for path in paths {
                self.ask(path, details);
            }
        }
        // What came before the answer is in it already. Applying it again would bring back older values.
        let mut effect = Effect::Changed;
        for message in std::mem::take(&mut self.early) {
            let known = message
                .header()
                .path()
                .and_then(|path| as_of.get(path.as_str()));
            let first = as_of.values().min();
            if known
                .or(first)
                .is_none_or(|at| message.recv_position() > *at)
            {
                effect = effect.max(self.apply(&message));
            }
        }
        self.after(effect);
    }

    fn owner_changed(&mut self, owner: Option<String>) {
        if owner == *self.owner.borrow() && self.there {
            return;
        }
        let gone = owner.is_none();
        self.owner.send_replace(owner);
        if gone {
            self.reading = None;
            self.gone();
        } else {
            self.read();
        }
    }

    fn gone(&mut self) {
        *lock(&self.mirror) = Mirror::default();
        self.there = false;
        self.asked.clear();
        self.asking.clear();
        self.early.clear();
        self.listener.update(None);
        self.known.send_replace(true);
    }

    fn message(&mut self, message: zbus::Result<Message>) -> Effect {
        let Ok(message) = message else {
            return Effect::Nothing;
        };
        if self.reading.is_some() {
            if self.early.len() < EARLY {
                self.early.push(message);
                return Effect::Nothing;
            }
            return Effect::ReadAgain;
        }
        self.apply(&message)
    }

    fn after(&mut self, effect: Effect) {
        match effect {
            Effect::Nothing => {}
            Effect::ReadAgain => self.read(),
            // The first update waits until it is complete, so that nothing jumps when an app opens.
            Effect::Changed if !*self.known.borrow() && !self.asking.is_empty() => {}
            Effect::Changed => {
                self.listener.update(Some(&lock(&self.mirror)));
                self.known.send_replace(true);
            }
        }
    }

    fn apply(&mut self, message: &Message) -> Effect {
        let header = message.header();
        let sender = header.sender().map(|name| name.as_str());
        if sender.is_none() || sender != self.owner.borrow().as_deref() || !self.there {
            return Effect::Nothing;
        }
        let (Some(path), Some(interface), Some(member)) =
            (header.path(), header.interface(), header.member())
        else {
            return Effect::Nothing;
        };
        let counts = |interface: &str| self.plan.interfaces.contains(&interface);
        let body = message.body();
        match (interface.as_str(), member.as_str()) {
            (PROPERTIES, "PropertiesChanged") => {
                type Changes = (String, Values, Vec<String>);
                let Ok((interface, changed, gone)) = body.deserialize::<Changes>() else {
                    return Effect::Nothing;
                };
                if !counts(&interface)
                    || !lock(&self.mirror).change(path.as_str(), &interface, changed, &gone)
                {
                    return Effect::Nothing;
                }
                // Services with an object manager name what doesn't exist any more. The others name what has to be asked for.
                match self.plan.source {
                    Source::Objects(_) | Source::Listed(_) if !gone.is_empty() => Effect::ReadAgain,
                    _ => Effect::Changed,
                }
            }
            (OBJECT_MANAGER, "InterfacesAdded") => {
                let Ok((path, added)) = body.deserialize::<(OwnedObjectPath, Parts)>() else {
                    return Effect::Nothing;
                };
                let mut effect = Effect::Nothing;
                let mut ask = None;
                for (interface, values) in added {
                    if counts(&interface) {
                        lock(&self.mirror).put(path.as_str(), &interface, values);
                        effect = Effect::Changed;
                        ask = ask.or(self.plan.details.filter(|d| d.interface == interface));
                    }
                }
                if let Some(details) = ask {
                    self.ask(path.to_string(), details);
                }
                effect
            }
            (OBJECT_MANAGER, "InterfacesRemoved") => {
                let Ok((path, removed)) = body.deserialize::<(OwnedObjectPath, Vec<String>)>()
                else {
                    return Effect::Nothing;
                };
                let details = self.plan.details.is_some_and(|details| {
                    removed
                        .iter()
                        .any(|interface| interface == details.interface)
                });
                if details {
                    self.asked.remove(path.as_str());
                }
                let gone = |interface: &str| {
                    removed.iter().any(|removed| removed == interface)
                        || (details && interface.starts_with(PART))
                };
                match lock(&self.mirror).remove(path.as_str(), gone) {
                    true => Effect::Changed,
                    false => Effect::Nothing,
                }
            }
            (interface, member) => {
                if let Some(details) = self.plan.details
                    && details.interface == interface
                    && details.changed == member
                {
                    self.ask(path.to_string(), details);
                }
                if let Source::Listed(listed) = &self.plan.source
                    && listed.manager.1 == interface
                    && listed.changed.contains(&member)
                {
                    return Effect::ReadAgain;
                }
                self.listener.signal(message);
                Effect::Nothing
            }
        }
    }

    fn ask(&mut self, path: String, details: Details) {
        self.count += 1;
        let count = self.count;
        self.asked.insert(path.clone(), count);
        let connection = self.connection.clone();
        let service = self.plan.service;
        self.asking.push(
            async move {
                let (interface, method) = (details.interface, details.method);
                let answer = connection
                    .call_method(Some(service), path.as_str(), Some(interface), method, &())
                    .await
                    .and_then(|reply| reply.body().deserialize::<Parts>());
                (path, count, answer)
            }
            .boxed(),
        );
    }

    fn has_details(&mut self, path: String, count: u64, parts: zbus::Result<Parts>) {
        if self.asked.get(&path) == Some(&count) {
            self.asked.remove(&path);
            match parts {
                Ok(parts) => {
                    let mut mirror = lock(&self.mirror);
                    mirror.remove(&path, |interface| interface.starts_with(PART));
                    for (name, values) in parts {
                        mirror.put(&path, &format!("{PART}{name}"), values);
                    }
                }
                // It went away again, or belongs to another account.
                Err(e) => tracing::debug!("{} says nothing about {path}: {e}", self.plan.service),
            }
        }
        self.after(Effect::Changed);
    }
}

async fn read_tree(
    connection: Connection,
    service: &'static str,
    root: &'static str,
    interfaces: &'static [&'static str],
) -> zbus::Result<Read> {
    let reply = connection
        .call_method(
            Some(service),
            root,
            Some(OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let objects: HashMap<OwnedObjectPath, Parts> = reply.body().deserialize()?;
    let mut parts = Vec::new();
    for (path, object) in objects {
        for (interface, values) in object {
            if interfaces.contains(&interface.as_str()) {
                parts.push((path.to_string(), interface, values, reply.recv_position()));
            }
        }
    }
    Ok(Read {
        from: sender(&reply),
        parts,
    })
}

async fn read_listed(
    connection: Connection,
    service: &'static str,
    listed: Listed,
) -> zbus::Result<Read> {
    let (path, interface) = listed.manager;
    let paths: Vec<OwnedObjectPath> = connection
        .call_method(Some(service), path, Some(interface), listed.method, &())
        .await?
        .body()
        .deserialize()?;
    let always =
        [listed.manager, listed.more].map(|(path, interface)| (path.to_owned(), interface));
    let others = paths
        .into_iter()
        .map(|path| (path.to_string(), listed.more.1));
    // One that has gone since is just missing, and its signal is on the way.
    read_objects(
        connection,
        service,
        always.into_iter().chain(others).collect(),
    )
    .await
}

async fn read_objects(
    connection: Connection,
    service: &'static str,
    objects: Vec<(String, &'static str)>,
) -> zbus::Result<Read> {
    let mut read = Read {
        from: None,
        parts: Vec::new(),
    };
    let mut last = zbus::Error::Failure("it has nothing to read".into());
    for (path, interface) in objects {
        let reply = connection
            .call_method(
                Some(service),
                path.as_str(),
                Some(PROPERTIES),
                "GetAll",
                &interface,
            )
            .await;
        match reply.and_then(|reply| Ok((reply.body().deserialize::<Values>()?, reply))) {
            Ok((values, reply)) => {
                read.from = sender(&reply);
                let position = reply.recv_position();
                read.parts
                    .push((path, interface.to_owned(), values, position));
            }
            Err(e) => last = e,
        }
    }
    match read.parts.is_empty() {
        true => Err(last),
        false => Ok(read),
    }
}

fn sender(message: &Message) -> Option<String> {
    message.header().sender().map(|name| name.to_string())
}
