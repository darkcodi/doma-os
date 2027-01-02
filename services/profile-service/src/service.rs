//! What every request shares: the last good state of the profile, one writer at a time, and what gets told.

use crate::apps::Apps;
use crate::builds::Builds;
use crate::changes::Keeper;
use crate::error::{Failure, Result};
use crate::jobs::Jobs;
use crate::layers::{self, Layered};
use crate::others::{self, Others};
use crate::photo::Photo;
use crate::places::Places;
use doma_bus::types::{Job, Version};
use doma_history::Repository;
use doma_profile::{Display, Problems, Profile, Projection, Setup, differences};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, OnceCell, mpsc};

/// What the service says by itself.
#[derive(Debug)]
pub enum News {
    /// The setup has changed, in these dotted keys.
    Changed(Vec<String>),
    /// [`Status`](doma_bus::types::Status) may be different now.
    Status,
    Job(Box<Job>),
    /// There is more to say about this job, but not before this time is over.
    JobLater(String, Duration),
}

/// Tells news, from any thread and in order.
#[derive(Clone)]
pub struct Teller(mpsc::UnboundedSender<News>);

impl Teller {
    pub fn new() -> (Teller, mpsc::UnboundedReceiver<News>) {
        let (send, receive) = mpsc::unbounded_channel();
        (Teller(send), receive)
    }

    pub fn send(&self, news: News) {
        // While the service ends, nobody listens any more.
        let _ = self.0.send(news);
    }
}

/// A profile without a mistake in it, and what it says for this computer.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// Which checkout a window read. Stays the same across edits from other windows.
    pub(crate) preference_target: u64,
    pub profile: Profile,
    pub setup: Setup,
    pub displays: Vec<Display>,
    pub projection: BTreeMap<String, Projection>,
    /// Every TOML file as it was on the disk.
    pub files: Vec<Layered>,
    /// This computer's name.
    pub computer: String,
    /// The photo of whoever sits here. Not in the setup, because an older Doma would refuse that.
    pub photo: Option<Photo>,
    /// Some photo is only for this computer.
    pub own_photo: bool,
}

/// The profile, as far as anybody could read it.
#[derive(Debug, Clone, Default)]
pub enum Now {
    /// There is none yet.
    #[default]
    Nothing,
    Good(Arc<Loaded>),
    /// Somebody is in the middle of editing it, or a newer Doma made it. The desktop goes on with what it had.
    Broken {
        problems: Problems,
        last: Option<Arc<Loaded>>,
        /// The copy in the running system, for a session that started with a broken profile.
        copy: Option<Box<Setup>>,
    },
}

