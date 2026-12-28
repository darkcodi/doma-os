//! What systemd runs right now. It says itself when something is different, so nothing here looks again and again.

use futures_util::StreamExt;
use futures_util::future::join_all;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

pub(crate) const PLACE: &str = "/org/freedesktop/systemd1";
const NAME: &str = "org.freedesktop.systemd1";
const UNIT: &str = "org.freedesktop.systemd1.Unit";
const SERVICE: &str = "org.freedesktop.systemd1.Service";
/// A start brings several signals, and one look is enough for them.
const TOGETHER: Duration = Duration::from_millis(120);

/// So many units are asked about at once, with three questions each. A message bus refuses more than 128 without an answer.
const AT_ONCE: usize = 32;

/// What systemd answers about a unit: its name, description, whether it could be read, two states, the one it follows, its place, and
/// the job that works on it.
pub(crate) type Listed = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

#[zbus::proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
pub(crate) trait Manager {
    fn subscribe(&self) -> zbus::Result<()>;
    fn list_units_by_patterns(
        &self,
        states: &[&str],
        patterns: &[&str],
    ) -> zbus::Result<Vec<Listed>>;
    fn list_units_by_names(&self, names: &[&str]) -> zbus::Result<Vec<Listed>>;
    fn list_unit_files_by_patterns(
        &self,
        states: &[&str],
        patterns: &[&str],
    ) -> zbus::Result<Vec<(String, String)>>;
    fn start_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn stop_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn restart_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    #[zbus(signal)]
    fn job_removed(
        &self,
        id: u32,
        job: OwnedObjectPath,
        unit: String,
        result: String,
    ) -> zbus::Result<()>;
}

