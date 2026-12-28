//! Fakes that answer late, refuse or vanish, and a bench that runs Control Panel against them without a window.

use crate::frame::{Frame, Msg};
use crate::page::{AnyPage, Cx, Page, Sender, Wish, Work};
use crate::service::{Answer, Fault, News, Service};
use crate::words::Clock;
use doma_bus::types::{
    Access, Applied, Asking, Cleared, Computer, GitKey, GitState, Pushed, Repository, Secrets,
    Status, Version,
};
use doma_profile::{Activation, Change, Computers, Profile, Setup};
use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::Notify;
use zeroize::Zeroizing;

/// The time in the approved mock.
pub const NOW: &str = "2026-12-24T14:05:00+01:00";

/// A key that opens nothing.
pub const PUBLIC_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g amber@desktop";

/// The profile of the approved mock, with two computers.
pub const PROFILE: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "doma:plain" }

[night-light]
on = true

[software]
apps = [
  "firefox",
]

[services]
printing = true

[keep]
folders = [
  "~/Documents",
  "~/Projects",
]

[git]
private = "git@codeberg.org:studio/doma-profile.git"
public = "git@codeberg.org:studio/my-desktop.git"

[[shortcut]]
keys = "Super+E"
open = "explorer"

[[shortcut]]
keys = "Super+Return"
open = "software"
"#;

pub struct World {
    _folder: TempDir,
    pub profile: Profile,
    pub here: String,
    pub status: Status,
    pub computers: Vec<Computer>,
    pub asking: Vec<Asking>,
    pub access: Access,
    pub secrets: Secrets,
    pub git: GitState,
    pub repositories: HashMap<String, Repository>,
    pub cleared: Vec<Cleared>,
    /// What was asked for, by the name of the method, with what came along.
    pub calls: Vec<(&'static str, String)>,
    held: HashSet<&'static str>,
    refuse: HashMap<&'static str, VecDeque<Fault>>,
    gone: bool,
    tell: Vec<Sender<News>>,
}

/// A profile service on a real profile in a temporary folder, with the other programs beside it.
#[derive(Clone)]
pub struct Fake {
    world: Arc<Mutex<World>>,
    moved: Arc<Notify>,
}

impl Default for Fake {
    fn default() -> Fake {
        Fake::new()
    }
}

impl Fake {
    /// Two computers. This one is the desktop.
    pub fn new() -> Fake {
        Fake::with(PROFILE, &["desktop", "thinkpad"])
    }

    pub fn with(profile: &str, computers: &[&str]) -> Fake {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let root = folder.path();
        std::fs::write(root.join("doma.toml"), profile).expect("write doma.toml");
        std::fs::create_dir(root.join("assets")).expect("make assets");
        if computers.len() > 1 {
            for name in computers {
                let host = root.join("hosts").join(name);
                std::fs::create_dir_all(&host).expect("make a folder for a computer");
                std::fs::write(host.join("doma.toml"), "").expect("write a computer's file");
            }
        }
        let profile = Profile::load(root, None).expect("a good profile");
        let here = computers[0].to_owned();
        let world = World {
            _folder: folder,
            profile,
            status: Status {
                computer: Some(here.clone()),
                computers: computers.iter().map(|c| c.to_string()).collect(),
                ..Status::default()
            },
            computers: computers
                .iter()
                .map(|name| Computer {
                    name: name.to_string(),
                    this: **name == *here,
                    laptop: *name == "thinkpad",
                    about: if *name == "thinkpad" {
                        "Laptop"
                    } else {
                        "Studio tower"
                    }
                    .into(),
                    seen: Some("2026-12-23T22:31:00+01:00".into()),
                    different: vec![
                        if *name == "thinkpad" {
                            "One display, at 125%"
                        } else {
                            "Two displays, 1 left of 2"
                        }
                        .into(),
                    ],
                })
                .collect(),
            here,
            asking: Vec::new(),
            access: Access::Allowed,
            secrets: Secrets::default(),
            git: GitState {
                pushed: Some(Pushed {
                    time: "2026-12-24T09:14:00+01:00".into(),
                    message: "Warmer evenings".into(),
                }),
                shared: Some("2026-12-02T18:00:00+01:00".into()),
                key: Some(GitKey {
                    public: PUBLIC_KEY.into(),
                    path: "~/.ssh/doma_ed25519".into(),
                    made_by_doma: true,
                    made: Some("2026-11-30T14:05:00+01:00".into()),
                }),
            },
            repositories: HashMap::new(),
            cleared: Vec::new(),
            calls: Vec::new(),
            held: HashSet::new(),
            refuse: HashMap::new(),
            gone: false,
            tell: Vec::new(),
        };
        Fake {
            world: Arc::new(Mutex::new(world)),
            moved: Arc::new(Notify::new()),
        }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("no test panicked with the world")
    }

