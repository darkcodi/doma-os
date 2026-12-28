//! A systemd that nobody has: it keeps a list of made-up services, starts and stops them, and says so with the signals of the real
//! one. For tests, and for virtual screens.

use crate::systemd::{Listed, PLACE};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo};
use zbus::{ObjectPath, OwnedObjectPath, Variant};

/// 09:12 on 14 May 2026, in UTC.
const MORNING: u64 = 1_778_749_920_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub about: String,
    pub active: bool,
    pub failed: bool,
    pub masked: bool,
    pub wanted: bool,
    pub triggered: bool,
    pub kind: String,
    pub since: u64,
    pub group: String,
    /// It ends as soon as it starts.
    pub breaks: bool,
    /// It ends, and systemd starts it again and again.
    pub again: bool,
    /// It doesn't want to stop. [`FakeSystemd::give_up`] ends that.
    pub stuck: bool,
    pub stopping: bool,
}

/// One that runs and starts by itself.
pub fn runs(about: &str) -> Unit {
    Unit {
        about: about.into(),
        active: true,
        failed: false,
        masked: false,
        wanted: true,
        triggered: false,
        kind: "simple".into(),
        since: MORNING,
        group: String::new(),
        breaks: false,
        again: false,
        stuck: false,
        stopping: false,
    }
}

/// One that waits until something needs it.
pub fn waits(about: &str) -> Unit {
    Unit {
        active: false,
        wanted: false,
        triggered: true,
        since: 0,
        ..runs(about)
    }
}

#[derive(Default)]
struct World {
    units: BTreeMap<String, Unit>,
    jobs: u32,
    /// What was asked for: `stop docker`.
    asked: Vec<String>,
    /// Who gets its signals, by their names on the bus.
    subscribed: Vec<String>,
}

#[derive(Clone)]
pub struct FakeSystemd {
    world: Arc<Mutex<World>>,
    bus: Connection,
}