/// The service without the bus.
pub struct Service {
    pub(crate) printers: crate::printers::Printers,
    pub(crate) app_settings: std::sync::OnceLock<doma_build_server::State>,
    pub(crate) first_start: crate::first_start::FirstStart,
    pub places: Places,
    pub jobs: Arc<Jobs>,
    /// The state of [`crate::answers`].
    pub answers: crate::answers::Seen,
    /// The state of [`crate::protected`].
    pub protected: crate::protected::Turn,
    /// The state of [`crate::firefox`].
    pub firefox: crate::firefox::State,
    /// The state of [`crate::held`].
    pub held: crate::held::Known,
    /// The state of [`crate::others`].
    pub others: Others,
    /// The state of [`crate::builds`].
    pub builds: Builds,
    /// The state of [`crate::apps`].
    pub apps: Apps,
    /// The state of [`crate::flathub`].
    pub flathub: crate::flathub::State,
    /// The state of [`crate::file_apps`].
    pub file_apps: crate::file_apps::State,
    /// Only one search or install fetches Debian indexes at a time, also while a cancelled download is ending.
    pub(crate) debian: Arc<tokio::sync::Mutex<()>>,
    /// The state of [`crate::notes`].
    pub notes: crate::notes::State,
    /// The state of [`crate::start`].
    pub start: crate::start::State,
    /// Which system the versions in History lead to.
    pub known_systems: crate::visits::Known,
    /// The last answer about what isn't committed, pushed or active.
    pub keeper: Keeper,
    pub automatic: crate::automatic::Automatic,
    pub carrier: crate::carrier::Carrier,
    tell: Teller,
    /// Set once the service is on the bus.
    session: OnceLock<zbus::Connection>,
    system: OnceCell<Option<zbus::Connection>>,
    now: Mutex<Now>,
    writing: Mutex<()>,
    repository: Mutex<Option<Open>>,
    visiting: Mutex<Known<Option<Version>>>,
    /// Rings when other files belong to the profile than before.
    pub(crate) files_changed: Notify,
    /// Rings when any setting has changed.
    pub(crate) settings_changed: Notify,
    /// Rings when the folder helper may have another list than the profile.
    pub(crate) folders_changed: Notify,
    /// Keep a stale background update from overwriting a newer list after a click.
    pub(crate) carrying: tokio::sync::Mutex<()>,
    /// Rings when the profile may lead to another system than before.
    pub(crate) system_matters: Notify,
    /// Another system runs now.
    pub(crate) switched: Notify,
    /// A version of the system may have a name now, or another one. See [`crate::names`].
    pub(crate) names_matter: Notify,
    /// Whether the session began with another session manager than the one of this build. See [`crate::desktop`].
    pub(crate) waits_for_sign_in: OnceCell<bool>,
}

/// Something that takes a moment to find out, and is remembered then.
#[derive(Debug, Clone)]
enum Known<T> {
    NotYet,
    Is(T),
}

/// The repository, opened with these options.
struct Open {
    options: (Option<String>, String, Option<std::path::PathBuf>),
    repository: Arc<Repository>,
}

/// The right to change the profile. There is one, so changes happen one after another.
pub struct Writer<'a> {
    pub service: &'a Service,
    _turn: MutexGuard<'a, ()>,
    /// Keeps a `doma` command away that works without the service.
    _lock: Option<File>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Loaded {
    /// Reads the profile. `None` if there is none.
    pub fn read(places: &Places) -> Option<Result<Loaded, Problems>> {
        let folder = match doma_profile::local_profile(&places.profile, &places.local()) {
            Ok(folder) => folder,
            Err(problem) => return Some(Err(problem.into())),
        };
        if !folder.join("doma.toml").exists() && !has_versions(places) {
            return None;
        }
        Some(Profile::load(&folder, None).and_then(|profile| Loaded::of(places, profile)))
    }

    /// The state of a profile that has no unsaved changes.
    pub fn of(places: &Places, profile: Profile) -> Result<Loaded, Problems> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let computer = this_computer(places);
        let known = profile.computers().contains(&computer);
        let known = known.then_some(computer.as_str());
        let setup = profile.setup(known)?;
        // No hardware settings are fine. The compositor then has a layout of its own.
        let hardware = known.and_then(|name| profile.hardware(name).ok());
        let hardware = hardware.unwrap_or_default();
        Ok(Loaded {
            preference_target: NEXT.fetch_add(1, Ordering::Relaxed),
            displays: hardware.displays,
            projection: hardware.projection,
            files: layers::files(&places.active()),
            photo: Photo::of(places, &profile, known),
            own_photo: crate::photo::is_own(places, &computer),
            setup,
            computer,
            profile,
        })
    }

    /// This computer, if the profile has files for it. For everything in `doma_profile` that takes a computer.
    pub fn known(&self) -> Option<&str> {
        let known = self.profile.computers().contains(&self.computer);
        known.then_some(self.computer.as_str())
    }
}

/// A profile whose `doma.toml` is gone is broken, and not new.
fn has_versions(places: &Places) -> bool {
    places.profile.join(".git/refs/heads/main").exists()
}

