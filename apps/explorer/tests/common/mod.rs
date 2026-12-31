//! A stage for Explorer: real files in a temporary home folder, and a profile service that does as it is told.
#![allow(dead_code)]

use doma_bus::types::{Cleared, FileVersion, Job, JobState, Reach, Status, Uncommitted, Version};
use doma_explorer::home::Home;
use doma_explorer::model::{
    Answers, Ask, Explorer, Folder, Item, Moving, News, Preferences, Saved, Show, Window,
};
use doma_explorer::outside::{Hands, apps::Apps};
use doma_explorer::rules::Rules;
use doma_explorer::words::Now;
use doma_guard::files::fake::FakeFiles;
use doma_profile::{Activation, Change, Computers, Difference, FileRule, Setup};
use doma_protected_windows::picker;
use doma_taskbar::installed::Places;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(20);

pub fn now() -> Now {
    Now::is("2026-12-24T14:05:00+01:00[Europe/Berlin]").unwrap()
}

/// The apps in a home folder, and none of the computer that runs the tests.
pub fn apps_in(home: &Path) -> Apps {
    Apps::new(vec![home.join(".config")], vec![home.join(".local/share")])
}

/// Installs an app that says it opens these kinds of files.
pub fn install(home: &Path, id: &str, name: &str, kinds: &str) {
    let folder = home.join(".local/share/applications");
    fs::create_dir_all(&folder).unwrap();
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nIcon={id}\nExec={id} %F\nMimeType={kinds}\n"
    );
    fs::write(folder.join(format!("{id}.desktop")), text).unwrap();
}

/// A profile service in memory.
pub struct Service {
    pub setup: Setup,
    pub computers: Vec<String>,
    /// Every request says this instead of doing anything.
    pub refuses: Option<String>,
    /// Keeps folders without anybody watching.
    pub quick: bool,
    pub applied: Vec<Vec<Change>>,
    pub lapsing: BTreeSet<String>,
    pub uncommitted: Vec<String>,
    pub versions: Vec<Version>,
    pub cleared: Vec<Cleared>,
    /// What apps may do, by the permission service.
    pub answers: Answers,
    /// These run, and a change makes them start again.
    pub running: Vec<String>,
    pub restarted: Vec<String>,
    /// Which files are protected.
    pub guard: FakeFiles,
    /// Nobody answers for the guard, for this reason.
    pub guard_is_gone: Option<String>,
    /// What went to the Trash from a protected folder.
    pub trashed: Vec<(String, PathBuf)>,
    /// The work that sends files to another device.
    pub sending: Option<u64>,
    jobs: u32,
}

impl Service {
    pub fn new() -> Self {
        let setup = serde_json::json!({"schema": 1, "name": "Test", "build": "1.0"});
        Service {
            setup: serde_json::from_value(setup).unwrap(),
            computers: vec!["desktop".into()],
            refuses: None,
            quick: true,
            applied: Vec::new(),
            lapsing: BTreeSet::new(),
            uncommitted: Vec::new(),
            versions: Vec::new(),
            cleared: Vec::new(),
            answers: Answers::default(),
            running: Vec::new(),
            restarted: Vec::new(),
            guard: FakeFiles::default(),
            guard_is_gone: None,
            trashed: Vec::new(),
            sending: None,
            jobs: 0,
        }
    }

    pub fn keeps(&mut self, folders: &[&str]) {
        self.setup.keep.folders = folders.iter().map(|f| f.to_string()).collect();
    }

    pub fn includes(&mut self, path: &str, encrypted: bool) {
        self.setup.files.insert(
            path.into(),
            FileRule {
                include: true,
                encrypted,
            },
        );
    }

    pub fn leaves_out(&mut self, path: &str) {
        self.setup.files.insert(
            path.into(),
            FileRule {
                include: false,
                encrypted: false,
            },
        );
    }

    pub fn kept(&self) -> Vec<&str> {
        self.setup.keep.folders.iter().map(String::as_str).collect()
    }

    pub fn rule(&self, path: &str) -> Option<(bool, bool)> {
        self.setup
            .files
            .get(path)
            .map(|rule| (rule.include, rule.encrypted))
    }

