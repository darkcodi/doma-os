//! Doma's services as they behave in tests: in memory, late, unwilling or gone.
//!
//! Nothing here runs by itself. A test decides which answer arrives when, so that it can put them in any order.

use crate::app::{Msg, Outside};
use crate::service::{Ask, Kind, Reply, State, Told, Trouble};
use crate::shelf::{App, Shelf};
use doma_bus::types::{
    Applied, Job, JobState, News, Pending, PendingState, Status, Uncommitted, Update, Updates,
    Version,
};
use doma_downloads::Download;
use doma_profile::{Activation, Change, Computers, Difference, Setup, activation_of, app_title};
use doma_toolkit::Cx;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A handful of apps, searched the simple way.
#[derive(Debug, Clone, Default)]
pub struct FakeShelf {
    pub apps: Vec<App>,
    /// The first ones are well known.
    pub well_known: u32,
}

impl FakeShelf {
    /// The apps of the approved mock, and some that nobody has heard of.
    pub fn new() -> FakeShelf {
        let app = |name: &str,
                   title: &str,
                   summary: &str,
                   about: &str,
                   version: &str,
                   mb: u64,
                   maker: &str| App {
            name: name.into(),
            title: title.into(),
            summary: summary.into(),
            about: Some(about.into()),
            version: Some(version.into()),
            size: Some(mb * 1_000_000),
            maker: Some(maker.into()),
            has_window: Some(true),
            ..App::default()
        };
        let mut apps = vec![
            app(
                "firefox",
                "Firefox",
                "Web browser",
                "Browse the web, with tabs, reader view and add-ons.",
                "149.0",
                312,
                "Mozilla",
            ),
            app(
                "blender",
                "Blender",
                "3D modelling, animation and rendering",
                "Model, animate and render in 3D. Edit video, draw in 2D and add effects, all in one app.",
                "5.1",
                1400,
                "Blender Foundation",
            ),
            app(
                "gimp",
                "GIMP",
                "Photo and image editor",
                "Retouch photos, compose images and paint.",
                "3.2",
                420,
                "The GIMP Team",
            ),
            app(
                "inkscape",
                "Inkscape",
                "Vector drawing",
                "Draw logos, diagrams and illustrations that stay sharp at any size.",
                "1.5",
                380,
                "Inkscape Project",
            ),
            app(
                "libreoffice",
                "LibreOffice",
                "Documents, tables and slides",
                "Write letters, calculate tables and prepare slides.",
                "26.2",
                1100,
                "The Document Foundation",
            ),
            app(
                "thunderbird",
                "Thunderbird",
                "Mail and calendar",
                "All your mail accounts and calendars in one window.",
                "149.0",
                290,
                "MZLA",
            ),
            app(
                "vlc",
                "VLC",
                "Plays almost any film or sound file",
                "Plays files, discs and streams without looking for extra parts.",
                "3.0.23",
                210,
                "VideoLAN",
            ),
            app(
                "audacity",
                "Audacity",
                "Record and edit sound",
                "Record a voice, cut it and clean it up on several tracks.",
                "3.8",
                96,
                "Audacity Team",
            ),
            app(
                "obs-studio",
                "OBS Studio",
                "Record or stream your screen",
                "Mix windows, cameras and sound into one recording or stream.",
                "32.1",
                340,
                "OBS Project",
            ),
            app(
                "signal-desktop",
                "Signal",
                "Private messages and calls",
                "Messages and calls that only you and the other side can read.",
                "8.2",
                260,
                "Signal Foundation",
            ),
            app(
                "steam",
                "Steam",
                "Games and their community",
                "Buy, install and play games.",
                "1.0.0.85",
                780,
                "Valve",
            ),
        ];
        apps[8].icon = Some("obs".into());
        apps[9].icon = Some("signal".into());
        apps[10].unfree = true;
        let well_known = apps.len() as u32;
        for (name, summary) in [
            ("hello", "Prints a friendly greeting"),
            ("blobby", "Blobby Volley 2, a game"),
            ("kdePackages.kate", "Text editor"),
        ] {
            apps.push(App {
                name: name.into(),
                title: app_title(name),
                summary: summary.into(),
                version: Some("1.0".into()),
                website: Some("https://example.org".into()),
                has_window: Some(name != "hello"),
                ..App::default()
            });
        }
        FakeShelf { apps, well_known }
    }
}