/// This computer's name: what Doma was told, or else the name it has in the network.
pub fn this_computer(places: &Places) -> String {
    #[derive(serde::Deserialize)]
    struct Local {
        computer: String,
    }
    let text = places.local_text();
    if let Ok(local) = toml::from_str::<Local>(&text) {
        return local.computer;
    }
    if let Some(name) = places.about().computer {
        return name;
    }
    let name = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .to_lowercase();
    let name = name.split('.').next().unwrap_or_default();
    if doma_profile::check_computer_name(name).is_ok() {
        name.to_owned()
    } else {
        "desktop".into()
    }
}

/// The dotted keys in which two states differ.
pub fn keys_between(old: &Loaded, new: &Loaded) -> Vec<String> {
    let mut keys: Vec<String> = differences(&old.setup, &new.setup)
        .into_iter()
        .map(|difference| difference.key)
        .collect();
    if old.displays != new.displays {
        keys.push("display".into());
    }
    if old.photo != new.photo {
        keys.push(doma_profile::PICTURE_KEY.into());
    }
    if old.projection != new.projection {
        keys.push("projection".into());
    }
    if old.profile.root() != new.profile.root() || old.computer != new.computer {
        keys.push("profile".into());
    }
    if keys.is_empty() && old.setup != new.setup {
        // Something that has no words of its own, such as the order of what starts at sign-in.
        let parts = |setup: &Setup| serde_json::to_value(setup).unwrap_or_default();
        let (old, new) = (parts(&old.setup), parts(&new.setup));
        let names = new.as_object().into_iter().flatten().map(|(name, _)| name);
        keys.extend(names.filter(|name| old.get(name) != new.get(name)).cloned());
    }
    let mut seen = BTreeSet::new();
    keys.retain(|key| seen.insert(key.clone()));
    keys
}

impl Service {
    pub fn new(places: Places) -> (Arc<Service>, mpsc::UnboundedReceiver<News>) {
        let (tell, news) = Teller::new();
        let service = Service {
            app_settings: std::sync::OnceLock::new(),
            first_start: crate::first_start::FirstStart::default(),
            firefox: crate::firefox::State::of(&places),
            places,
            jobs: Jobs::new(tell.clone()),
            answers: crate::answers::Seen::default(),
            protected: crate::protected::Turn::default(),
            held: crate::held::Known::default(),
            others: Others::default(),
            builds: Builds::default(),
            apps: Apps::default(),
            flathub: crate::flathub::State::default(),
            file_apps: crate::file_apps::State::default(),
            debian: Arc::default(),
            notes: crate::notes::State::default(),
            start: crate::start::State::default(),
            known_systems: crate::visits::Known::default(),
            keeper: Keeper::default(),
            automatic: crate::automatic::Automatic::default(),
            carrier: crate::carrier::Carrier::default(),
            tell,
            session: OnceLock::new(),
            system: OnceCell::new(),
            now: Mutex::default(),
            writing: Mutex::default(),
            repository: Mutex::default(),
            visiting: Mutex::new(Known::NotYet),
            files_changed: Notify::new(),
            settings_changed: Notify::new(),
            printers: crate::printers::Printers::default(),
            folders_changed: Notify::new(),
            carrying: tokio::sync::Mutex::default(),
            system_matters: Notify::new(),
            switched: Notify::new(),
            names_matter: Notify::new(),
            waits_for_sign_in: OnceCell::new(),
        };
        (Arc::new(service), news)
    }

