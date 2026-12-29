//! A permission service that exists only in memory, with the names and answers of the approved pictures.

use crate::service::{Answer, Permissions, Problem, Tell};
use doma_permissions::{
    Address, App, Change, Everywhere, FileRule, From, Kind, Level, May, Program, Source,
};
use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
pub struct World {
    pub apps: BTreeMap<String, App>,
    pub everywhere: Everywhere,
    /// These run, and feel a change only after a new start.
    pub running: BTreeSet<String>,
    /// What was asked for, in order.
    pub changed: Vec<(String, Vec<Change>)>,
    pub restarted: Vec<String>,
    /// Nobody answers.
    pub gone: bool,
    /// The next change fails with this sentence.
    pub refuse: Option<String>,
    tell: Vec<Tell>,
}

#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<World>>);

impl Fake {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn with(apps: impl IntoIterator<Item = App>) -> Fake {
        let fake = Fake::default();
        let apps = apps.into_iter().map(|app| (app.app.clone(), app));
        fake.world().apps = apps.collect();
        fake
    }

    /// Those of the approved pictures. Their times are seen from the clock of the screen.
    pub fn as_in_the_pictures() -> Fake {
        let clock = std::env::var("DOMA_CLOCK").ok();
        let clock = clock.and_then(|time| time.parse::<jiff::Timestamp>().ok());
        Fake::seen_from(clock.unwrap_or_else(jiff::Timestamp::now).as_second())
    }

    /// The same, seen from this moment.
    pub fn seen_from(now: i64) -> Fake {
        let fake = Fake::with(pictures(now));
        fake.world().running.insert("blender".into());
        fake
    }

    /// Something has changed without a click here: an answer in a question.
    pub fn tell(&self) {
        // Without the lock, because whoever hears it may ask at once.
        let all = self.world().tell.clone();
        all.iter().for_each(|tell| tell());
    }

    fn answer<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut World) -> Result<T, Problem> + Send + 'static,
    ) -> Answer<T> {
        let fake = self.clone();
        Box::pin(async move {
            let mut world = fake.world();
            match world.gone {
                true => Err(Problem::gone()),
                false => run(&mut world),
            }
        })
    }
}

impl Permissions for Fake {
    fn apps(&self) -> Answer<Vec<App>> {
        self.answer(|world| Ok(world.apps.values().cloned().collect()))
    }

    fn app(&self, app: String) -> Answer<App> {
        self.answer(move |world| {
            Ok(world.apps.get(&app).cloned().unwrap_or(App {
                source: Source::of(&app),
                app,
                ..App::default()
            }))
        })
    }

    fn change(&self, app: String, changes: Vec<Change>) -> Answer<bool> {
        let (told, fake) = (self.clone(), self.clone());
        let answer = fake.answer(move |world| {
            if let Some(why) = world.refuse.take() {
                return Err(Problem(why));
            }
            let own = world.apps.entry(app.clone()).or_insert_with(|| App {
                app: app.clone(),
                source: Source::of(&app),
                ..App::default()
            });
            let before = own.clone();
            own.apply(&changes).map_err(Problem)?;
            let runs = world.running.contains(&app) && before.needs_restart(own);
            world.changed.push((app, changes));
            Ok(runs)
        });
        Box::pin(async move {
            let runs = answer.await?;
            told.tell();
            Ok(runs)
        })
    }

    fn everywhere(&self) -> Answer<Everywhere> {
        self.answer(|world| Ok(world.everywhere.clone()))
    }

    fn set_everywhere(&self, everywhere: Everywhere) -> Answer<()> {
        let told = self.clone();
        let answer = self.answer(move |world| {
            world.everywhere = everywhere.checked().map_err(Problem)?;
            Ok(())
        });
        Box::pin(async move {
            answer.await?;
            told.tell();
            Ok(())
        })
    }

    fn restart(&self, app: String) -> Answer<()> {
        self.answer(move |world| {
            world.restarted.push(app);
            Ok(())
        })
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let fake = self.clone();
        Box::pin(async move {
            fake.world().tell.push(tell);
            std::future::pending::<()>().await
        })
    }
}

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