    /// Lets every call of a method wait until [`Fake::release`].
    pub fn hold(&self, method: &'static str) {
        self.world().held.insert(method);
    }

    pub fn release(&self, method: &'static str) {
        self.world().held.remove(method);
        self.moved.notify_waiters();
    }

    /// The next call of a method fails with this sentence.
    pub fn refuse(&self, method: &'static str, text: &str) {
        self.fail(method, Fault::new(text));
    }

    pub fn fail(&self, method: &'static str, fault: Fault) {
        self.world()
            .refuse
            .entry(method)
            .or_default()
            .push_back(fault);
    }

    /// The program ends. Whoever is waiting gets an error, and so does everybody who asks from now on.
    pub fn vanish(&self) {
        self.world().gone = true;
        self.moved.notify_waiters();
        self.tell(News::Gone);
    }

    /// It isn't there, and wasn't before either, so nobody says so.
    pub fn world_is_gone(&self) {
        self.world().gone = true;
    }

    pub fn come_back(&self) {
        self.world().gone = false;
        self.tell(News::Back);
    }

    /// It is there again, and nobody has said so.
    pub fn world_is_back(&self) {
        self.world().gone = false;
    }

    pub fn tell(&self, news: News) {
        let listeners = self.world().tell.clone();
        for listener in listeners {
            listener.send(news.clone());
        }
    }

    /// Somebody visits an earlier version.
    pub fn visit(&self, message: &str) {
        self.world().status.visiting = Some(Version {
            id: "abc".into(),
            message: message.into(),
            computer: "desktop".into(),
            time: "2026-12-21T18:40:00+01:00".into(),
            current: false,
            reach: doma_bus::types::Reach::RightAway,
            local: false,
        });
        self.tell(News::Status);
    }

    /// What was sent to a method, in order.
    pub fn sent(&self, method: &str) -> Vec<String> {
        let world = self.world();
        let calls = world.calls.iter().filter(|(name, _)| *name == method);
        calls.map(|(_, with)| with.clone()).collect()
    }

    /// The text of a file in the profile.
    pub fn file(&self, path: &str) -> String {
        let root = self.world().profile.root().to_owned();
        std::fs::read_to_string(root.join(path)).unwrap_or_default()
    }

    fn call<T: Send + 'static>(
        &self,
        method: &'static str,
        with: impl Into<String>,
        run: impl FnOnce(&mut World) -> Result<T, Fault> + Send + 'static,
    ) -> Answer<T> {
        self.world().calls.push((method, with.into()));
        let fake = self.clone();
        Box::pin(async move {
            loop {
                let moved = fake.moved.notified();
                {
                    let mut world = fake.world();
                    if world.gone {
                        return Err(Fault::gone());
                    }
                    if !world.held.contains(method) {
                        let refused = world.refuse.get_mut(method).and_then(VecDeque::pop_front);
                        return match refused {
                            Some(fault) => Err(fault),
                            None => run(&mut world),
                        };
                    }
                }
                moved.await;
            }
        })
    }
}