    /// Runs something beside the bus, so that no other request waits for it.
    pub async fn apart<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arc<Service>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let service = Arc::clone(self);
        let done = tokio::task::spawn_blocking(move || work(&service)).await;
        done.unwrap_or_else(|error| {
            tracing::error!("A request broke: {error}");
            Err(Failure::failed(
                "Something in Doma's profile service broke.",
            ))
        })
    }

    // The profile.

    pub fn now(&self) -> Now {
        locked(&self.now).clone()
    }

    /// The last good state, for everything that only looks.
    pub fn loaded(&self) -> Result<Arc<Loaded>> {
        match self.now() {
            Now::Nothing => Err(Failure::no_profile()),
            Now::Good(loaded) => Ok(loaded),
            Now::Broken {
                last: Some(last), ..
            } => Ok(last),
            Now::Broken { problems, .. } => Err(problems.into()),
        }
    }

    /// What this computer's setup is right now.
    pub fn setup(&self) -> Result<Setup> {
        match self.now() {
            Now::Broken {
                last: None,
                copy: Some(copy),
                ..
            } => Ok(*copy),
            _ => self.loaded().map(|loaded| loaded.setup.clone()),
        }
    }

    /// Waits for its turn to change something. Only for threads that may wait, as in [`Service::apart`].
    pub fn write(&self) -> Result<Writer<'_>> {
        let turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = doma_history::git_folder(&self.places.profile)?;
        let lock = folder.map(|folder| folder.lock("doma.lock")).transpose()?;
        let writer = Writer {
            service: self,
            _turn: turn,
            _lock: lock,
        };
        // Whoever holds the writer removes its note before it lets go. So this is about a program that was killed.
        let closed = || crate::held::Held::now(self).closed;
        if others::use_here::take_back_interrupted(&self.places, closed)? {
            writer.reload();
        }
        Ok(writer)
    }

    /// Reads the profile again after somebody may have changed it, and tells what is different. Returns whether
    /// anything is.
    pub fn reload(&self) -> Result<bool> {
        Ok(self.write()?.reload())
    }

    // The repository.

    /// The repository of the profile. Creates it if there is none, so ask only for a profile that is there.
    pub fn repository(&self) -> Result<Arc<Repository>> {
        let folder = doma_profile::local_profile(&self.places.profile, &self.places.local())?;
        let loaded = self.loaded().ok();
        let account = loaded
            .as_ref()
            .and_then(|loaded| loaded.setup.account.clone());
        let author = account.map(|account| account.full_name.unwrap_or(account.name));
        let author = author
            .or_else(|| std::env::var("USER").ok().filter(|name| !name.is_empty()))
            .unwrap_or_else(|| "Doma".into());
        let key = crate::places::git_key(&self.places);
        let options = (
            loaded.as_ref().and_then(|l| l.known().map(String::from)),
            author,
            Some(key),
        );
        let mut open = locked(&self.repository);
        if let Some(open) = &*open
            && open.options == options
            && open.repository.folder() == folder
        {
            return Ok(Arc::clone(&open.repository));
        }
        let (computer, author, key) = options.clone();
        let repository = Arc::new(Repository::open(
            &folder,
            doma_history::Options {
                // Also if the profile can't be read. Its versions have files for this computer all the same.
                computer: computer.or_else(|| Some(this_computer(&self.places))),
                author,
                home: Some(self.places.home.clone()),
                key,
                before_push: Some(doma_history::BeforePush(Arc::new(
                    crate::changes::look_for_keys,
                ))),
                ..doma_history::Options::default()
            },
        )?);
        *open = Some(Open {
            options,
            repository: Arc::clone(&repository),
        });
        Ok(repository)
    }

    /// The version that the owner is looking at, if it isn't the current one.
    pub fn visiting(&self) -> Result<Option<Version>> {
        if let Known::Is(version) = &*locked(&self.visiting) {
            return Ok(version.clone());
        }
        let version = match self.places.profile.join(".git").exists() {
            true => self.repository()?.visiting()?,
            false => None,
        };
        *locked(&self.visiting) = Known::Is(version.clone());
        Ok(version)
    }

    /// A visit has begun or ended.
    pub fn forget_visit(&self) {
        *locked(&self.visiting) = Known::NotYet;
    }

    // Telling.

    pub fn tell(&self, news: News) {
        if matches!(news, News::Status) {
            self.automatic.changed.notify_one();
            self.keeper.is_stale();
            self.system_matters.notify_one();
            self.notes.matter.notify_one();
        }
        self.tell.send(news);
    }

    /// Tells what somebody has just found out, so nobody has to look again.
    pub(crate) fn tell_quietly(&self, news: News) {
        self.notes.matter.notify_one();
        self.tell.send(news);
    }

    // Other programs.

    /// Called once, when the service is on the bus.
    pub fn is_on(&self, bus: &zbus::Connection) {
        let _ = self.session.set(bus.clone());
    }

    /// Whether this is the owner's service. A `doma` command that works without it uses the same code.
    pub fn is_on_the_bus(&self) -> bool {
        self.session.get().is_some()
    }

    /// The owner's session bus.
    pub fn session_bus(&self) -> Result<&zbus::Connection> {
        let bus = self.session.get();
        bus.ok_or_else(|| Failure::unavailable("The profile service isn't ready yet."))
    }

    /// The bus with the helpers that run as root. `None` where there is none.
    pub async fn system_bus(&self) -> Option<&zbus::Connection> {
        let connect = || async {
            match zbus::Connection::system().await {
                Ok(bus) => Some(bus),
                Err(error) => {
                    tracing::warn!("There is no system bus: {error}");
                    None
                }
            }
        };
        self.system.get_or_init(connect).await.as_ref()
    }

    /// Whether every byte may cost the owner money, such as on the internet through a phone. NetworkManager finds that out by
    /// itself most of the time, and the owner can tell it. Whatever Doma does without a click waits for another network.
    pub async fn is_metered(&self) -> bool {
        const NETWORK: &str = "org.freedesktop.NetworkManager";
        /// `NM_METERED_YES` and `NM_METERED_GUESS_YES`
        const COSTS: [u32; 2] = [1, 3];
        let Some(bus) = self.system_bus().await else {
            return false;
        };
        let asked = async {
            let path = "/org/freedesktop/NetworkManager";
            let network = zbus::Proxy::new(bus, NETWORK, path, NETWORK).await?;
            network.get_property::<u32>("Metered").await
        };
        // Without NetworkManager, nobody knows.
        asked.await.is_ok_and(|metered| COSTS.contains(&metered))
    }

    /// The bus, if somebody there has this name or can be started for it. Doma without NixOS has no helpers: on a
    /// developer's computer and in some tests.
    pub async fn helper(&self, name: doma_bus::types::Name) -> Result<Option<zbus::Connection>> {
        let Some(bus) = self.system_bus().await else {
            return Ok(None);
        };
        let names = zbus::fdo::DBusProxy::new(bus).await?;
        let is_it = |known: &zbus::names::OwnedBusName| known.as_str() == name.bus;
        let there = names
            .list_names()
            .await
            .map_err(zbus::Error::from)?
            .iter()
            .any(is_it)
            || names
                .list_activatable_names()
                .await
                .map_err(zbus::Error::from)?
                .iter()
                .any(is_it);
        if there && [doma_bus::ACTIVATION.bus, doma_bus::STARTS.bus].contains(&name.bus) {
            // They obey only this service, and have to know which connection that is.
            doma_guard::prove(bus, doma_guard::proof::Bus::System).await;
        }
        Ok(there.then(|| bus.clone()))
    }
}