    fn change(&mut self, change: &Change) {
        match change {
            Change::Keep { folder, .. } => {
                self.setup.keep.temporary.retain(|f| f != folder);
                self.setup.keep.folders.push(folder.clone());
            }
            Change::KeepFile { path, keep, .. } => {
                self.setup.keep.files.retain(|file| file != path);
                if *keep {
                    self.setup.keep.files.push(path.clone());
                }
            }
            Change::Set { key, value, .. } if key.starts_with("open-with.") => {
                let kind = key["open-with.".len()..].to_owned();
                let app = value.as_str().unwrap().to_owned();
                self.setup.open_with.insert(kind, app);
            }
            Change::StopKeeping { folder, .. } => {
                self.setup.keep.folders.retain(|f| f != folder);
                if self.setup.keep.all().contains(folder) {
                    self.setup.keep.temporary.push(folder.clone());
                }
            }
            Change::SetFile {
                path,
                include,
                encrypted,
                ..
            } => {
                let old = self.setup.files.remove(path);
                if include.is_none() && encrypted.is_none() {
                    return;
                }
                let above = Rules::of(&self.setup).repo(path);
                let include = include.or(old.map(|o| o.include)).unwrap_or(false);
                let encrypted = include && encrypted.or(old.map(|o| o.encrypted)).unwrap_or(false);
                let same = match above {
                    doma_explorer::rules::Repo::No | doma_explorer::rules::Repo::LeftOut => {
                        !include
                    }
                    doma_explorer::rules::Repo::Included => include && !encrypted,
                    doma_explorer::rules::Repo::Encrypted => encrypted,
                };
                if !same {
                    self.setup
                        .files
                        .insert(path.clone(), FileRule { include, encrypted });
                }
            }
            Change::Moved { from, to } => {
                let new = |old: &str| {
                    let rest = old.strip_prefix(from.as_str())?;
                    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
                };
                for folder in self
                    .setup
                    .keep
                    .folders
                    .iter_mut()
                    .chain(&mut self.setup.keep.files)
                {
                    if let Some(new) = new(folder) {
                        *folder = new;
                    }
                }
                self.setup.keep.folders.sort();
                self.setup.keep.folders.dedup();
                let files = std::mem::take(&mut self.setup.files);
                self.setup.files = files
                    .into_iter()
                    .map(|(path, rule)| (new(&path).unwrap_or(path), rule))
                    .collect();
            }
            other => panic!("Explorer has no business with {other:?}"),
        }
    }

    pub fn job(&self, number: u32, state: JobState) -> Job {
        Job {
            id: format!("job-{number}"),
            kind: "keep".into(),
            about: None,
            state,
            text: String::new(),
            percent: None,
            error: None,
            code: None,
            result: None,
        }
    }

    pub fn progress(&self, step: Moving, done: u64, total: u64) -> News {
        let state = if matches!(step, Moving::Waiting(_)) {
            JobState::Waiting
        } else {
            JobState::Running
        };
        let mut job = self.job(self.jobs, state);
        job.result = Some(serde_json::json!(doma_bus::types::KeepProgress {
            step,
            done,
            total
        }));
        News::Job(job)
    }

    /// What the guard says after everything that has happened.
    pub fn protection(&self) -> News {
        let gone = self.guard_is_gone.clone();
        News::Protection(gone.map_or_else(|| Ok(Box::new(self.guard.has())), Err))
    }