fn said(problem: impl std::fmt::Display) -> Fault {
    Fault::new(problem.to_string())
}

impl Service for Fake {
    fn setup(&self) -> Answer<Setup> {
        self.call("setup", "", |world| {
            // With a single computer, everything is in `doma.toml`, and the profile doesn't know its name.
            let known = world.profile.computers().contains(&world.here);
            let here = known.then_some(world.here.as_str());
            world.profile.setup(here).map_err(said)
        })
    }

    fn status(&self) -> Answer<Status> {
        self.call("status", "", |world| Ok(world.status.clone()))
    }

    fn own(&self) -> Answer<Vec<String>> {
        self.call("own", "", |world| Ok(own(world)))
    }

    fn apply(&self, changes: Vec<Change>) -> Answer<Applied> {
        let with = serde_json::to_string(&changes).unwrap_or_default();
        let fake = self.clone();
        self.call("apply", with, move |world| {
            let mut next = world.profile.clone();
            let mut applied = Applied {
                changed: false,
                activation: Activation::Immediate,
                files: Vec::new(),
            };
            // Read before anything moves: a photo for one computer becomes the one for all.
            let photos: Vec<_> = changes.iter().map(photo_of).collect();
            let mut own = in_own_file(world);
            for (change, bytes) in changes.iter().zip(photos) {
                let change = for_this_computer(change, &mut own, &world.here);
                if photo(&change, bytes, next.root()) {
                    applied.changed = true;
                    continue;
                }
                let change = copied(&change, next.root());
                let edited = next.apply(&change).map_err(said)?;
                applied.changed |= edited.changed;
                applied.activation = applied.activation.max(edited.activation);
                applied.files.extend(edited.files);
                match &change {
                    Change::RenameComputer { from, to } => rename(world, from, to),
                    Change::RemoveComputer { computer } => {
                        world.computers.retain(|c| c.name != *computer);
                        world.status.computers.retain(|c| c != computer);
                    }
                    _ => {}
                }
            }
            next.save().map_err(said)?;
            world.profile = next;
            let listeners = world.tell.clone();
            drop(fake);
            for listener in listeners {
                listener.send(News::Changed);
            }
            Ok(applied)
        })
    }

    fn build(&self) -> Answer<()> {
        self.call("build", "", |_| Ok(()))
    }

    fn keep_version(&self) -> Answer<()> {
        self.call("keep_version", "", |world| {
            world.status.visiting = None;
            Ok(())
        })
    }

    fn computers(&self) -> Answer<Vec<Computer>> {
        self.call("computers", "", |world| Ok(world.computers.clone()))
    }

    fn asking(&self) -> Answer<Vec<Asking>> {
        self.call("asking", "", |world| Ok(world.asking.clone()))
    }

    fn allow(&self, computer: String, code: String) -> Answer<()> {
        self.call("allow", format!("{computer} {code}"), move |world| {
            world.asking.retain(|a| a.computer != computer);
            Ok(())
        })
    }

    fn decline(&self, computer: String, code: String) -> Answer<()> {
        self.call("decline", format!("{computer} {code}"), move |world| {
            world.asking.retain(|a| a.computer != computer);
            Ok(())
        })
    }

    fn access(&self) -> Answer<Access> {
        self.call("access", "", |world| Ok(world.access.clone()))
    }

    fn secrets(&self) -> Answer<Secrets> {
        self.call("secrets", "", |world| Ok(world.secrets.clone()))
    }

    fn secrets_replaced(&self, computer: String) -> Answer<()> {
        self.call("secrets_replaced", computer.clone(), move |world| {
            world.secrets.exposed.retain(|one| one.computer != computer);
            Ok(())
        })
    }

    fn set_recovery_key(&self, words: Zeroizing<String>) -> Answer<()> {
        self.call("set_recovery_key", words.as_str(), |world| {
            world.access = Access::Allowed;
            Ok(())
        })
    }