impl Writer<'_> {
    /// The profile as it is on the disk now, for changing it. Refuses a broken one, and any change on a visit.
    pub fn loaded(&self) -> Result<Arc<Loaded>> {
        if self.service.visiting()?.is_some() {
            return Err(Failure::on_a_visit());
        }
        if let Now::Good(loaded) = self.service.now() {
            let places = &self.service.places;
            if loaded.profile.root()
                == doma_profile::local_profile(&places.profile, &places.local())?
            {
                return Ok(loaded);
            }
        }
        // Somebody may have repaired it a moment ago.
        self.reload();
        match self.service.now() {
            Now::Nothing => Err(Failure::no_profile()),
            Now::Good(loaded) => Ok(loaded),
            Now::Broken { problems, .. } => {
                let mut failure = Failure::from(problems);
                if failure.code == "profile-has-problems" {
                    failure.text = format!(
                        "Nothing was changed, because the profile has a problem.\n{}",
                        failure.text
                    );
                }
                Err(failure)
            }
        }
    }

    /// Reads the profile again. Returns whether anything is different.
    pub fn reload(&self) -> bool {
        let mut read = Loaded::read(&self.service.places);
        // Inotify also reports the service's own writes. Those are already in
        // memory and do not make a window's pending edits stale.
        if let Some(Ok(new)) = &mut read
            && let Ok(old) = self.service.loaded()
            && new.profile.root() == old.profile.root()
            && new.computer == old.computer
            && new.setup == old.setup
        {
            new.preference_target = old.preference_target;
        }
        self.take(read)
    }

    /// Makes this the present state, and tells what is different.
    pub fn take(&self, read: Option<Result<Loaded, Problems>>) -> bool {
        let service = self.service;
        let before = service.now();
        let last = match &before {
            Now::Good(loaded) => Some(Arc::clone(loaded)),
            Now::Broken { last, .. } => last.clone(),
            Now::Nothing => None,
        };
        let now = match read {
            None => Now::Nothing,
            Some(Ok(loaded)) => Now::Good(Arc::new(loaded)),
            Some(Err(problems)) => Now::Broken {
                problems,
                copy: match &before {
                    Now::Broken { copy, .. } => copy.clone(),
                    _ if last.is_none() => recorded(&service.places),
                    _ => None,
                },
                last: last.clone(),
            },
        };
        *locked(&service.now) = now.clone();
        let (keys, news) = match (&before, &now) {
            (Now::Nothing, Now::Nothing) => (Vec::new(), false),
            (_, Now::Good(new)) => {
                let keys = match &last {
                    Some(old) => keys_between(old, new),
                    // Everything is new.
                    None => vec!["profile".into()],
                };
                let same = matches!(&before, Now::Good(old) if old.files == new.files);
                let news = !same || !keys.is_empty();
                (keys, news)
            }
            (Now::Broken { problems: old, .. }, Now::Broken { problems: new, .. }) => {
                (Vec::new(), old != new)
            }
            (_, Now::Nothing) => (vec!["profile".into()], true),
            (_, Now::Broken { .. }) => (Vec::new(), true),
        };
        if news {
            service.start.is_over();
            service.files_changed.notify_one();
            service.apps.matter.notify_one();
        }
        if !keys.is_empty() {
            if keys.iter().any(|key| {
                matches!(
                    key.as_str(),
                    "profile" | "services.printing" | "printing.drivers" | "preferences.printers"
                )
            }) {
                service.printers.changed.notify_one();
            }
            let before = last.as_ref().map(|last| &last.setup);
            crate::preferences::project(service, before, &now, false);
            service.apps.wish_changed(&keys);
            service.flathub.wish_changed(&keys);
            service.file_apps.wish_changed(&keys);
            if keys.iter().any(|key| {
                ["profile", "keep", "files", "storage"]
                    .iter()
                    .any(|part| key == part || key.starts_with(&format!("{part}.")))
            }) {
                service.folders_changed.notify_one();
            }
            service.settings_changed.notify_one();
            if let Now::Good(now) = &now {
                let repository = now.setup.git.private.as_deref();
                service.carrier.address_matters(repository);
            }
            service.tell(News::Changed(keys));
        }
        if news {
            service.tell(News::Status);
        }
        news
    }
}

/// What the running system was built from, with the apps that are there.
pub(crate) fn recorded(places: &Places) -> Option<Box<Setup>> {
    let text = std::fs::read(places.recorded("setup.json")).ok()?;
    match serde_json::from_slice::<Setup>(&text) {
        Ok(mut setup) => {
            setup.software.apps = crate::apps::running(places, &setup.software.apps);
            Some(Box::new(setup))
        }
        Err(error) => {
            tracing::warn!("The copy of the profile in the running system can't be read: {error}");
            None
        }
    }
}