    pub fn answer(&mut self, ask: Ask) -> Vec<News> {
        let refused = self.refuses.clone();
        let or = |why: Option<String>| why.map_or(Ok(()), Err);
        match ask {
            Ask::Setup => {
                let setup = News::Setup(match refused {
                    Some(why) => Err(why),
                    None => Ok(Box::new(self.setup.clone())),
                });
                vec![setup, self.protection()]
            }
            Ask::Protect(steps) => {
                let done = steps.into_iter().all(|step| self.guard.does(step));
                let done = done.then_some(()).ok_or("This changes nothing.".into());
                vec![self.protection(), News::Protected(done)]
            }
            Ask::Using { turn, .. } => vec![News::Using {
                turn,
                using: self.guard.are_using(),
            }],
            Ask::Programs => {
                let places = Places::from_environment(|_| None);
                vec![News::Programs(Arc::new(picker::Apps::read(
                    places,
                    "/".into(),
                    Vec::new(),
                )))]
            }
            Ask::LookAt {
                window,
                turn,
                wanted,
                ..
            } => {
                let (picker::Wanted::App(name) | picker::Wanted::Typed(name)) = wanted;
                let path = format!("/nix/store/{}-{name}-1.0/bin/{name}", "a".repeat(32));
                let seen = Ok(self.guard.sees(&path));
                vec![News::LookedAt { window, turn, seen }]
            }
            Ask::Trashed(trashed) => {
                self.trashed.extend(trashed.clone());
                Vec::new()
            }
            Ask::Status => {
                let difference = Difference {
                    key: "explorer".into(),
                    text: String::new(),
                    activation: Activation::Live,
                    sensitive: false,
                    computers: Vec::new(),
                };
                vec![News::Status(Ok(Box::new(Status {
                    computer: self.computers.first().cloned(),
                    computers: self.computers.clone(),
                    uncommitted: vec![Uncommitted {
                        id: "1".into(),
                        difference,
                        files: self.uncommitted.clone(),
                        when: None,
                    }],
                    ..Status::default()
                })))]
            }
            Ask::Lapsing(folders) => {
                vec![News::Lapsing(
                    folders
                        .into_iter()
                        .map(|f| (f.clone(), self.lapsing.contains(&f)))
                        .collect(),
                )]
            }
            Ask::Keep(folder) => {
                self.jobs += 1;
                let id = format!("job-{}", self.jobs);
                let started = News::KeepStarted {
                    folder: folder.clone(),
                    job: refused.clone().map_or(Ok(id), Err),
                };
                if self.quick && refused.is_none() {
                    self.change(&Change::Keep {
                        folder,
                        computers: Computers::All,
                    });
                    // The signal overtakes the answer, as it may on a real bus.
                    vec![News::Job(self.job(self.jobs, JobState::Done)), started]
                } else {
                    vec![started]
                }
            }
            Ask::StopKeeping(folder) => {
                if refused.is_none() {
                    self.change(&Change::StopKeeping {
                        folder: folder.clone(),
                        computers: Computers::All,
                    });
                    self.lapsing.insert(folder.clone());
                }
                vec![News::StoppedKeeping {
                    folder,
                    result: or(refused),
                }]
            }
            Ask::Apply { changes, about } => {
                if refused.is_none() {
                    for change in &changes {
                        self.change(change);
                    }
                    self.applied.push(changes);
                }
                vec![News::Applied {
                    about,
                    result: or(refused),
                }]
            }
            Ask::Apps { turn } => vec![News::Apps {
                turn,
                result: match refused {
                    Some(why) => Err(why),
                    None => Ok(Box::new(self.answers.clone())),
                },
            }],
            Ask::ChangeApps(rights) => {
                if let Some(why) = refused {
                    return vec![News::AppsChanged(Err(why))];
                }
                let mut again = Vec::new();
                for (id, changes) in rights.changes {
                    let mut apps = self.answers.apps.iter_mut();
                    let known = apps.find(|known| known.app.app == id).unwrap();
                    known.app.apply(&changes).unwrap();
                    if self.running.contains(&id) {
                        again.push((id, known.app.name.clone()));
                    }
                }
                if let Some((folder, closed)) = rights.closed {
                    let folders = &mut self.answers.everywhere.closed_folders;
                    folders.retain(|own| *own != folder);
                    folders.extend(closed.then_some(folder));
                }
                vec![News::AppsChanged(Ok(again)), News::RightsChanged]
            }
            Ask::RestartApp(app) => {
                self.restarted.push(app);
                vec![News::AppsChanged(Ok(Vec::new()))]
            }
            Ask::Versions { turn, .. } => {
                vec![News::Versions {
                    turn,
                    result: refused.map_or_else(
                        || {
                            let sized = |version| FileVersion {
                                version,
                                size: 3000,
                            };
                            Ok(self.versions.iter().cloned().map(sized).collect())
                        },
                        Err,
                    ),
                }]
            }
            Ask::Cleared => vec![News::Cleared(refused.map_or(Ok(self.cleared.clone()), Err))],
            Ask::EraseCleared(ids) => {
                self.cleared.retain(|item| !ids.contains(&item.id));
                vec![News::ErasedCleared(or(refused))]
            }
            Ask::Send { work, .. } => {
                self.sending = Some(work);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

pub struct Stage {
    dir: tempfile::TempDir,
    pub files: Explorer,
    pub service: Service,
    hands: Hands,
    apps: Apps,
    tell: Sender<News>,
    news: Receiver<News>,
    running: Arc<AtomicUsize>,
    /// Asks that are kept back, to be answered late or never.
    hold: Vec<fn(&Ask) -> bool>,
    pub held: Vec<Ask>,
    /// Asks that went to a program that this stage doesn't have.
    pub sent: Vec<Ask>,
    timers: Vec<u64>,
}

impl Stage {
    pub fn new(paths: &[&str]) -> Self {
        Self::with(paths, |_| {})
    }

    /// A home folder with these files. A name that ends with a slash is a folder.
    pub fn with(paths: &[&str], set_up: impl FnOnce(&mut Service)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        for path in paths {
            let place = root.join(path);
            if path.ends_with('/') {
                fs::create_dir_all(place).unwrap();
            } else {
                fs::create_dir_all(place.parent().unwrap()).unwrap();
                fs::write(place, format!("this is {path}\n")).unwrap();
            }
        }
        let mut service = Service::new();
        set_up(&mut service);
        Self::holding(
            dir,
            service,
            Saved::default(),
            Preferences::default(),
            Vec::new(),
        )
    }

    fn holding(
        dir: tempfile::TempDir,
        service: Service,
        saved: Saved,
        preferences: Preferences,
        hold: Vec<fn(&Ask) -> bool>,
    ) -> Self {
        let root = fs::canonicalize(dir.path()).unwrap();
        let (tell, news) = channel();
        let changed = tell.clone();
        let home = Home::new(&root);
        let apps = apps_in(&root);
        let hands = Hands::new(
            home.clone(),
            &root.join(".local/share"),
            apps.clone(),
            move |changes| {
                let _ = changed.send(News::Changed(changes));
            },
        )
        .helped_by(env!("CARGO_BIN_EXE_doma-explorer").into());
        let mut stage = Stage {
            dir,
            apps,
            files: Explorer::with_preferences(home, saved, preferences),
            service,
            hands,
            tell,
            news,
            running: Arc::default(),
            hold,
            held: Vec::new(),
            sent: Vec::new(),
            timers: Vec::new(),
        };
        stage.settle();
        stage
    }

    /// Stops Explorer and starts it again with what it saved, by way of the text on the disk.
    pub fn restart(self) -> Self {
        let saved = serde_json::to_string(&self.files.save("boot")).unwrap();
        let saved: Saved = serde_json::from_str(&saved).unwrap();
        let choices = Preferences::read(&serde_json::json!(self.files.preferences()));
        let Stage { dir, service, .. } = self;
        Self::holding(
            dir,
            service,
            saved.in_session("boot", None),
            choices,
            Vec::new(),
        )
    }

    /// The same, and what was held back is held back from the start.
    pub fn restart_held(self) -> Self {
        let hold = self.hold.clone();
        let saved = self.files.save("boot");
        let choices = self.files.preferences().clone();
        let Stage { dir, service, .. } = self;
        Self::holding(dir, service, saved, choices, hold)
    }

    /// The end of Explorer, as after SIGTERM.
    pub fn end(&mut self) {
        self.hands.end();
    }

    pub fn path(&self, short: &str) -> PathBuf {
        self.files.home().long(short).unwrap()
    }

    pub fn write(&self, short: &str, text: &str) {
        fs::write(self.path(short), text).unwrap();
    }

    pub fn text(&self, short: &str) -> String {
        fs::read_to_string(self.path(short)).unwrap_or_else(|e| format!("{short}: {e}"))
    }

    pub fn exists(&self, short: &str) -> bool {
        self.path(short).symlink_metadata().is_ok()
    }

    /// Keeps back asks like this one.
    pub fn hold(&mut self, which: fn(&Ask) -> bool) {
        self.hold.push(which);
    }

    /// Answers everything that was kept back, the last one first.
    pub fn release(&mut self) {
        self.hold.clear();
        for ask in std::mem::take(&mut self.held).into_iter().rev() {
            self.carry_out(ask);
        }
        self.settle();
    }

    fn carry_out(&mut self, ask: Ask) {
        if let Ask::Wait { token, .. } = ask {
            self.timers.push(token);
            return;
        }
        let ask = match self.hands.work(ask) {
            Ok(work) => {
                self.running.fetch_add(1, Ordering::SeqCst);
                let (tell, running) = (self.tell.clone(), self.running.clone());
                std::thread::spawn(move || {
                    work(&|news| {
                        let _ = tell.send(news);
                    });
                    running.fetch_sub(1, Ordering::SeqCst);
                });
                return;
            }
            Err(ask) => ask,
        };
        if ask == Ask::Setup {
            self.apps.follow(&self.service.setup.open_with);
        }
        let answers = self.service.answer(ask.clone());
        if answers.is_empty() {
            self.sent.push(ask);
        }
        for news in answers {
            self.files.news(news);
        }
    }

    /// Goes on until everybody is done, or waits for an answer.
    pub fn settle(&mut self) {
        let end = Instant::now() + DEADLINE;
        loop {
            for ask in self.files.asks() {
                if self.hold.iter().any(|holds| holds(&ask)) {
                    self.held.push(ask);
                } else {
                    self.carry_out(ask);
                }
            }
            let mut any = false;
            while let Ok(news) = self.news.try_recv() {
                self.files.news(news);
                any = true;
            }
            if any {
                continue;
            }
            let questions = self
                .files
                .windows()
                .iter()
                .filter(|w| matches!(w.what, Show::Question(_)))
                .count();
            if self.running.load(Ordering::SeqCst) <= questions {
                // Something may have been said between the two looks.
                match self.news.try_recv() {
                    Ok(news) => self.files.news(news),
                    Err(_) => {
                        let asks = self.files.asks();
                        if asks.is_empty() {
                            return;
                        }
                        for ask in asks {
                            if self.hold.iter().any(|holds| holds(&ask)) {
                                self.held.push(ask);
                            } else {
                                self.carry_out(ask);
                            }
                        }
                    }
                }
                continue;
            }
            assert!(Instant::now() < end, "it never settles");
            if let Ok(news) = self.news.recv_timeout(Duration::from_millis(5)) {
                self.files.news(news);
            }
        }
    }

    /// Waits until the kernel has told what the test waits for.
    pub fn until(&mut self, what: &str, is: impl Fn(&Stage) -> bool) {
        let end = Instant::now() + DEADLINE;
        self.settle();
        while !is(self) {
            assert!(Instant::now() < end, "waited in vain: {what}");
            if let Ok(news) = self.news.recv_timeout(Duration::from_millis(50)) {
                self.files.news(news);
            }
            self.settle();
        }
    }

    /// All waits are over.
    pub fn time_passes(&mut self) {
        for token in std::mem::take(&mut self.timers) {
            self.files.news(News::Time(token));
        }
        self.settle();
    }

    pub fn hears(&mut self, news: News) {
        self.files.news(news);
        self.settle();
    }

    pub fn moving(&mut self, step: Moving, done: u64, total: u64) {
        self.hears(self.service.progress(step, done, total));
    }

    // The hands of a person.

    pub fn open(&mut self, name: &str) -> String {
        self.files.open_named(name);
        self.settle();
        self.last().key.clone()
    }

    pub fn open_in(&mut self, key: &str, name: &str) -> String {
        self.files.open(key, OsStr::new(name));
        self.settle();
        self.last().key.clone()
    }

    pub fn select(&mut self, key: &str, names: &[&str]) {
        self.files.select(key, names.iter().map(OsString::from));
    }

    pub fn click(&mut self, key: &str, id: &str) {
        self.files.click(key, id);
        self.settle();
    }

    /// Selects something and chooses a command for it.
    pub fn choose(&mut self, key: &str, name: &str, id: &str) {
        self.select(key, &[name]);
        let folder = self.files.folder(key).unwrap();
        let menu = self.files.context_menu(key, folder);
        let item = menu
            .iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("no {id} for {name}: {menu:#?}"));
        assert!(!item.off, "{id} is off for {name}");
        self.click(key, id);
    }

    /// The entry of a menu at the top of a window.
    pub fn command(&self, key: &str, id: &str) -> Option<Item> {
        let menus = self.files.menus(key);
        let items = menus.into_iter().flat_map(|menu| menu.items);
        let all = items.flat_map(|item| [vec![item.clone()], item.inside].concat());
        all.into_iter().find(|item| item.id == id)
    }

    pub fn item(&mut self, key: &str, name: &str, id: &str) -> Option<Item> {
        self.select(key, &[name]);
        let folder = self.files.folder(key).unwrap();
        self.files
            .context_menu(key, folder)
            .into_iter()
            .find(|item| item.id == id)
    }

    // The eyes of a person.

    pub fn last(&self) -> &Window {
        self.files.windows().last().expect("no window is open")
    }

    pub fn folder(&self, key: &str) -> &Folder {
        self.files
            .folder(key)
            .unwrap_or_else(|| panic!("{key} isn't open"))
    }

    pub fn names(&self, key: &str) -> Vec<String> {
        self.folder(key)
            .shown()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect()
    }

    /// `Projects | Kept | Included | 9 items`
    pub fn line(&self, key: &str, name: &str) -> String {
        let folder = self.folder(key);
        let entry = folder
            .entry(OsStr::new(name))
            .unwrap_or_else(|| panic!("{name} isn't in {key}"));
        let row = self.files.row(folder, entry, &now());
        let much = if row.folder { row.items } else { row.size };
        format!(
            "{} | {} | {} | {much}",
            row.name,
            row.after_restart,
            row.repo.words()
        )
    }

    pub fn status(&self, key: &str) -> (String, &'static str) {
        let kept = self.files.persistence(self.folder(key));
        (kept.words, kept.value)
    }

    /// The rows under the bar of a folder that waits.
    pub fn waits(&self, key: &str) -> Vec<String> {
        self.files.persistence(self.folder(key)).waits
    }

    /// The bold sentence of the message that is open, and what follows.
    pub fn message(&self) -> Option<(String, String)> {
        self.files
            .windows()
            .iter()
            .rev()
            .find_map(|window| match &window.what {
                Show::Alert(alert) => Some((alert.text.clone(), alert.more.clone())),
                _ => None,
            })
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.files.window(key).is_some()
    }

    pub fn title(&self, key: &str) -> String {
        self.files.title(self.files.window(key).unwrap())
    }
}

pub fn version(id: &str, message: &str, time: &str) -> Version {
    Version {
        id: id.into(),
        message: message.into(),
        computer: "desktop".into(),
        time: time.into(),
        current: false,
        reach: Reach::RightAway,
        local: false,
    }
}

pub fn cleared(id: &str, path: &str, until: &str) -> Cleared {
    Cleared {
        id: id.into(),
        path: path.into(),
        folder: false,
        size: 33_000_000,
        cleared: "2026-12-23T09:00:00+01:00".into(),
        until: until.into(),
    }
}

pub fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Apps with answers for `~/Scratch`, and others.
pub fn reaching() -> Vec<doma_explorer::model::Known> {
    use doma_explorer::model::{AppIcon, Known};
    use doma_permissions::{App, FileRule, Level, May};
    let time = |time: &str| Some(time.parse::<jiff::Timestamp>().unwrap().as_second());
    let app = |id: &str, name: &str, files: &[(&str, May, &str)]| Known {
        app: App {
            app: id.into(),
            name: name.into(),
            decided: true,
            files: files
                .iter()
                .map(|(path, may, used)| FileRule {
                    path: path.to_string(),
                    may: *may,
                    is_folder: true,
                    last_used: time(used),
                    until_closed: false,
                })
                .collect(),
            ..App::default()
        },
        icon: AppIcon::look(id),
    };
    let (today, before) = ("2026-12-24T13:58:00Z", "2026-12-23T10:00:00Z");
    let all = App {
        everything: true,
        ..app("firefox", "Firefox", &[]).app
    };
    let levels = [(doma_permissions::Kind::Folders, Level::No)];
    let no = App {
        levels: levels.into(),
        ..app("blender", "Blender", &[]).app
    };
    vec![
        app("telegram", "Telegram", &[("~/Scratch", May::No, before)]),
        app("keepassxc", "KeePassXC", &[("~/Scratch", May::Read, today)]),
        app(
            "vscodium",
            "VS Codium",
            &[("~/Scratch", May::ReadAndChange, today)],
        ),
        app(
            "gimp",
            "GIMP",
            &[
                ("~/Projects", May::ReadAndChange, before),
                ("~/Pictures", May::Read, before),
            ],
        ),
        Known {
            app: all,
            icon: AppIcon::look("firefox"),
        },
        Known {
            app: no,
            icon: AppIcon::look("blender"),
        },
    ]
}