    fn recover(&self, words: Zeroizing<String>) -> Answer<()> {
        self.call("recover", words.as_str(), |world| {
            world.access = Access::Allowed;
            Ok(())
        })
    }

    fn git(&self) -> Answer<GitState> {
        self.call("git", "", |world| Ok(world.git.clone()))
    }

    fn check_repository(&self, address: String) -> Answer<Repository> {
        self.call("check_repository", address.clone(), move |world| {
            Ok(world
                .repositories
                .get(&address)
                .cloned()
                .unwrap_or(Repository {
                    reachable: true,
                    open_to_strangers: false,
                    unsure: false,
                    error: None,
                }))
        })
    }

    fn choose_git_key(&self, path: String) -> Answer<()> {
        self.call("choose_git_key", path.clone(), move |world| {
            if let Some(key) = &mut world.git.key {
                key.made_by_doma = path.is_empty();
                key.path = path;
            }
            Ok(())
        })
    }

    fn git_key(&self) -> Answer<String> {
        self.call("git_key", "", |world| {
            let made = || GitKey {
                public: PUBLIC_KEY.into(),
                path: "~/.ssh/doma_ed25519".into(),
                made_by_doma: true,
                made: Some(NOW.into()),
            };
            Ok(world.git.key.get_or_insert_with(made).public.clone())
        })
    }

    fn cleared(&self) -> Answer<Vec<Cleared>> {
        self.call("cleared", "", |world| Ok(world.cleared.clone()))
    }

    fn open(&self, app: String, files: Vec<String>) -> Answer<()> {
        self.call("open", format!("{app} {}", files.join(" ")), |_| Ok(()))
    }

    fn hear(&self, event: String, sound: String) -> Answer<()> {
        self.call("hear", format!("{event} {sound}"), |_| Ok(()))
    }

    fn preview_screen_saver(&self) -> Answer<()> {
        self.call("preview_screen_saver", "", |_| Ok(()))
    }

    fn lock(&self) -> Answer<()> {
        self.call("lock", "", |_| Ok(()))
    }

    fn watch(&self, tell: Sender<News>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.world().tell.push(tell);
        Box::pin(std::future::pending())
    }
}

/// The settings in which this computer differs, as the profile service names them.
fn own(world: &World) -> Vec<String> {
    let mut own = in_own_file(world);
    let photo = doma_profile::photo_place(Some(&world.here));
    let is_own = world.profile.root().join(photo).is_file();
    own.extend(is_own.then(|| doma_profile::PICTURE_KEY.to_owned()));
    let left_out = world.profile.left_out(&world.here);
    own.extend(left_out.iter().map(|keys| format!("shortcut.{keys}")));
    own
}

fn in_own_file(world: &World) -> Vec<String> {
    let file = world
        .profile
        .root()
        .join(format!("hosts/{}/doma.toml", world.here));
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let table: toml::Table = text.parse().unwrap_or_default();
    let mut own = Vec::new();
    for (section, value) in table {
        match value {
            toml::Value::Table(settings) => {
                own.extend(settings.keys().map(|key| format!("{section}.{key}")))
            }
            toml::Value::Array(items) => own.extend(items.iter().filter_map(|item| {
                let keys = item.get("keys")?.as_str()?;
                Some(format!("{section}.{keys}"))
            })),
            _ => {}
        }
    }
    own
}

/// The rule of the profile service: what this computer has for itself is changed there, also by a change for all.
fn for_this_computer(change: &Change, own: &mut Vec<String>, here: &str) -> Change {
    let mut change = change.clone();
    let (key, computers, removes) = match &mut change {
        Change::Set { key, computers, .. } => (key.clone(), computers, false),
        Change::Unset { key, computers } => (key.clone(), computers, true),
        Change::SetShortcut {
            shortcut,
            computers,
        } => (format!("shortcut.{}", shortcut.keys), computers, false),
        Change::RemoveShortcut { keys, computers } => (format!("shortcut.{keys}"), computers, true),
        _ => return change,
    };
    if own.contains(&key) && *computers == Computers::All {
        *computers = Computers::Only(vec![here.to_owned()]);
    }
    if removes {
        own.retain(|own| *own != key);
    }
    change
}

