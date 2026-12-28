//! `os.doma.Activation1` without Nix and without a system: it checks what it gets as the real helper does, and remembers
//! which version would be running.
//!
//! Its systems are folders in the store of the screen (see [`crate::store`]). Each has `doma/setup.json`, `snapshot.json` and
//! `hardware.json`, as a real one does, and what the profile service needs to get apps for it. Only the few apps that are a part
//! of the system are in there. The one that runs is `system` beside the home folder, which is what a virtual session takes for
//! `/run/current-system`.

use crate::calls::Calls;
use crate::screen::Screen;
use crate::store::{Store, put_link};
use crate::wishes::{Fail, Wishes};
use doma_activation_helper::change::When;
use doma_activation_helper::flake::Machine;
use doma_activation_helper::helper::prepared_id;
use doma_bus::{Error, types};
use doma_profile::{Activation as Kind, Setup, differences};
use doma_snapshot::{Limits, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// No hardware settings are anywhere near this long.
const MOST_HARDWARE: u64 = 1024 * 1024;

/// The versions of the made-up system: `fake-systems/systems.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Systems {
    generations: Vec<Generation>,
    current: u64,
    booted: u64,
    /// The one that starts after a restart.
    default: u64,
    prepared: BTreeMap<String, Prepared>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Generation {
    number: u64,
    system: PathBuf,
    snapshot: Option<String>,
    time: jiff::Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Prepared {
    snapshot: String,
    system: PathBuf,
}

pub struct Activation {
    shared: Arc<Shared>,
}

struct Shared {
    screen: Screen,
    calls: Calls,
    fail: Option<Fail>,
    folder: PathBuf,
    store: Store,
    systems: Mutex<Systems>,
}

/// What `Prepare` found in the two descriptors.
struct Checked {
    id: String,
    snapshot: String,
    system: PathBuf,
    setup: Setup,
}

impl Activation {
    /// `fail` lets every call of one kind fail, whatever `fake.toml` says.
    pub fn new(screen: Screen, fail: Option<Fail>) -> Result<Activation, String> {
        let store = Store::of(&screen)
            .map_err(|e| format!("{} can't be made: {e}.", screen.store.display()))?;
        let folder = screen.state.join("fake-systems");
        let list = folder.join("systems.json");
        fs::create_dir_all(&folder)
            .map_err(|e| format!("{} can't be made: {e}.", folder.display()))?;
        // After a restart of the screen in the same folder, the versions are those from before.
        let known = fs::read(&list)
            .ok()
            .and_then(|text| serde_json::from_slice::<Systems>(&text).ok())
            .filter(|systems| !systems.generations.is_empty());
        let systems = match known {
            Some(systems) => systems,
            None => {
                // The computer was installed, so something is running. Nobody knows what it was made from, but the apps of
                // the profile are there.
                let system = store
                    .installed()
                    .map_err(|e| format!("The first system can't be made: {e}."))?;
                Systems {
                    generations: vec![Generation {
                        number: 1,
                        system,
                        snapshot: None,
                        time: screen.now(),
                    }],
                    current: 1,
                    booted: 1,
                    default: 1,
                    prepared: BTreeMap::new(),
                }
            }
        };
        let shared = Shared {
            calls: Calls::new("activation", &screen.state),
            screen,
            fail,
            folder,
            store,
            systems: Mutex::new(systems),
        };
        let current = shared.systems().current;
        let system = shared.systems().find(current).map(|g| g.system.clone());
        if let Some(system) = system {
            shared.run_system(&system).map_err(|e| e.to_string())?;
        }
        Ok(Activation {
            shared: Arc::new(shared),
        })
    }
}

impl Shared {
    fn systems(&self) -> MutexGuard<'_, Systems> {
        self.systems.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wishes(&self) -> Result<Wishes, Error> {
        let mut wishes = Wishes::read(&self.screen.state).map_err(Error::Failed)?;
        wishes.fail = self.fail.or(wishes.fail);
        Ok(wishes)
    }

    fn save(&self, systems: &Systems) -> Result<(), Error> {
        let path = self.folder.join("systems.json");
        let new = self.folder.join("systems.json.new");
        let text = serde_json::to_vec(systems).map_err(|e| Error::Failed(e.to_string()))?;
        fs::write(&new, text)
            .and_then(|()| fs::rename(&new, &path))
            .map_err(|e| Error::Failed(format!("{} can't be written: {e}.", path.display())))
    }

    /// Checks both descriptors as the real helper does, down to the hash of every file, and makes the system's folder.
    fn check(&self, snapshot: &OwnedFd, hardware: OwnedFd) -> Result<Checked, Error> {
        let refused = |e: String| Error::Refused(e);
        let mut text = Vec::new();
        fs::File::from(hardware)
            .take(MOST_HARDWARE)
            .read_to_end(&mut text)
            .map_err(|e| refused(format!("The hardware settings can't be read: {e}.")))?;
        let machine = Machine::from_json(&text).map_err(doma_bus::Error::from)?;

        let open = PathBuf::from(format!("/proc/self/fd/{}", snapshot.as_raw_fd()));
        #[derive(Deserialize)]
        struct List {
            id: String,
        }
        let claimed = fs::read(open.join("snapshot.json"))
            .map_err(|e| refused(format!("This isn't a snapshot: snapshot.json: {e}.")))
            .and_then(|text| {
                serde_json::from_slice::<List>(&text)
                    .map_err(|e| refused(format!("This isn't a snapshot: snapshot.json: {e}.")))
            })?
            .id;
        // It becomes the name of a folder.
        if claimed.contains('/') || !claimed.starts_with("sha256-") {
            return Err(refused(
                "This isn't a snapshot: its ID has the wrong form.".into(),
            ));
        }
        let incoming = tempfile::tempdir_in(&self.folder)
            .map_err(|e| Error::Failed(format!("Can't make a folder: {e}.")))?;
        std::os::unix::fs::symlink(&open, incoming.path().join(&claimed))
            .map_err(|e| Error::Failed(format!("Can't make a link: {e}.")))?;
        let copy = Snapshot::copy(
            &claimed,
            incoming.path(),
            &self.folder.join("snapshots"),
            &Limits::default(),
        )
        .map_err(|e| refused(e.to_string()))?;

        let id = prepared_id(&claimed, &machine).map_err(doma_bus::Error::from)?;
        let name = format!("nixos-system-{}", machine.computer);
        let system = self.store.place(&id, &name);
        self.write_system(&copy, &machine, &system)
            .map_err(|e| Error::Failed(format!("{} can't be made: {e}.", system.display())))?;
        Ok(Checked {
            id,
            snapshot: claimed,
            system,
            setup: copy.setup,
        })
    }

    fn write_system(
        &self,
        copy: &Snapshot,
        machine: &Machine,
        system: &Path,
    ) -> std::io::Result<()> {
        let doma = system.join("doma");
        fs::create_dir_all(&doma)?;
        for name in ["setup.json", "snapshot.json"] {
            fs::write(doma.join(name), fs::read(copy.folder.join(name))?)?;
        }
        let machine = machine.to_json().map_err(std::io::Error::other)?;
        fs::write(doma.join("hardware.json"), machine)?;
        let lock = fs::read_to_string(copy.folder.join("flake.lock")).ok();
        let apps = &copy.setup.software.apps;
        self.store.furnish(system, lock.as_deref(), apps)
    }

    /// Makes this the system that runs, in one step, as the real `/run/current-system` changes.
    fn run_system(&self, system: &Path) -> Result<(), Error> {
        let link = self.screen.beside("system");
        put_link(system, &link)
            .map_err(|e| Error::Failed(format!("{} can't be changed: {e}.", link.display())))
    }

    /// Whether something in this setup only works after a restart, compared with what the computer was started with.
    fn needs_restart(&self, setup: &Setup, wishes: &Wishes) -> bool {
        if wishes.needs_restart {
            return true;
        }
        let systems = self.systems();
        // Nobody knows what the first version was made from. Then whatever runs has to do.
        let old = [systems.booted, systems.current].map(|number| systems.find(number).cloned());
        drop(systems);
        old.into_iter()
            .flatten()
            .find_map(|generation| read_setup(&generation.system))
            .is_some_and(|old| {
                differences(&old, setup)
                    .iter()
                    .any(|difference| difference.activation == Kind::Reboot)
            })
    }

    async fn prepare(
        self: &Arc<Self>,
        snapshot: OwnedFd,
        hardware: OwnedFd,
        tell: &Tell<'_>,
    ) -> Result<types::Prepared, Error> {
        let wishes = self.wishes()?;
        let shared = Arc::clone(self);
        // Hashing a large snapshot takes a while, and the other calls don't have to wait for it.
        let checked = tokio::task::spawn_blocking(move || shared.check(&snapshot, hardware)).await;
        let checked = checked.map_err(|e| Error::Failed(e.to_string()))??;
        if !self.systems().prepared.contains_key(&checked.id) {
            let step = wishes.takes() / 4;
            tell.say(&checked.id, "Working out what changes", -1).await;
            tokio::time::sleep(step).await;
            for percent in [0, 40, 80] {
                tell.say(&checked.id, "Building", percent).await;
                tokio::time::sleep(step).await;
            }
            if wishes.fail == Some(Fail::Prepare) {
                return Err(Error::BuildFailed(
                    "This version couldn't be built. The running system is unchanged.\n\nerror: this build was asked to \
                     fail"
                        .into(),
                ));
            }
            tell.say(&checked.id, "Building", 100).await;
        }
        let needs_restart = self.needs_restart(&checked.setup, &wishes);
        // Whoever compares the systems, as History does, finds the same there.
        let differs = checked.system.join("kernel");
        match needs_restart {
            true => fs::write(&differs, &checked.id)
                .map_err(|e| Error::Failed(format!("{}: {e}", differs.display())))?,
            false => drop(fs::remove_file(&differs)),
        }
        let mut systems = self.systems();
        systems.prepared.insert(
            checked.id.clone(),
            Prepared {
                snapshot: checked.snapshot.clone(),
                system: checked.system.clone(),
            },
        );
        self.save(&systems)?;
        Ok(types::Prepared {
            id: checked.id,
            snapshot: checked.snapshot,
            system: checked.system.display().to_string(),
            needs_restart,
            restarts: Vec::new(),
            reasons: needs_restart.then(|| "kernel".into()).into_iter().collect(),
        })
    }

    async fn switch(&self, prepared: &str, when: &str) -> Result<(), Error> {
        let when = When::parse(when).map_err(doma_bus::Error::from)?;
        let known = self.systems().prepared.get(prepared).cloned();
        let Prepared { snapshot, system } = known.ok_or_else(|| {
            Error::NotFound(
                "This version isn't ready to be activated. It has to be built first.".into(),
            )
        })?;
        self.make_newest(system, Some(snapshot), when).await
    }

    async fn switch_again(&self, number: u64, when: &str) -> Result<(), Error> {
        let when = When::parse(when).map_err(doma_bus::Error::from)?;
        let found = self.systems().find(number).cloned();
        let found = found
            .ok_or_else(|| Error::NotFound("This version isn't on the disk any more.".into()))?;
        self.make_newest(found.system, found.snapshot, when).await
    }

    async fn make_newest(
        &self,
        system: PathBuf,
        snapshot: Option<String>,
        when: When,
    ) -> Result<(), Error> {
        self.start(&system, when).await?;
        let mut systems = self.systems();
        // As with a real one: the same system twice in a row is one version.
        let same = systems
            .find(systems.default)
            .filter(|generation| generation.system == system)
            .map(|generation| generation.number);
        let number = same.unwrap_or_else(|| systems.newest() + 1);
        if same.is_none() {
            systems.generations.push(Generation {
                number,
                system: system.clone(),
                snapshot,
                time: self.screen.now(),
            });
        }
        systems.go(number, when);
        crate::cups::activated(&system);
        self.save(&systems)
    }

    async fn go_to(&self, number: u64, when: &str) -> Result<(), Error> {
        let when = When::parse(when).map_err(doma_bus::Error::from)?;
        let found = self.systems().find(number).map(|g| g.system.clone());
        let system = found
            .ok_or_else(|| Error::NotFound("This version isn't on the disk any more.".into()))?;
        self.start(&system, when).await?;
        let mut systems = self.systems();
        systems.go(number, when);
        self.save(&systems)
    }

    /// Takes as long as services take to restart, and fails if it should.
    async fn start(&self, system: &Path, when: When) -> Result<(), Error> {
        let wishes = self.wishes()?;
        // Like the real helper: whoever goes to the system that runs has nothing to restart for.
        let runs = {
            let systems = self.systems();
            let running = systems.find(systems.current);
            running.is_some_and(|running| running.system == system)
        };
        if when == When::Now && !runs {
            let restart = match read_setup(system) {
                Some(setup) => self.needs_restart(&setup, &wishes),
                None => wishes.needs_restart,
            };
            if restart {
                return Err(Error::Refused(
                    "This version changes the kernel, so it can only start with a restart.".into(),
                ));
            }
        }
        tokio::time::sleep(wishes.takes()).await;
        if wishes.fail == Some(Fail::Switch) {
            return Err(Error::Failed(
                "The new version didn't start. Doma went back to the version before.".into(),
            ));
        }
        if when == When::Now {
            self.run_system(system)?;
        }
        Ok(())
    }

    /// The same rule as in the real helper: what runs, what was started, what starts next, the newest, and the one before
    /// each of them always stay.
    fn tidy(&self, days: u32) -> Result<u32, Error> {
        let now = self.screen.now();
        let mut systems = self.systems();
        let mut stay = BTreeSet::from([systems.newest()]);
        for number in [systems.current, systems.booted, systems.default] {
            stay.insert(number);
            let before = systems.generations.iter().map(|g| g.number);
            stay.extend(before.filter(|other| *other < number).max());
        }
        let age = i64::from(days) * 24 * 60 * 60;
        let all = systems.generations.clone();
        let replaced: BTreeMap<u64, i64> = all
            .windows(2)
            .map(|pair| (pair[0].number, pair[1].time.as_second()))
            .collect();
        systems.generations.retain(|generation| {
            stay.contains(&generation.number)
                || replaced
                    .get(&generation.number)
                    .is_none_or(|when| now.as_second().saturating_sub(*when) < age)
        });
        let removed = all.len() - systems.generations.len();
        self.save(&systems)?;
        Ok(u32::try_from(removed).unwrap_or(u32::MAX))
    }

    fn list(&self) -> Vec<types::Generation> {
        let systems = self.systems();
        let list = systems.generations.iter().rev();
        list.map(|generation| types::Generation {
            number: generation.number,
            system: generation.system.display().to_string(),
            snapshot: generation.snapshot.clone(),
            time: generation.time.to_string(),
            current: generation.number == systems.current,
            booted: generation.number == systems.booted,
        })
        .collect()
    }
}

impl Systems {
    fn find(&self, number: u64) -> Option<&Generation> {
        self.generations.iter().find(|g| g.number == number)
    }

    fn newest(&self) -> u64 {
        self.generations.iter().map(|g| g.number).max().unwrap_or(0)
    }

    fn go(&mut self, number: u64, when: When) {
        self.default = number;
        if when == When::Now {
            self.current = number;
        }
    }
}

/// Sends the progress to whoever asked, and to nobody else, as the real one does.
struct Tell<'a>(SignalEmitter<'a>);

impl Tell<'_> {
    async fn say(&self, id: &str, text: &str, percent: i32) {
        if let Err(e) = self.0.preparing(id.into(), text.into(), percent).await {
            eprintln!("The caller can't be told how far it is: {e}");
        }
    }
}