impl Shelf for FakeShelf {
    fn count(&self) -> usize {
        self.apps.len()
    }

    fn app(&self, place: u32) -> App {
        self.apps[place as usize].clone()
    }

    fn place(&self, name: &str) -> Option<u32> {
        let place = self.apps.iter().position(|app| app.name == name)?;
        Some(place as u32)
    }

    fn well_known(&self) -> Vec<u32> {
        let mut places: Vec<u32> = (0..self.well_known).collect();
        places.sort_by_cached_key(|place| self.app(*place).title.to_lowercase());
        places
    }

    fn search(&self, words: &str) -> Vec<u32> {
        let fits = |app: &App| {
            let text = format!("{} {} {}", app.title, app.summary, app.name).to_lowercase();
            words.split_whitespace().all(|word| {
                text.split([' ', '.', '-'])
                    .any(|part| part.starts_with(word))
            })
        };
        (0..self.apps.len() as u32)
            .filter(|place| fits(&self.apps[*place as usize]))
            .collect()
    }
}

/// Which question goes wrong, and how.
pub type Refusal = (fn(&Ask) -> bool, Trouble);

/// The profile service, with a profile in memory.
#[derive(Debug, Clone)]
pub struct FakeDoma {
    pub setup: Setup,
    /// The set of apps on this computer. Those that need a part of the system aren't in it.
    set: BTreeSet<String>,
    /// It is from before there was a set of apps: each of them is built and activated.
    pub knows_no_set: bool,
    pub status: Status,
    pub updates: Updates,
    /// The apps that came as a file.
    pub downloads: Vec<Download>,
    /// Temporary folders with new files in them.
    pub at_risk: Vec<String>,
    /// What is activated only starts with the computer.
    pub needs_restart: bool,
    /// The changes that may take effect with the new versions. `None` if nobody has asked to install them.
    installs: Option<Vec<String>>,
    pub jobs: BTreeMap<String, Job>,
    /// Everything it was asked, in order.
    pub asked: Vec<Ask>,
    /// The next thing of this kind that is asked goes wrong like this.
    pub refuse: VecDeque<Refusal>,
    /// It isn't running.
    pub gone: bool,
    /// What it has said by itself since the last look.
    pub news: Vec<Told>,
    next_job: u32,
    /// A build that only waits for apps of the set.
    waits_for_apps: Option<String>,
}

impl FakeDoma {
    /// A computer with Firefox.
    pub fn new() -> FakeDoma {
        FakeDoma::with(&["desktop"])
    }

    /// The first computer is this one.
    pub fn with(computers: &[&str]) -> FakeDoma {
        let setup = serde_json::json!({
            "schema": 1, "name": "Animation studio", "build": "1.0", "software": { "apps": ["firefox"] }
        });
        let computers: Vec<String> = computers.iter().map(|name| name.to_string()).collect();
        FakeDoma {
            setup: serde_json::from_value(setup).expect("a setup"),
            set: BTreeSet::from(["firefox".into()]),
            knows_no_set: false,
            status: Status {
                computer: computers.first().cloned(),
                computers,
                ..Status::default()
            },
            updates: FakeDoma::ten_updates(),
            downloads: Vec::new(),
            at_risk: Vec::new(),
            needs_restart: false,
            installs: None,
            jobs: BTreeMap::new(),
            asked: Vec::new(),
            refuse: VecDeque::new(),
            gone: false,
            news: Vec::new(),
            next_job: 1,
            waits_for_apps: None,
        }
    }