impl FakeSystemd {
    /// Serves on this bus, under systemd's name.
    pub async fn serve(
        bus: &Connection,
        units: impl IntoIterator<Item = (impl Into<String>, Unit)>,
    ) -> zbus::Result<FakeSystemd> {
        let world = Arc::new(Mutex::new(World::default()));
        let fake = FakeSystemd {
            world,
            bus: bus.clone(),
        };
        for (name, unit) in units {
            fake.add(&name.into(), unit).await?;
        }
        bus.object_server().at(PLACE, Manager(fake.clone())).await?;
        bus.request_name("org.freedesktop.systemd1").await?;
        Ok(fake)
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn add(&self, name: &str, mut unit: Unit) -> zbus::Result<()> {
        if unit.active {
            unit.group = format!("/system.slice/{name}.service");
        }
        self.world().units.insert(name.into(), unit);
        let server = self.bus.object_server();
        let about = About {
            fake: self.clone(),
            name: name.into(),
        };
        server.at(place(name), about.clone()).await?;
        server.at(place(name), Runs(about)).await?;
        Ok(())
    }

    /// A new one shows up, or one is different.
    pub async fn set(&self, name: &str, unit: Unit) -> zbus::Result<()> {
        let is_new = !self.world().units.contains_key(name);
        if is_new {
            self.add(name, unit).await?;
            let emitter = SignalEmitter::new(&self.bus, PLACE)?;
            return Manager::unit_new(&emitter, format!("{name}.service"), place(name)).await;
        }
        self.world().units.insert(name.into(), unit);
        self.tell(name).await
    }

    /// systemd forgets one, because its file is gone.
    pub async fn remove(&self, name: &str) -> zbus::Result<()> {
        self.world().units.remove(name);
        let server = self.bus.object_server();
        server.remove::<About, _>(place(name)).await?;
        server.remove::<Runs, _>(place(name)).await?;
        let emitter = SignalEmitter::new(&self.bus, PLACE)?;
        Manager::unit_removed(&emitter, format!("{name}.service"), place(name)).await
    }

    /// systemd has waited long enough for one that is stuck, and ends it.
    pub async fn give_up(&self, name: &str) -> zbus::Result<()> {
        let id = {
            let mut world = self.world();
            if let Some(unit) = world.units.get_mut(name) {
                (unit.stuck, unit.stopping, unit.active) = (false, false, false);
            }
            world.jobs
        };
        self.finish(name, id, "done").await
    }

    /// It reads its files again, as after every switch: it forgets all of its units, finds them again, and says so for each of them.
    pub async fn reload(&self) -> zbus::Result<()> {
        let names: Vec<String> = self.world().units.keys().cloned().collect();
        let emitter = SignalEmitter::new(&self.bus, PLACE)?;
        Manager::reloading(&emitter, true).await?;
        for name in &names {
            Manager::unit_removed(&emitter, format!("{name}.service"), place(name)).await?;
        }
        for name in &names {
            Manager::unit_new(&emitter, format!("{name}.service"), place(name)).await?;
        }
        Manager::reloading(&emitter, false).await
    }

    /// It starts itself anew, as after an update, and still knows who gets its signals.
    pub async fn start_anew(&self) -> zbus::Result<()> {
        self.bus.release_name("org.freedesktop.systemd1").await?;
        self.bus.request_name("org.freedesktop.systemd1").await
    }

    async fn finish(&self, name: &str, id: u32, result: &str) -> zbus::Result<()> {
        self.tell(name).await?;
        let job = OwnedObjectPath::try_from(format!("{PLACE}/job/{id}"))?;
        let emitter = SignalEmitter::new(&self.bus, PLACE)?;
        Manager::job_removed(&emitter, id, job, format!("{name}.service"), result.into()).await
    }

    pub fn unit(&self, name: &str) -> Option<Unit> {
        self.world().units.get(name).cloned()
    }

    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.world().asked)
    }

    async fn tell(&self, name: &str) -> zbus::Result<()> {
        let emitter = SignalEmitter::new(&self.bus, place(name))?;
        let changed = std::collections::HashMap::from([("ActiveState", Variant::from("changed"))]);
        let interface = zbus::names::InterfaceName::try_from("org.freedesktop.systemd1.Unit")?;
        fdo::Properties::properties_changed(
            &emitter,
            interface,
            changed,
            std::borrow::Cow::Borrowed(&[]),
        )
        .await
    }

    fn listed(&self, name: &str) -> Listed {
        let none = || OwnedObjectPath::from(ObjectPath::from_static_str_unchecked("/"));
        let unit = self.unit(name);
        let load = match &unit {
            None => "not-found",
            Some(unit) if unit.masked => "masked",
            Some(_) => "loaded",
        };
        let (active, sub) = states(unit.as_ref());
        (
            format!("{name}.service"),
            unit.map_or_else(|| format!("{name}.service"), |unit| unit.about),
            load.into(),
            active.into(),
            sub.into(),
            String::new(),
            place(name),
            0,
            String::new(),
            none(),
        )
    }

    async fn job(&self, name: &str, act: &str) -> fdo::Result<OwnedObjectPath> {
        let name = name.strip_suffix(".service").unwrap_or(name).to_owned();
        let (id, result) = {
            let mut world = self.world();
            world.jobs += 1;
            world.asked.push(format!("{act} {name}"));
            let id = world.jobs;
            let Some(unit) = world.units.get_mut(&name) else {
                return Err(fdo::Error::UnknownObject(format!(
                    "Unit {name}.service not found."
                )));
            };
            if unit.stuck && act != "start" {
                unit.stopping = true;
                (id, None)
            } else {
                let breaks = unit.breaks && act != "stop";
                unit.again = false;
                unit.active = act != "stop" && !breaks;
                unit.failed = breaks;
                unit.since = now();
                unit.group = if unit.active {
                    format!("/system.slice/{name}.service")
                } else {
                    String::new()
                };
                (id, Some(if breaks { "failed" } else { "done" }))
            }
        };
        let job = OwnedObjectPath::try_from(format!("{PLACE}/job/{id}"))
            .map_err(|error| fdo::Error::Failed(error.to_string()))?;
        let fake = self.clone();
        // As the real one: the answer comes first, and then what came of it.
        tokio::spawn(async move {
            let _ = match result {
                Some(result) => fake.finish(&name, id, result).await,
                None => fake.tell(&name).await,
            };
        });
        Ok(job)
    }
}

fn now() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| now.as_micros() as u64)
}

fn states(unit: Option<&Unit>) -> (&'static str, &'static str) {
    match unit {
        Some(unit) if unit.failed => ("failed", "failed"),
        Some(unit) if unit.stopping => ("deactivating", "stop-sigterm"),
        Some(unit) if unit.again => ("activating", "auto-restart"),
        Some(unit) if unit.active && unit.kind == "oneshot" => ("active", "exited"),
        Some(unit) if unit.active => ("active", "running"),
        _ => ("inactive", "dead"),
    }
}