fn read_setup(system: &Path) -> Option<Setup> {
    serde_json::from_slice(&fs::read(system.join("doma/setup.json")).ok()?).ok()
}

fn to_text(value: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|e| Error::Failed(e.to_string()))
}

#[zbus::interface(name = "os.doma.Activation1")]
impl Activation {
    async fn prepare(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
    ) -> Result<String, Error> {
        let tell = Tell(match header.sender() {
            Some(caller) => emitter.set_destination(caller.to_owned().into()),
            None => emitter,
        });
        let prepared = self
            .shared
            .prepare(snapshot.into(), hardware.into(), &tell)
            .await;
        let answer = self.shared.calls.note("Prepare", json!([]), prepared)?;
        to_text(&answer)
    }

    async fn switch(&self, prepared: String, when: String) -> Result<(), Error> {
        let done = self.shared.switch(&prepared, &when).await;
        let arguments = json!([prepared, when]);
        self.shared.calls.note("Switch", arguments, done)
    }

    async fn generations(&self) -> Result<String, Error> {
        let list = self
            .shared
            .calls
            .note("Generations", json!([]), Ok(self.shared.list()))?;
        to_text(&list)
    }

    async fn go_to(&self, generation: u64, when: String) -> Result<(), Error> {
        let done = self.shared.go_to(generation, &when).await;
        let arguments = json!([generation, when]);
        self.shared.calls.note("GoTo", arguments, done)
    }