    /// Those of the approved mock.
    pub fn ten_updates() -> Updates {
        let list = [
            ("firefox", "Firefox", "149.0", "149.0.2"),
            ("openssl", "Secure connections", "3.5.4", "3.5.5"),
            ("doma", "Doma", "1.0", "1.0.1"),
            ("mesa", "Graphics", "26.3", "26.3.2"),
            ("pipewire", "Sound", "1.6.0", "1.6.1"),
            ("cups", "Printing", "2.4.11", "2.4.12"),
            ("networkmanager", "Wi-Fi", "2.12", "2.13"),
            ("fonts", "Fonts", "2026.10", "2026.12"),
            ("terminal", "Terminal", "1.4", "1.5"),
            ("ffmpeg", "Video formats", "8.0", "8.0.1"),
        ];
        let list = list
            .iter()
            .enumerate()
            .map(|(i, (name, title, from, to))| Update {
                name: name.to_string(),
                title: title.to_string(),
                from: from.to_string(),
                to: to.to_string(),
                security: i < 2,
                text: (i == 0)
                    .then(|| "Closes a hole that let a web page read memory it shouldn't.".into()),
                ..Update::default()
            });
        Updates {
            checked: Some("2026-12-24T14:00:00Z".into()),
            list: list.collect(),
            download: Some(130_000_000),
            news: Some(News {
                version: Some("1.0.1".into()),
                lines: [
                    "A folder can be kept from its own menu.",
                    "Two apps can share the screen with one key.",
                    "Search finds settings by what they were called before.",
                ]
                .map(String::from)
                .into(),
                more: Some(0),
                page: Some("https://github.com/darkcodi/doma-os/releases/tag/v1.0.1".into()),
            }),
            ..Updates::default()
        }
    }

    pub fn state(&self) -> State {
        State {
            setup: self.setup.clone(),
            status: self.status.clone(),
            downloads: self.downloads.clone(),
        }
    }

    /// Answers one question the way the real service does.
    pub fn answer(&mut self, ask: &Ask) -> Told {
        self.asked.push(ask.clone());
        let reply = self.reply(ask);
        Told::Answer {
            ask: ask.clone(),
            reply,
        }
    }