/// systemd sends most of its signals only to those who have asked for them. Whoever has asked before is told so, and then all is well:
/// the helper does several things over one connection, and systemd remembers it when it starts itself anew.
pub(crate) async fn subscribe(manager: &ManagerProxy<'_>) -> zbus::Result<()> {
    match manager.subscribe().await {
        Err(zbus::Error::MethodError(name, ..)) if name.ends_with(".AlreadySubscribed") => Ok(()),
        done => done,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// It doesn't run, and nothing is wrong.
    Off,
    Starting,
    Running,
    /// It has ended, and systemd starts it again in a moment.
    Restarting,
    Stopping,
    /// It did what it is for, and has ended.
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starts {
    ByItself,
    WhenNeeded,
    Never,
}

/// One service, as systemd knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// Its name, without `.service`.
    pub unit: String,
    /// What its maker says about it, on one line.
    pub about: String,
    pub state: State,
    /// Since when it runs, or since when it doesn't, in microseconds since 1970.
    pub since: Option<i64>,
    pub starts: Starts,
    /// A socket, a name on the bus or a timer starts it.
    pub has_trigger: bool,
    /// It does one thing and ends.
    pub is_once: bool,
    /// Whether systemd has it in memory. Those that only a request brings are files until then.
    pub is_loaded: bool,
    /// Where the kernel counts its memory, below `/sys/fs/cgroup`.
    pub group: Option<String>,
}

/// What a unit says about itself, and what changes only with its file.
#[derive(Debug, Clone, Default)]
struct Facts {
    about: String,
    load: String,
    active: String,
    sub: String,
    entered: u64,
    left: u64,
    /// Something wants it at the start.
    wanted: bool,
    triggered: bool,
    kind: String,
    group: String,
}

struct Reader {
    bus: Connection,
    manager: ManagerProxy<'static>,
    /// By their place on the bus.
    known: HashMap<OwnedObjectPath, (String, Facts)>,
    /// The files, by the name of the service, with the state of each. Read again only if systemd says that they are others.
    files: BTreeMap<String, File>,
}

#[derive(Debug, Clone, Default)]
struct File {
    state: String,
    about: String,
    is_once: bool,
    has_name: bool,
}

/// Follows a service manager until the bus or `tell` ends: the system's on the system bus, or that of whoever is signed in on
/// theirs. `tell` gets all services, first and after every change, and says whether anybody still wants to know. It gets `None` while
/// systemd isn't there: on a virtual screen, or for a moment when an update of the system starts systemd anew.
pub async fn follow(
    bus: &Connection,
    mut tell: impl FnMut(Option<Vec<Service>>) -> bool,
) -> zbus::Result<()> {
    // Listening comes first, or a change in between would be missed.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path_namespace(PLACE)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, bus, None).await?;
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    let mut owners = names
        .receive_name_owner_changed_with_args(&[(0, NAME)])
        .await?;
    let mut is_there = names.name_has_owner(NAME.try_into()?).await?;
    let mut reader = Reader {
        bus: bus.clone(),
        manager: ManagerProxy::new(bus).await?,
        known: HashMap::new(),
        files: BTreeMap::new(),
    };
    let mut last = None;
    let mut is_first = true;
    let mut is_lost = false;
    let mut changed = Changed {
        files: true,
        ..Changed::default()
    };
    loop {
        // What comes while it is read is for the next time. It has to be taken from the bus now: with 64 signals that nobody takes, no
        // answer gets through any more, and each version that is activated brings hundreds.
        let mut next = Changed::default();
        let now = match is_there {
            true => match {
                let look = reader.look(&changed, is_first);
                tokio::pin!(look);
                loop {
                    tokio::select! {
                        looked = &mut look => break looked,
                        Some(signal) = signals.next() => next.note(&signal?),
                    }
                }
            } {
                Ok(services) => Some(services),
                // It starts itself anew in the middle of this, as an update makes it do, and says so in a moment.
                Err(error) => {
                    tracing::info!("systemd doesn't answer: {error}");
                    is_lost = true;
                    None
                }
            },
            false => None,
        };
        if is_first || now != last {
            last = now;
            is_first = false;
            if !tell(last.clone()) {
                return Ok(());
            }
        }
        changed = next;
        while changed.is_nothing() {
            tokio::select! {
                Some(owner) = owners.next() => {
                    is_there = owner.args()?.new_owner.is_some();
                    // Nothing of what was known counts any more, and nobody listens to the new one yet.
                    changed.files = true;
                    is_first = true;
                }
                Some(signal) = signals.next() => changed.note(&signal?),
                else => return Ok(()),
            }
        }
        let end = tokio::time::sleep(TOGETHER);
        tokio::pin!(end);
        loop {
            tokio::select! {
                () = &mut end => break,
                Some(signal) = signals.next() => changed.note(&signal?),
            }
        }
        if std::mem::take(&mut is_lost) {
            changed.files = true;
            is_first = true;
        }
    }
}

#[derive(Default)]
struct Changed {
    units: BTreeSet<String>,
    /// Units have come or gone.
    list: bool,
    files: bool,
}

impl Changed {
    fn is_nothing(&self) -> bool {
        self.units.is_empty() && !self.list && !self.files
    }

    fn note(&mut self, signal: &zbus::Message) {
        let header = signal.header();
        let member = header.member().map(|member| member.to_string());
        match member.as_deref() {
            Some("PropertiesChanged") => {
                let place = header
                    .path()
                    .map(|path| path.to_string())
                    .unwrap_or_default();
                // Services only. systemd writes ".service" like this.
                if place.ends_with("_2eservice") {
                    self.units.insert(place);
                }
            }
            Some("UnitNew" | "UnitRemoved") => {
                let unit = signal.body().deserialize::<(String, OwnedObjectPath)>();
                self.list |= unit.is_ok_and(|(name, _)| name.ends_with(".service"));
            }
            // `true` when it begins to read its files anew, and `false` once it has.
            Some("Reloading") => {
                self.files |= signal
                    .body()
                    .deserialize::<bool>()
                    .is_ok_and(|begins| !begins)
            }
            _ => {}
        }
    }
}

impl Reader {
    async fn look(&mut self, changed: &Changed, is_new: bool) -> zbus::Result<Vec<Service>> {
        if is_new {
            subscribe(&self.manager).await?;
        }
        if changed.files {
            self.known.clear();
            self.read_files().await?;
        }
        self.read(&changed.units).await?;
        Ok(self.services())
    }

    /// Which services have a file. Those that nothing has asked for are known by it alone.
    async fn read_files(&mut self) -> zbus::Result<()> {
        let files = self
            .manager
            .list_unit_files_by_patterns(&[], &["*.service"])
            .await?;
        self.files = tokio::task::spawn_blocking(move || {
            let files = files.into_iter().filter_map(|(path, state)| {
                let name = Path::new(&path)
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".service")?;
                crate::is_name(name).then(|| (name.to_owned(), file(&path, state)))
            });
            files.collect()
        })
        .await
        .unwrap_or_default();
        Ok(())
    }

    /// Reads what is loaded, and asks about those that are new or in `changed`.
    async fn read(&mut self, changed: &BTreeSet<String>) -> zbus::Result<()> {
        let listed = self
            .manager
            .list_units_by_patterns(&[], &["*.service"])
            .await?;
        let mut known = std::mem::take(&mut self.known);
        let mut ask = Vec::new();
        for (name, about, load, active, sub, _, place, ..) in listed {
            let Some(unit) = name
                .strip_suffix(".service")
                .filter(|unit| crate::is_name(unit))
            else {
                continue;
            };
            let before = known.remove(&place);
            let is_same = before.is_some() && !changed.contains(place.as_str());
            let facts = before.map(|(_, facts)| facts).unwrap_or_default();
            let facts = Facts {
                about,
                load,
                active,
                sub,
                ..facts
            };
            if !is_same && facts.load != "not-found" {
                ask.push(place.clone());
            }
            self.known.insert(place, (unit.to_owned(), facts));
        }
        let bus = &self.bus;
        let mut answers = Vec::with_capacity(ask.len());
        for some in ask.chunks(AT_ONCE) {
            answers.extend(
                join_all(some.iter().map(|place| async move {
                    let all = |interface: &'static str| async move {
                        let answer = bus.call_method(
                            Some(NAME),
                            place,
                            Some("org.freedesktop.DBus.Properties"),
                            "GetAll",
                            &interface,
                        );
                        answer
                            .await
                            .ok()?
                            .body()
                            .deserialize::<HashMap<String, OwnedVariant>>()
                            .ok()
                    };
                    // The whole of the second one would let systemd read files of the kernel for each service.
                    let one = |name: &'static str| async move {
                        let question = (SERVICE, name);
                        let answer = bus.call_method(
                            Some(NAME),
                            place,
                            Some("org.freedesktop.DBus.Properties"),
                            "Get",
                            &question,
                        );
                        let value = answer
                            .await
                            .ok()?
                            .body()
                            .deserialize::<OwnedVariant>()
                            .ok()?;
                        String::try_from(value).ok()
                    };
                    futures_util::future::join3(all(UNIT), one("Type"), one("ControlGroup")).await
                }))
                .await,
            );
        }
        for (place, (unit, kind, group)) in ask.iter().zip(answers) {
            // It has gone since then.
            let (Some(unit), Some((_, facts))) = (unit, self.known.get_mut(place)) else {
                continue;
            };
            let number = |name: &str| {
                unit.get(name)
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or(0)
            };
            let any = |name: &str| {
                let list = unit.get(name).map(|value| &**value);
                matches!(list, Some(Variant::Array(list)) if list.iter().next().is_some())
            };
            facts.entered = number("ActiveEnterTimestamp");
            facts.left = number("InactiveEnterTimestamp");
            facts.wanted =
                any("WantedBy") || any("RequiredBy") || any("UpheldBy") || any("BoundBy");
            facts.triggered = any("TriggeredBy");
            facts.kind = kind.unwrap_or_default();
            facts.group = group.unwrap_or_default();
        }
        Ok(())
    }

    /// Sorted by name.
    fn services(&self) -> Vec<Service> {
        let mut all = BTreeMap::new();
        for (unit, facts) in self.known.values() {
            if facts.load != "not-found" {
                all.insert(unit.clone(), self.loaded(unit, facts));
            }
        }
        for (unit, file) in &self.files {
            // An alias is another name for one that is there already.
            if all.contains_key(unit) || unit.ends_with('@') || file.state == "alias" {
                continue;
            }
            let is_off = file.state.starts_with("masked");
            all.insert(
                unit.clone(),
                Service {
                    unit: unit.clone(),
                    about: file.about.clone(),
                    state: State::Off,
                    since: None,
                    starts: if is_off {
                        Starts::Never
                    } else {
                        Starts::WhenNeeded
                    },
                    has_trigger: file.has_name,
                    is_once: file.is_once,
                    is_loaded: false,
                    group: None,
                },
            );
        }
        all.into_values().collect()
    }

    fn loaded(&self, unit: &str, facts: &Facts) -> Service {
        let file = self.files.get(unit);
        let has_trigger =
            facts.triggered || facts.kind == "dbus" || file.is_some_and(|file| file.has_name);
        let state = match (facts.active.as_str(), facts.sub.as_str()) {
            ("active", "exited") => State::Done,
            ("active" | "reloading" | "refreshing", _) => State::Running,
            ("activating", sub) if sub.starts_with("auto-restart") => State::Restarting,
            ("failed", _) => State::Failed,
            ("activating", _) => State::Starting,
            ("deactivating", _) => State::Stopping,
            _ => State::Off,
        };
        let since = match state {
            State::Off | State::Failed => facts.left,
            _ => facts.entered,
        };
        Service {
            unit: unit.to_owned(),
            about: crate::plain(&facts.about),
            state,
            since: i64::try_from(since).ok().filter(|since| *since > 0),
            starts: match facts.load.as_str() {
                "masked" => Starts::Never,
                _ if facts.wanted => Starts::ByItself,
                _ => Starts::WhenNeeded,
            },
            has_trigger,
            is_once: facts.kind == "oneshot",
            is_loaded: true,
            group: Some(facts.group.clone()).filter(|group| !group.is_empty()),
        }
    }
}

/// What a unit file says about a service that isn't loaded.
fn file(path: &str, state: String) -> File {
    let text = std::fs::read(path).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let value = |name: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(name)?.trim().strip_prefix('='))
    };
    File {
        state,
        about: crate::plain(value("Description").unwrap_or_default()),
        is_once: value("Type").is_some_and(|kind| kind.trim() == "oneshot"),
        has_name: value("BusName").is_some_and(|name| !name.trim().is_empty()),
    }
}