    async fn switch_again(&self, generation: u64, when: String) -> Result<(), Error> {
        let done = self.shared.switch_again(generation, &when).await;
        let arguments = json!([generation, when]);
        self.shared.calls.note("SwitchAgain", arguments, done)
    }

    async fn name_versions(&self, names: Vec<(u64, String)>) -> Result<(), Error> {
        self.shared
            .calls
            .note("NameVersions", json!([names]), Ok(()))
    }

    /// What the menu before the start would offer. A screen never starts, so it is only written down.
    async fn offer_versions(
        &self,
        here: u32,
        versions: Vec<(u32, i64, String, String)>,
    ) -> Result<(), Error> {
        self.shared
            .calls
            .note("OfferVersions", json!([here, versions]), Ok(()))
    }

    /// Starts and stops the made-up ones of `doma-fake systemd`, if somebody has started that.
    async fn service(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        name: String,
        act: String,
    ) -> Result<(), Error> {
        let done = match doma_units::act::Act::parse(&act) {
            Some(act) => doma_units::act::act(bus, &name, act).await,
            None => Err(doma_units::act::Refusal::Refused(
                "It isn't start, stop or restart.".into(),
            )),
        };
        let done = done.map_err(|refusal| Error::Refused(refusal.text().into()));
        self.shared.calls.note("Service", json!([name, act]), done)
    }

    async fn tidy(&self, days: u32) -> Result<u32, Error> {
        let removed = self.shared.tidy(days);
        self.shared
            .calls
            .note("Tidy", Value::from(vec![days]), removed)
    }

    #[zbus(signal)]
    async fn preparing(
        emitter: &SignalEmitter<'_>,
        prepared: String,
        text: String,
        percent: i32,
    ) -> zbus::Result<()>;
}