    fn reply(&mut self, ask: &Ask) -> Result<Reply, Trouble> {
        if self.gone {
            return Err(Trouble::new(
                Kind::Gone,
                "Doma's profile service isn't running.",
            ));
        }
        if let Some(at) = self.refuse.iter().position(|(is, _)| is(ask)) {
            return Err(self.refuse.remove(at).expect("it is there").1);
        }
        match ask {
            Ask::State => Ok(Reply::State(Box::new(self.state()))),
            Ask::Apply(changes) => {
                let activations = changes.iter().map(|change| self.change(change));
                let activation = activations.max().unwrap_or(Activation::Immediate);
                self.news.push(Told::Changed);
                Ok(Reply::Applied(Applied {
                    changed: true,
                    activation,
                    files: vec!["doma.toml".into()],
                }))
            }
            Ask::Build => Ok(self.build()),
            Ask::Activate(_) => Ok(self.job("activate")),
            Ask::LookForUpdates => Ok(self.job("look-for-updates")),
            Ask::Update => Ok(self.job("update")),
            Ask::Install(known) => {
                self.installs = Some(known.clone());
                Ok(self.job("update"))
            }
            Ask::AtRisk => Ok(Reply::Paths(self.at_risk.clone())),
            Ask::Undo(id) => {
                let place = self.status.uncommitted.iter().position(|u| u.id == *id);
                let change = place.map(|place| self.status.uncommitted.remove(place));
                if let Some(Difference { key, text, .. }) = change.map(|change| change.difference) {
                    self.status
                        .pending
                        .retain(|pending| pending.difference.key != key);
                    if let Some(app) = key.strip_prefix("software.apps.") {
                        self.setup.software.apps.retain(|name| name != app);
                        if text.ends_with(" removed") {
                            self.setup.software.apps.push(app.into());
                        }
                        self.follow(app);
                    }
                }
                self.news.push(Told::Changed);
                Ok(Reply::Done)
            }
            Ask::InstallFromFlathub(id) => {
                let commit = "a".repeat(64);
                self.setup.software.flathub.insert(id.clone(), commit);
                Ok(self.over("apps", Some(id)))
            }
            Ask::ReadFlathub => Ok(self.over("list", None)),
            Ask::ReadDebian(words) => Ok(self.over("list", Some(&format!("debian:{words}")))),
            Ask::InstallFromDebian(id) => {
                self.downloads.retain(|app| app.id != *id);
                self.downloads.push(Download {
                    id: id.clone(),
                    kind: doma_downloads::Kind::Deb,
                    title: "Sketch".into(),
                    comment: "Paint pictures".into(),
                    version: "2.0".into(),
                    sha256: "0".repeat(64),
                    file: "sketch (Debian)".into(),
                    size: 9000,
                    icon: None,
                    added: 0,
                    address: None,
                    instead_of: None,
                });
                Ok(self.over("apps", Some(id)))
            }
            Ask::RemoveDownload(id) => {
                self.downloads.retain(|download| download.id != *id);
                Ok(Reply::Done)
            }
            Ask::KeepVersion => {
                self.status.visiting = None;
                Ok(Reply::Done)
            }
            Ask::Job(id) => match self.jobs.get(id) {
                Some(job) => Ok(Reply::Job(Box::new(job.clone()))),
                None => Err(Trouble::new(Kind::NotFound, "There is no such job.")),
            },
            Ask::Cancel(id) => {
                self.finish(&id.clone(), JobState::Cancelled, None);
                Ok(Reply::Done)
            }
            Ask::Open(_) | Ask::OpenAt(..) | Ask::OpenPage(_) | Ask::Leave(_) => Ok(Reply::Done),
            Ask::Updates => Ok(Reply::Updates(Box::new(self.updates.clone()))),
        }
    }

    /// A job that has ended already.
    fn over(&mut self, kind: &str, about: Option<&str>) -> Reply {
        let id = self.begin(kind, about).id;
        let job = self
            .jobs
            .entry(id)
            .and_modify(|job| job.state = JobState::Done);
        Reply::Job(Box::new(
            job.or_insert_with(|| unreachable!("it was made above"))
                .clone(),
        ))
    }

    pub fn job(&mut self, kind: &str) -> Reply {
        Reply::Job(Box::new(self.begin(kind, None)))
    }

    fn begin(&mut self, kind: &str, about: Option<&str>) -> Job {
        let job = Job {
            id: format!("job-{}", self.next_job),
            kind: kind.into(),
            about: about.map(Into::into),
            state: JobState::Running,
            text: String::new(),
            percent: None,
            error: None,
            code: None,
            result: None,
        };
        self.next_job += 1;
        self.jobs.insert(job.id.clone(), job.clone());
        job
    }

    /// Builds what needs the system, and tries again to get what is missing in the set.
    fn build(&mut self) -> Reply {
        let mut has_system = false;
        let mut apps = Vec::new();
        for pending in &mut self.status.pending {
            match pending.app_of_the_set() {
                Some(app) if pending.state != PendingState::Building => apps.push(app.to_owned()),
                Some(_) => {}
                None => {
                    has_system = true;
                    pending.state = PendingState::Building;
                    pending.error = None;
                }
            }
        }
        for app in apps {
            self.status
                .pending
                .retain(|pending| pending.app_of_the_set() != Some(&*app));
            self.follow(&app);
        }
        let job = self.begin("build", None);
        self.waits_for_apps = (!has_system).then(|| job.id.clone());
        self.news.push(Told::Changed);
        Reply::Job(Box::new(job))
    }