fn photo_of(change: &Change) -> Option<Vec<u8>> {
    let Change::Set { key, value, .. } = change else {
        return None;
    };
    let file = value.as_str().filter(|file| file.starts_with('/'))?;
    let bytes = || std::fs::read(file).expect("a photo");
    (key == doma_profile::PICTURE_KEY).then(bytes)
}

/// A photo of the owner is a file, and any other change of the picture takes it away. Returns whether that was all.
fn photo(change: &Change, photo: Option<Vec<u8>>, root: &std::path::Path) -> bool {
    let computers = match change {
        Change::Set { key, computers, .. } | Change::Unset { key, computers }
            if key == doma_profile::PICTURE_KEY =>
        {
            computers
        }
        _ => return false,
    };
    let place = |name| root.join(doma_profile::photo_place(name));
    let places = match computers {
        Computers::All => vec![place(None)],
        Computers::Only(names) => names.iter().map(|name| place(Some(name))).collect(),
    };
    for place in places {
        match &photo {
            Some(bytes) => {
                assert_eq!(doma_profile::check_photo(bytes), Ok(()));
                std::fs::create_dir_all(place.parent().unwrap()).unwrap();
                std::fs::write(place, bytes).unwrap();
            }
            None => drop(std::fs::remove_file(place)),
        }
    }
    photo.is_some()
}

/// A picture or a sound from elsewhere is copied into the profile first.
fn copied(change: &Change, root: &std::path::Path) -> Change {
    let mut change = change.clone();
    if let Change::Set { key, value, .. } = &mut change
        && (key == "appearance.wallpaper" || key.starts_with("sounds."))
    {
        let place = if value.is_string() { "" } else { "/file" };
        if let Some(value) = value.pointer_mut(place)
            && let Some(file) = value.as_str().filter(|file| file.starts_with('/'))
        {
            let name = file.rsplit('/').next().unwrap_or_default().to_owned();
            let _ = std::fs::copy(file, root.join("assets").join(&name));
            *value = format!("assets/{name}").into();
        }
    }
    change
}

fn rename(world: &mut World, from: &str, to: &str) {
    for computer in &mut world.computers {
        if computer.name == from {
            computer.name = to.into();
        }
    }
    for name in &mut world.status.computers {
        if name == from {
            *name = to.into();
        }
    }
    if world.here == from {
        world.here = to.into();
        world.status.computer = Some(to.into());
    }
}

struct Flag(AtomicBool);

impl Wake for Flag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Control Panel without a window. Whatever is asked for runs when [`Bench::settle`] is called, on the thread of the test and
/// without a clock, so a test is never early or late.
pub struct Bench {
    pub frame: Frame,
    pub fake: Fake,
    queue: Arc<Mutex<VecDeque<Msg>>>,
    work: Vec<(Arc<Flag>, Work)>,
    timers: Vec<(Duration, Msg)>,
    /// What was put on the clipboard, in order.
    pub copied: Vec<String>,
    /// The control that got the focus last.
    pub focused: Option<String>,
    /// The row that a list was scrolled to last.
    pub revealed: Option<usize>,
}

impl Bench {
    /// Control Panel with only these pages. Nothing has been answered yet.
    pub fn new(fake: Fake, pages: Vec<Box<dyn AnyPage>>) -> Bench {
        Bench::start(fake, pages, None, &[])
    }