/// How systemd writes a name into a path: everything but letters and digits as `_2e`.
fn place(name: &str) -> OwnedObjectPath {
    let mut path = format!("{PLACE}/unit/");
    for (at, byte) in format!("{name}.service").bytes().enumerate() {
        if byte.is_ascii_alphabetic() || (at > 0 && byte.is_ascii_digit()) {
            path.push(byte.into());
        } else {
            path.push_str(&format!("_{byte:02x}"));
        }
    }
    OwnedObjectPath::try_from(path).expect("only letters, digits and underscores")
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.systemd1")]
enum Odd {
    #[zbus(error)]
    ZBus(zbus::Error),
    AlreadySubscribed(String),
}

struct Manager(FakeSystemd);

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn subscribe(&self, #[zbus(header)] header: zbus::message::Header<'_>) -> Result<(), Odd> {
        let who = header.sender().map(ToString::to_string).unwrap_or_default();
        let mut world = self.0.world();
        if world.subscribed.contains(&who) {
            return Err(Odd::AlreadySubscribed(
                "Client is already subscribed.".into(),
            ));
        }
        world.subscribed.push(who);
        Ok(())
    }

    fn list_units_by_patterns(&self, _states: Vec<String>, _patterns: Vec<String>) -> Vec<Listed> {
        let names: Vec<String> = self.0.world().units.keys().cloned().collect();
        names.iter().map(|name| self.0.listed(name)).collect()
    }

    fn list_units_by_names(&self, names: Vec<String>) -> Vec<Listed> {
        let names = names
            .iter()
            .map(|name| name.strip_suffix(".service").unwrap_or(name));
        names.map(|name| self.0.listed(name)).collect()
    }

    fn list_unit_files_by_patterns(
        &self,
        _states: Vec<String>,
        _patterns: Vec<String>,
    ) -> Vec<(String, String)> {
        Vec::new()
    }

    async fn start_unit(&self, name: String, _mode: String) -> fdo::Result<OwnedObjectPath> {
        self.0.job(&name, "start").await
    }

    async fn stop_unit(&self, name: String, _mode: String) -> fdo::Result<OwnedObjectPath> {
        self.0.job(&name, "stop").await
    }

    async fn restart_unit(&self, name: String, _mode: String) -> fdo::Result<OwnedObjectPath> {
        self.0.job(&name, "restart").await
    }

    #[zbus(signal)]
    async fn reloading(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn unit_new(
        emitter: &SignalEmitter<'_>,
        id: String,
        unit: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn unit_removed(
        emitter: &SignalEmitter<'_>,
        id: String,
        unit: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn job_removed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        job: OwnedObjectPath,
        unit: String,
        result: String,
    ) -> zbus::Result<()>;
}

#[derive(Clone)]
struct About {
    fake: FakeSystemd,
    name: String,
}

impl About {
    fn get(&self) -> Option<Unit> {
        self.fake.unit(&self.name)
    }

    fn list(is_there: bool, name: &str) -> Vec<String> {
        is_there.then(|| name.to_owned()).into_iter().collect()
    }
}

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl About {
    #[zbus(property)]
    fn active_state(&self) -> String {
        states(self.get().as_ref()).0.into()
    }

    #[zbus(property)]
    fn active_enter_timestamp(&self) -> u64 {
        self.get().map_or(0, |unit| unit.since)
    }

    #[zbus(property)]
    fn inactive_enter_timestamp(&self) -> u64 {
        self.get()
            .filter(|unit| !unit.active)
            .map_or(0, |unit| unit.since)
    }

    #[zbus(property)]
    fn wanted_by(&self) -> Vec<String> {
        About::list(
            self.get().is_some_and(|unit| unit.wanted),
            "multi-user.target",
        )
    }

    #[zbus(property)]
    fn triggered_by(&self) -> Vec<String> {
        About::list(
            self.get().is_some_and(|unit| unit.triggered),
            &format!("{}.socket", self.name),
        )
    }
}

struct Runs(About);

#[zbus::interface(name = "org.freedesktop.systemd1.Service")]
impl Runs {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        self.0.get().map(|unit| unit.kind).unwrap_or_default()
    }

    #[zbus(property)]
    fn control_group(&self) -> String {
        self.0.get().map(|unit| unit.group).unwrap_or_default()
    }
}

/// A message bus of its own, which ends with this. Needs `dbus-daemon`.
pub struct Bus {
    pub address: String,
    daemon: std::process::Child,
    folder: std::path::PathBuf,
}

impl Bus {
    pub fn start() -> std::io::Result<Bus> {
        use std::io::BufRead;
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder =
            std::env::temp_dir().join(format!("doma-units-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>"#,
            folder.display()
        );
        let place = folder.join("bus.conf");
        std::fs::write(&place, config)?;
        let mut daemon = std::process::Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(&place)
            .args(["--nofork", "--print-address"])
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let mut address = String::new();
        if let Some(said) = daemon.stdout.take() {
            std::io::BufReader::new(said).read_line(&mut address)?;
        }
        Ok(Bus {
            address: address.trim().into(),
            daemon,
            folder,
        })
    }

    pub async fn connect(&self) -> zbus::Result<Connection> {
        zbus::connection::Builder::address(self.address.as_str())
            .build()
            .await
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