    /// The set follows the profile by itself: whatever is missing in it, or too much, has a job of its own.
    fn follow(&mut self, app: &str) {
        let key = format!("software.apps.{app}");
        if self.knows_no_set || activation_of(&key) != Some(Activation::Live) {
            return;
        }
        let wanted = self.setup.software.apps.iter().any(|name| name == app);
        let pending = &mut self.status.pending;
        pending.retain(|pending| pending.difference.key != key);
        if let Some(job) = self.job_about(app) {
            self.end(&job, JobState::Cancelled, None);
        }
        if wanted == self.set.contains(app) {
            return;
        }
        let title = app_title(app);
        self.status.pending.push(Pending {
            difference: Difference {
                key,
                text: format!("{title} {}", if wanted { "installed" } else { "removed" }),
                activation: Activation::Live,
                sensitive: false,
                computers: Vec::new(),
            },
            state: PendingState::Building,
            snapshot: None,
            error: None,
            log: None,
        });
        let mut job = self.begin("apps", Some(app));
        job.text = match wanted {
            true => format!("Getting {title} ready"),
            false => format!("Taking {title} out"),
        };
        self.jobs.insert(job.id.clone(), job.clone());
        self.news.push(Told::JobChanged(Box::new(job)));
    }

    /// The ID of the job that gets an app of the set or takes it out, while there is one.
    pub fn job_about(&self, app: &str) -> Option<String> {
        let mut jobs = self.jobs.values();
        let job =
            jobs.find(|job| job.about.as_deref() == Some(app) && job.state == JobState::Running)?;
        Some(job.id.clone())
    }

    /// An app of the set is there, or gone.
    pub fn arrived(&mut self, app: &str) {
        let job = self.job_about(app).expect("it is on its way");
        self.finish(&job, JobState::Done, None);
    }

    /// Makes a change, and says when it takes effect.
    fn change(&mut self, change: &Change) -> Activation {
        if let Change::Unset { key, .. } = change
            && let Some(id) = key.strip_prefix("software.flathub.")
        {
            self.setup.software.flathub.remove(id);
            return Activation::Live;
        }
        let (app, computers, add) = match change {
            Change::AddApp { app, computers } => (app, computers, true),
            Change::RemoveApp { app, computers } => (app, computers, false),
            Change::RemoveShortcut { keys, .. } => {
                self.setup
                    .shortcuts
                    .retain(|shortcut| shortcut.keys != *keys);
                return Activation::Live;
            }
            _ => return Activation::Immediate,
        };
        let key = format!("software.apps.{app}");
        let activation = match self.knows_no_set {
            true => Activation::Rebuild,
            false => activation_of(&key).unwrap_or(Activation::Rebuild),
        };
        let computers = match computers {
            Computers::All => self.status.computers.clone(),
            Computers::Only(names) => names.clone(),
        };
        let difference = Difference {
            key: key.clone(),
            text: format!(
                "{} {}",
                app_title(app),
                if add { "installed" } else { "removed" }
            ),
            activation,
            sensitive: false,
            computers: Vec::new(),
        };
        self.status.uncommitted.push(Uncommitted {
            id: format!("change-{}", self.asked.len()),
            difference: difference.clone(),
            files: vec!["doma.toml".into()],
            when: None,
        });
        let here = self.status.computer.clone().unwrap_or_default();
        if computers.contains(&here) {
            self.setup.software.apps.retain(|name| name != app);
            if add {
                self.setup.software.apps.push(app.clone());
            }
            if activation == Activation::Live {
                self.follow(app);
                return activation;
            }
            let pending = &mut self.status.pending;
            pending.retain(|pending| pending.difference.key != key);
            pending.push(Pending {
                difference,
                state: PendingState::Waiting,
                snapshot: None,
                error: None,
                log: None,
            });
        }
        activation
    }

    /// A job moves on.
    pub fn progress(&mut self, id: &str, percent: u8, text: &str) {
        if let Some(job) = self.jobs.get_mut(id) {
            job.percent = Some(percent);
            job.text = text.into();
            self.news.push(Told::JobChanged(Box::new(job.clone())));
        }
    }