    pub fn start(
        fake: Fake,
        pages: Vec<Box<dyn AnyPage>>,
        saved: Option<&serde_json::Value>,
        args: &[&str],
    ) -> Bench {
        let mut bench = Bench {
            frame: Frame::new(Arc::new(fake.clone()), Clock::fixed(NOW), pages),
            fake,
            queue: Arc::default(),
            work: Vec::new(),
            timers: Vec::new(),
            copied: Vec::new(),
            focused: None,
            revealed: None,
        };
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let first = bench.frame.keys().next().expect("a page");
        bench.act(|frame, cx| {
            frame.start(saved, cx);
            frame.open(&args, cx);
            if frame.shown().next().is_none() {
                frame.show(first, cx);
            }
        });
        bench
    }

    /// The same page with a page alone, and everything answered.
    pub fn of(page: impl Page) -> Bench {
        let mut bench = Bench::new(Fake::new(), vec![Box::new(page)]);
        bench.settle();
        bench
    }

    pub fn act(&mut self, run: impl FnOnce(&mut Frame, &mut Cx<Msg>)) {
        let queue = self.queue.clone();
        let mut cx = Cx::new(Sender::new(move |message| {
            queue.lock().expect("the queue").push_back(message)
        }));
        run(&mut self.frame, &mut cx);
        for wish in cx.into_wishes() {
            match wish {
                Wish::Ask(work) => {
                    let queue = self.queue.clone();
                    self.add(Box::pin(async move {
                        let message = work.await;
                        queue.lock().expect("the queue").push_back(message);
                    }));
                }
                Wish::Watch(work) => self.add(work),
                Wish::Block(work) => {
                    let queue = self.queue.clone();
                    self.add(Box::pin(async move {
                        let message = work();
                        queue.lock().expect("the queue").push_back(message);
                    }));
                }
                Wish::After(wait, message) => self.timers.push((wait, message)),
                Wish::Copy(text) => self.copied.push(text),
                Wish::Focus { id, .. } => self.focused = Some(id),
                Wish::Reveal { row, .. } => self.revealed = Some(row),
                Wish::Menu { .. } => {}
                Wish::Apply(..) | Wish::Open { .. } | Wish::Report(_) => {
                    unreachable!("the frame does these itself")
                }
            }
        }
    }

    fn add(&mut self, work: Work) {
        self.work
            .push((Arc::new(Flag(AtomicBool::new(true))), work));
    }

    /// Does something on a page, as a click would.
    pub fn on<P: Page>(&mut self, run: impl FnOnce(&mut P, &crate::desk::Desk, &mut Cx<P::Msg>)) {
        self.act(|frame, cx| frame.on(cx, run));
    }

    pub fn page<P: Page>(&self) -> &P {
        self.frame.page().expect("the page is on the bench")
    }

    /// Runs until nothing moves any more. What a fake holds back stays where it is.
    pub fn settle(&mut self) {
        loop {
            let message = self.queue.lock().expect("the queue").pop_front();
            if let Some(message) = message {
                self.act(|frame, cx| frame.message(message, cx));
                continue;
            }
            let mut moved = false;
            let mut still = Vec::new();
            for (flag, mut work) in std::mem::take(&mut self.work) {
                if flag.0.swap(false, Ordering::SeqCst) {
                    moved = true;
                    let waker = Waker::from(flag.clone());
                    if let Poll::Ready(()) = work.as_mut().poll(&mut Context::from_waker(&waker)) {
                        continue;
                    }
                }
                still.push((flag, work));
            }
            self.work = still;
            if !moved && self.queue.lock().expect("the queue").is_empty() {
                return;
            }
        }
    }

    /// How much is still going on, watches included.
    pub fn running(&self) -> usize {
        self.work.len()
    }

    /// Lets the time of every timer pass that was set until now. Returns how long they were.
    pub fn pass(&mut self) -> Vec<Duration> {
        let timers = std::mem::take(&mut self.timers);
        let waits = timers.iter().map(|(wait, _)| *wait).collect();
        for (_, message) in timers {
            self.act(|frame, cx| frame.message(message, cx));
        }
        self.settle();
        waits
    }
}
