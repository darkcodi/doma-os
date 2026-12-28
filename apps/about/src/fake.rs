//! A stand-in for Doma's service, with the made-up owner of the mock: a studio with two computers.
//!
//! It answers a question when it is asked to, and not before. What makes a test hard is up to the test: it can hold an
//! answer back, give a later one first, or let the service vanish.

pub mod bus;

use crate::ask::{Answer, Ask, Code, Entry, Failure, News, Reply};
use doma_bus::types::{Applied, Job, JobState, Opened, Reach, Sources, Status, Version};
use doma_profile::{Activation, Computers, Difference, FileRule, Setup, Shortcut, Wallpaper};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Fake {
    pub setup: Setup,
    pub status: Status,
    /// The version of the profile that runs, if it is committed.
    pub profile: Option<Version>,
    pub folders: BTreeMap<String, Vec<Entry>>,
    pub opened: BTreeMap<String, Opened>,
    /// What checking the build of an opened profile leads to.
    pub checked: Option<Opened>,
    pub jobs: Vec<Job>,
    /// Answers for the next questions of this kind, by the name of the question.
    pub refuse: Vec<(&'static str, Failure)>,
    /// Everything it was asked, without what only reads.
    pub done: Vec<Ask>,
}

pub fn difference(key: &str, text: &str, sensitive: bool) -> Difference {
    Difference {
        key: key.into(),
        text: text.into(),
        activation: Activation::Rebuild,
        sensitive,
        computers: Vec::new(),
    }
}

fn shortcut(keys: &str, open: &str) -> Shortcut {
    Shortcut {
        keys: keys.into(),
        open: Some(open.into()),
        action: None,
        run: None,
    }
}

fn folder(name: &str) -> Entry {
    Entry {
        name: name.into(),
        folder: true,
        size: 0,
    }
}

impl Default for Fake {
    fn default() -> Self {
        let mut setup: Setup = serde_json::from_value(serde_json::json!({
            "schema": 1,
            "name": "Animation studio",
            "build": "1.0",
        }))
        .unwrap_or_else(|e| unreachable!("a plain setup is valid: {e}"));
        setup.software.apps = vec!["firefox".into(), "blender".into()];
        setup.shortcuts = vec![
            shortcut("Super+Return", "terminal"),
            shortcut("Super+E", "explorer"),
            shortcut("Super+B", "blender"),
        ];
        setup.services = [("printing".into(), true)].into();
        setup.appearance.wallpaper = Some(Wallpaper {
            file: "assets/harbor.jpg".into(),
            fit: Default::default(),
        });
        setup.git.private = Some(REPOSITORY.into());
        let open = FileRule {
            include: true,
            encrypted: false,
        };
        let closed = FileRule {
            include: true,
            encrypted: true,
        };
        setup.files = [
            ("~/Projects".into(), open),
            ("~/Projects/contract.pdf".into(), closed),
            ("~/recovery-codes.txt".into(), closed),
            ("~/studio-notes.txt".into(), open),
        ]
        .into();

        Fake {
            setup,
            status: Status {
                computer: Some("desktop".into()),
                computers: vec!["desktop".into()],
                ..Status::default()
            },
            profile: Some(Version {
                id: "176c0b7f31aa".into(),
                message: "Set up my animation studio".into(),
                computer: "desktop".into(),
                time: "2026-12-24T13:58:00+01:00".into(),
                current: true,
                reach: Reach::RightAway,
                local: false,
            }),
            folders: [
                (
                    "~".into(),
                    vec![
                        folder("Documents"),
                        folder("Projects"),
                        folder(".ssh"),
                        Entry {
                            name: "studio-notes.txt".into(),
                            folder: false,
                            size: 3_000,
                        },
                    ],
                ),
                ("~/Documents".into(), Vec::new()),
            ]
            .into(),
            opened: [(REPOSITORY.into(), studio())].into(),
            checked: None,
            jobs: Vec::new(),
            refuse: Vec::new(),
            done: Vec::new(),
        }
    }
}

pub const REPOSITORY: &str = "git@codeberg.org:studio/doma-profile.git";

/// What a new computer finds in the owner's repository.
pub fn studio() -> Opened {
    let mut differences = vec![difference(
        "shortcut.Super+R",
        "Super + R runs ~/bin/record --start",
        true,
    )];
    for (app, title) in [
        ("ardour", "Ardour"),
        ("audacity", "Audacity"),
        ("hydrogen", "Hydrogen"),
        ("musescore", "MuseScore"),
        ("qsynth", "Qsynth"),
        ("vlc", "VLC"),
    ] {
        differences.push(difference(
            &format!("software.apps.{app}"),
            &format!("{title} installed"),
            false,
        ));
    }
    for (keys, title) in [("A", "Audacity"), ("D", "Ardour"), ("M", "MuseScore")] {
        differences.push(difference(
            &format!("shortcut.Super+{keys}"),
            &format!("Super + {keys} opens {title}"),
            false,
        ));
    }
    differences.push(difference(
        "appearance.wallpaper",
        "Wallpaper: meadow.jpg",
        false,
    ));
    Opened {
        snapshot: "sha256-9d1c".into(),
        name: "Animation studio".into(),
        source: REPOSITORY.into(),
        revision: Some("7be41c09d2f1".into()),
        build: "1.0".into(),
        official_build: true,
        unchecked: None,
        computers: vec!["studio".into()],
        differences,
    }
}

impl Fake {
    fn job(&mut self, kind: &str) -> Answer {
        let id = format!("job-{}", self.jobs.len() + 1);
        self.jobs.push(Job {
            id: id.clone(),
            kind: kind.into(),
            about: None,
            state: JobState::Running,
            text: String::new(),
            percent: None,
            error: None,
            code: None,
            result: None,
        });
        Answer::Name(id)
    }

    /// Moves the latest job on, and returns what the service would say about it.
    pub fn move_on(&mut self, change: impl FnOnce(&mut Job)) -> Job {
        match self.jobs.last_mut() {
            Some(job) => {
                change(job);
                job.clone()
            }
            None => panic!("no job was started"),
        }
    }

    pub fn finish(&mut self, result: serde_json::Value) -> Job {
        self.move_on(|job| {
            job.state = JobState::Done;
            job.result = Some(result);
        })
    }

    pub fn fail(&mut self, code: &str, error: &str) -> Job {
        self.move_on(|job| {
            job.state = JobState::Failed;
            job.code = Some(code.into());
            job.error = Some(error.into());
        })
    }

    pub fn answer(&mut self, ask: &Ask) -> Reply {
        let name = format!("{ask:?}");
        if let Some(at) = self
            .refuse
            .iter()
            .position(|(kind, _)| name.starts_with(kind))
        {
            return Err(self.refuse.remove(at).1);
        }
        let missing = |what: &str| Failure::new(Code::NotFound, format!("There is no {what}."));
        Ok(match ask {
            Ask::Setup => Answer::Setup(Box::new(self.setup.clone())),
            Ask::Status => Answer::Status(Box::new(self.status.clone())),
            Ask::Sources => Answer::Sources(Sources {
                build: self.setup.build.clone(),
                official_build: doma_profile::is_official_build(&self.setup.build),
                build_revision: Some("4f1c9e2a77d0".into()),
                build_time: Some("2026-12-20T17:40:00+01:00".into()),
                profile: self.profile.clone(),
            }),
            Ask::Job(id) => {
                let job = self.jobs.iter().find(|j| j.id == *id);
                Answer::Job(job.cloned().ok_or_else(|| missing("such job"))?)
            }
            Ask::Folder(path) => {
                let entries = self.folders.get(path).cloned();
                Answer::Entries(entries.ok_or_else(|| missing("such folder"))?)
            }
            Ask::Open {
                source, computer, ..
            } => {
                let text = format!("There is nothing at {source}.");
                let opened = self.opened.get(source).cloned();
                let mut opened = opened.ok_or(Failure::new(Code::NotFound, text))?;
                if opened.computers.len() > 1 && computer.is_empty() {
                    opened.snapshot.clear();
                    opened.differences.clear();
                }
                Answer::Opened(Box::new(opened))
            }
            Ask::CheckBuild(snapshot) => {
                let text = format!("Nobody can check {snapshot}.");
                let checked = self.checked.clone();
                Answer::Opened(Box::new(checked.ok_or(Failure::new(Code::NotFound, text))?))
            }
            ask => {
                self.done.push(ask.clone());
                match ask {
                    Ask::UseHere(_) => self.job("activate"),
                    Ask::Activate(_) => self.job("activate"),
                    Ask::Build => self.job("build"),
                    Ask::Apply(changes) => {
                        let build = changes.iter().any(|c| {
                            matches!(c, doma_profile::Change::Set { key, computers: Computers::All, .. } if key == "build")
                        });
                        Answer::Applied(Applied {
                            changed: true,
                            activation: if build {
                                Activation::Rebuild
                            } else {
                                Activation::Live
                            },
                            files: vec!["doma.toml".into()],
                        })
                    }
                    _ => Answer::Done,
                }
            }
        })
    }
}

/// The stand-in in the hands of a test, while an app asks it.
#[derive(Clone, Default)]
pub struct StandIn(std::sync::Arc<std::sync::Mutex<Inside>>);

#[derive(Default)]
struct Inside {
    fake: Fake,
    silent: bool,
    /// Whoever listens to news.
    tell: Option<Tell>,
}

type Tell = Box<dyn Fn(News) + Send>;

impl StandIn {
    pub fn new(fake: Fake) -> StandIn {
        StandIn(std::sync::Arc::new(std::sync::Mutex::new(Inside {
            fake,
            ..Inside::default()
        })))
    }

    fn inside(&self) -> std::sync::MutexGuard<'_, Inside> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Looks into it, or changes it.
    pub fn with<T>(&self, look: impl FnOnce(&mut Fake) -> T) -> T {
        look(&mut self.inside().fake)
    }

    /// From now on, questions get no answer at all.
    pub fn be_silent(&self, silent: bool) {
        self.inside().silent = silent;
    }

    pub fn answer(&self, ask: &Ask) -> Option<Reply> {
        let mut inside = self.inside();
        (!inside.silent).then(|| inside.fake.answer(ask))
    }

    pub fn listen(&self, tell: impl Fn(News) + Send + 'static) {
        self.inside().tell = Some(Box::new(tell));
    }

    /// Says something to the app that listens.
    pub fn tell(&self, news: News) {
        if let Some(tell) = &self.inside().tell {
            tell(news);
        }
    }

    /// Moves the latest job on, and says so.
    pub fn job(&self, change: impl FnOnce(&mut Job)) {
        let job = self.with(|fake| fake.move_on(change));
        self.tell(News::Job(job.into()));
    }

    pub fn finish(&self, result: serde_json::Value) {
        let job = self.with(|fake| fake.finish(result));
        self.tell(News::Job(job.into()));
    }

    pub fn fail(&self, code: &str, error: &str) {
        let job = self.with(|fake| fake.fail(code, error));
        self.tell(News::Job(job.into()));
    }
}