    /// What needs the system. All of it is built together.
    fn of_the_system(&mut self) -> impl Iterator<Item = &mut Pending> {
        let pending = self.status.pending.iter_mut();
        pending.filter(|pending| pending.app_of_the_set().is_none())
    }

    /// A job ends, with everything that follows from it.
    pub fn finish(&mut self, id: &str, state: JobState, error: Option<&str>) {
        if !self.jobs.contains_key(id) {
            return;
        }
        self.end(id, state, error);
        // Whoever has asked for apps waits until all of them are there, or can't be had.
        let mut pending = self.status.pending.iter();
        if !pending.any(|one| one.app_of_the_set().is_some() && one.state == PendingState::Building)
            && let Some(build) = self.waits_for_apps.take()
        {
            self.end(&build, JobState::Done, None);
        }
        self.news.push(Told::Changed);
    }

    fn end(&mut self, id: &str, state: JobState, error: Option<&str>) {
        let Some(job) = self.jobs.get_mut(id) else {
            return;
        };
        job.state = state;
        job.error = error.map(Into::into);
        let mut job = job.clone();
        match (job.kind.as_str(), state) {
            ("apps", state) => {
                let app = job.about.clone().unwrap_or_default();
                let mut pending = self.status.pending.iter_mut();
                let pending = pending.find(|one| one.app_of_the_set() == Some(&*app));
                match (state, pending) {
                    (JobState::Done, _) => {
                        if !self.set.remove(&app) {
                            self.set.insert(app.clone());
                        }
                        self.status
                            .pending
                            .retain(|one| one.app_of_the_set() != Some(&*app));
                    }
                    (JobState::Failed, Some(pending)) => {
                        pending.state = PendingState::Failed;
                        pending.error = error.map(Into::into);
                        pending.log = Some("error: builder failed\n".into());
                    }
                    (JobState::Cancelled, Some(pending)) => pending.state = PendingState::Waiting,
                    _ => {}
                }
            }
            ("build", JobState::Done) => {
                let snapshot = format!("sha256-{id}");
                for pending in self.of_the_system() {
                    pending.state = PendingState::Built;
                    pending.snapshot = Some(snapshot.clone());
                }
            }
            ("build", JobState::Failed) => {
                for pending in self.of_the_system() {
                    pending.state = PendingState::Failed;
                    pending.error = error.map(Into::into);
                    pending.log = Some("error: builder failed\n".into());
                }
            }
            ("activate", JobState::Done) if self.needs_restart => {
                for pending in self.of_the_system() {
                    pending.state = PendingState::NeedsRestart;
                }
            }
            ("activate", JobState::Done) => self
                .status
                .pending
                .retain(|pending| pending.app_of_the_set().is_some()),
            ("look-for-updates", JobState::Done) => {
                self.updates.checked = Some("2026-12-24T14:05:00Z".into());
            }
            // They are there at once, and the system stays as it is.
            ("update", JobState::Done) if self.only_flathub_is_newer() => {
                self.updates.list.clear();
                self.installs = None;
            }
            ("update", JobState::Done) => {
                self.updates.list.clear();
                let known = self.installs.take();
                let is_known = |known: &Vec<String>| {
                    let mut pending = self.status.pending.iter();
                    pending.all(|pending| {
                        pending.app_of_the_set().is_some()
                            || known.contains(&pending.difference.key)
                    })
                };
                let goes_on = known.as_ref().is_some_and(is_known);
                let built = known.map(|_| "sha256-tried".to_owned());
                self.status.pending.push(Pending {
                    difference: Difference {
                        key: "lock".into(),
                        text: "System update".into(),
                        activation: Activation::Rebuild,
                        sensitive: false,
                        computers: Vec::new(),
                    },
                    state: PendingState::Waiting,
                    snapshot: None,
                    error: None,
                    log: None,
                });
                if built.is_some() {
                    for pending in self.of_the_system() {
                        pending.state = PendingState::Built;
                        pending.snapshot.clone_from(&built);
                    }
                }
                if goes_on && let Reply::Job(activation) = self.job("activate") {
                    job.result = Some(serde_json::json!({"activate": activation.id}));
                    self.news.push(Told::JobChanged(activation));
                }
            }
            _ => {}
        }
        self.jobs.insert(job.id.clone(), job.clone());
        self.news.push(Told::JobChanged(Box::new(job)));
    }