pub fn address(address: &str, allow: bool, last_used: Option<i64>) -> Address {
    Address {
        address: address.into(),
        allow,
        last_used,
        until_closed: false,
    }
}

pub fn folder(path: &str, may: May, last_used: Option<i64>) -> FileRule {
    FileRule {
        path: path.into(),
        may,
        is_folder: true,
        last_used,
        until_closed: false,
    }
}

pub fn file(path: &str, may: May, last_used: Option<i64>) -> FileRule {
    FileRule {
        is_folder: false,
        ..folder(path, may, last_used)
    }
}

pub fn program(
    program: &str,
    from: From,
    answer: Option<Level>,
    last_started: Option<i64>,
) -> Program {
    Program {
        program: program.into(),
        from,
        answer,
        last_started,
        until_closed: false,
    }
}

pub fn app(app: &str, name: &str, icon: &str) -> App {
    App {
        app: app.into(),
        name: name.into(),
        icon: icon.into(),
        source: Source::of(app),
        decided: true,
        ..App::default()
    }
}

/// The apps of the pictures.
pub fn pictures(now: i64) -> Vec<App> {
    let (soon, earlier) = (Some(now - 7 * 60), Some(now - 5 * HOUR));
    let (yesterday, before) = (Some(now - DAY), Some(now - 3 * DAY));
    let levels = |all: &[(Kind, Level)]| all.iter().copied().collect::<BTreeMap<_, _>>();
    vec![
        App {
            addresses: vec![
                address("*.blender.org", true, soon),
                address("github.com", true, yesterday),
                address("stats.example.com", false, soon),
                address("*.ads.example.com", false, None),
            ],
            files: vec![
                folder("~/Projects", May::ReadAndChange, soon),
                file("~/Pictures/sea.png", May::Read, yesterday),
                folder("~/Downloads", May::EmptyFolder, before),
                folder("~/Secret", May::No, before),
            ],
            ..app("blender", "Blender", "blender")
        },
        App {
            files: vec![folder("~/Documents", May::ReadAndChange, yesterday)],
            levels: levels(&[(Kind::Internet, Level::No)]),
            ..app("libreoffice", "LibreOffice", "libreoffice")
        },
        App {
            files: vec![folder("~/Pictures", May::ReadAndChange, earlier)],
            levels: levels(&[(Kind::Internet, Level::No)]),
            ..app("gimp", "GIMP", "gimp")
        },
        App {
            files: vec![folder("~/Secret", May::Read, soon)],
            levels: levels(&[(Kind::Internet, Level::No)]),
            ..app("keepassxc", "KeePassXC", "keepassxc")
        },
        App {
            files: vec![
                file("~/Pictures/sea.png", May::Read, yesterday),
                folder("~/Secret", May::No, yesterday),
            ],
            addresses: vec![address("*.telegram.org", true, soon)],
            at_home: vec![address("192.168.1.20", false, before)],
            programs: vec![program(
                "firefox",
                From::YourApps,
                Some(Level::Yes),
                yesterday,
            )],
            levels: levels(&[(Kind::Microphone, Level::Ask), (Kind::Camera, Level::Ask)]),
            ..app("flathub.telegram", "Telegram", "telegram")
        },
        App {
            files: vec![folder("~/Projects", May::ReadAndChange, earlier)],
            ..app("vscodium", "VS Codium", "vscodium")
        },
        App {
            everything: true,
            ..app("steam", "Steam", "steam")
        },
        App {
            levels: levels(&[
                (Kind::Screen, Level::Yes),
                (Kind::Camera, Level::Yes),
                (Kind::Microphone, Level::Yes),
            ]),
            ..app("obs", "OBS Studio", "obs")
        },
        App {
            programs: vec![
                program("ffmpeg", From::App, None, soon),
                program("melt", From::App, None, soon),
                program("bash", From::App, None, earlier),
                program("firefox", From::YourApps, Some(Level::No), yesterday),
            ],
            files: vec![folder("~/Videos", May::ReadAndChange, soon)],
            ..app("kdenlive", "Kdenlive", "kdenlive")
        },
    ]
}