    fn only_flathub_is_newer(&self) -> bool {
        let mut list = self.updates.list.iter();
        list.all(|update| update.name.starts_with("flathub."))
    }

    /// Someone goes to an earlier version in History.
    pub fn visit(&mut self, message: &str) {
        self.status.visiting = Some(Version {
            id: "3f2a".into(),
            message: message.into(),
            computer: "desktop".into(),
            time: "2026-12-21T18:40:00+01:00".into(),
            current: false,
            reach: doma_bus::types::Reach::RightAway,
            local: false,
        });
        self.news.push(Told::Changed);
    }
}

impl Default for FakeDoma {
    fn default() -> FakeDoma {
        FakeDoma::new()
    }
}

/// The services and the catalog for a window that is tested without a desktop. Everything answers at once, unless a test
/// takes the answers away with [`FakeDesktop::hold`].
#[derive(Clone, Default)]
pub struct FakeDesktop(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    doma: FakeDoma,
    shelf: FakeShelf,
    /// What is wrong with the catalog.
    shelf_trouble: Option<String>,
    to: Option<doma_toolkit::Sender<Msg>>,
    holding: bool,
    held: Vec<Msg>,
}

impl Held {
    fn send(&mut self, message: Msg) {
        match &self.to {
            Some(to) if !self.holding => to.send(message),
            _ => self.held.push(message),
        }
    }

    fn send_news(&mut self) {
        for told in std::mem::take(&mut self.doma.news) {
            self.send(Msg::Told(told));
        }
    }
}

impl FakeDesktop {
    pub fn new(doma: FakeDoma, shelf: FakeShelf) -> FakeDesktop {
        let desktop = FakeDesktop::default();
        {
            let mut held = desktop.held();
            held.doma = doma;
            held.shelf = shelf;
        }
        desktop
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something in the profile service, which then says so.
    pub fn doma<T>(&self, change: impl FnOnce(&mut FakeDoma) -> T) -> T {
        let mut held = self.held();
        let result = change(&mut held.doma);
        held.send_news();
        result
    }

    pub fn break_shelf(&self, trouble: Option<&str>) {
        self.held().shelf_trouble = trouble.map(Into::into);
    }

    /// Nothing arrives any more, until [`FakeDesktop::release`].
    pub fn hold(&self) {
        self.held().holding = true;
    }

    pub fn release(&self) {
        let mut held = self.held();
        held.holding = false;
        for message in std::mem::take(&mut held.held) {
            held.send(message);
        }
    }

    pub fn tell(&self, told: Told) {
        self.held().send(Msg::Told(told));
    }
}

impl Outside for FakeDesktop {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let mut held = self.held();
        held.to = Some(cx.sender());
        held.send(Msg::Told(Told::Ready));
    }

    fn connected(&mut self, _: crate::service::Services) {}

    fn ask(&mut self, ask: Ask, _: &mut Cx<Msg>) {
        let mut held = self.held();
        let answer = held.doma.answer(&ask);
        held.send(Msg::Told(answer));
        held.send_news();
    }

    fn read_shelf(&mut self, serial: u64, _: doma_debian::Sources, _: &mut Cx<Msg>) {
        let mut held = self.held();
        let shelf = match &held.shelf_trouble {
            Some(trouble) => Err(trouble.clone()),
            None => Ok(Arc::new(held.shelf.clone()) as Arc<dyn Shelf>),
        };
        held.send(Msg::Shelf(serial, shelf));
    }
}
