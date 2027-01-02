//! Looks at the files when one of them changes, keeps Doma's list right, and has the window ask.

use super::{Look, Question, State};
use crate::apps::{self, Places};
use crate::openers;
use crate::process::Environment;
use doma_bus::handler::{LISTS, List};
use doma_profile::{Change, Computers};
use rustix::fs::inotify::{self, ReadFlags, WatchFlags};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::io::unix::AsyncFd;
use tokio::process::Command;
use tokio::sync::watch;
use zbus::Connection;

/// An installation writes several files. It is over when nothing has changed for so long.
const CALM: Duration = Duration::from_secs(1);
/// So often is waited for that, and then it is time all the same.
const ROUNDS: u32 = 5;
/// The profile service may be busy.
const PATIENCE: Duration = Duration::from_secs(25);
/// What is in there never changes.
const STORE: &str = "/nix/store";

/// What the session knows.
#[derive(Debug, Clone)]
pub struct Wishes {
    pub places: Places,
    /// `[open-with]` of the profile.
    pub open_with: BTreeMap<String, String>,
    /// `software.apps`
    pub apps: Vec<String>,
    /// `security.default-apps`. Off, Doma's list has only what the profile says, and other lists count after it.
    pub asks: bool,
    /// For the window.
    pub environment: Environment,
}

type Window = Pin<Box<dyn Future<Output = Answer> + Send>>;

/// Runs as long as the session. `tell` shows a notification with a title and a text.
pub async fn follow(
    mut wishes: watch::Receiver<Option<Wishes>>,
    mut locked: watch::Receiver<bool>,
    file: PathBuf,
    bus: Option<Connection>,
    tell: impl Fn(String, String) + Send + Sync,
) {
    let mut state = read_state(&file);
    let mut open: Option<(Question, Window)> = None;
    // What was written the last time, and how often somebody else has changed that right away.
    let (mut last, mut fights) = (None, 0u32);
    let mut news_of_profile = true;
    let mut now = None;
    loop {
        // Until the profile service says something new, what somebody has said yes to counts here.
        if std::mem::take(&mut news_of_profile) {
            now.clone_from(&wishes.borrow_and_update());
        }
        let Some(own) = &mut now else {
            // There is no profile yet.
            match wishes.changed().await {
                Ok(()) => news_of_profile = true,
                Err(_) => return,
            }
            continue;
        };
        // Before the look, so that nothing is missed.
        let watch = Watch::new(&own.places)
            .inspect_err(|e| tracing::warn!("nobody hears when an app wants to open files: {e}"))
            .ok();
        let (given, before, place, known) = (own.clone(), state.clone(), file.clone(), last.take());
        let round = move || round(&given, before, &place, known);
        let Ok(round) = tokio::task::spawn_blocking(round).await else {
            tracing::error!("who opens what stays as it is, because looking at it has failed");
            return;
        };
        state = round.state;
        last = Some(round.list);
        fights = if round.was_changed { fights + 1 } else { 0 };
        // Somebody may have removed the app meanwhile, or chosen it in Control Panel.
        let still = |app: &str| round.questions.iter().any(|question| question.app == app);
        if !open.as_ref().is_some_and(|(asked, _)| still(&asked.app)) {
            open = None;
        }
        if open.is_none()
            && !*locked.borrow_and_update()
            && let Some(question) = round.questions.first()
        {
            let window = ask(question.clone(), own.clone());
            open = Some((question.clone(), Box::pin(window)));
        }
        let is_locked_out = open.is_none() && !round.questions.is_empty();
        let answer = async {
            match &mut open {
                Some((_, window)) => window.await,
                None => std::future::pending().await,
            }
        };
        let news = async {
            match &watch {
                Some(watch) => watch.news().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            answer = answer => {
                let Some((question, _)) = open.take() else { continue };
                let kinds = answer.kinds(&question);
                if !kinds.is_empty() {
                    match apply(bus.as_ref(), &kinds, &question.app).await {
                        Ok(()) => {
                            let app = || question.app.clone();
                            own.open_with.extend(kinds.into_iter().map(|kind| (kind, app())));
                        }
                        Err(why) => tell("What opens your files and links stays as it is".into(), why),
                    }
                }
                // After the profile has it. If the computer stops in between, nobody is asked about the same once more.
                state.answered(&question, &round.look, answer.quiet);
                write_state(&file, &state);
            }
            () = news => {
                // Longer each time if another program doesn't give in.
                tokio::time::sleep(CALM * (1 << fights.min(6))).await;
                for _ in 1..ROUNDS {
                    if !watch.as_ref().is_some_and(Watch::drain) {
                        break;
                    }
                    tokio::time::sleep(CALM).await;
                }
            }
            changed = wishes.changed() => match changed {
                Ok(()) => news_of_profile = true,
                Err(_) => return,
            },
            changed = locked.changed(), if is_locked_out => if changed.is_err() {
                return;
            },
        }
    }
}

struct Round {
    state: State,
    look: Look,
    questions: Vec<Question>,
    /// What Doma's list says now.
    list: List,
    /// Somebody else has written it since the last look.
    was_changed: bool,
}

/// One look, and everything that comes of it without a question. A file that can't be written is no reason to stop.
fn round(wishes: &Wishes, mut state: State, file: &Path, last: Option<List>) -> Round {
    let look = look(wishes);
    let was_changed = last.as_ref().is_some_and(|last| *last != look.lists[0]);
    let before = state.clone();
    let (mut questions, mut list) = (Vec::new(), List::default());
    if !wishes.asks {
        // Once it is on again, everything is right as it is then.
        state = State::default();
        let chosen = wishes.open_with.iter();
        let chosen = chosen.map(|(kind, app)| (kind.clone(), vec![app.clone()]));
        list.chosen = chosen.collect();
        if let Err(e) = std::fs::remove_file(file)
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!("{} stays: {e}", file.display());
        }
    } else if look.apps.is_empty() {
        // No computer is without any. Whatever that is, it will be over.
        tracing::warn!("no app can be found, so who opens what stays as it is");
        return Round {
            state,
            questions,
            list: look.lists[0].clone(),
            look,
            was_changed: false,
        };
    } else {
        questions = state.look(&look);
        list = state.list(&look);
        if state != before {
            write_state(file, &state);
        }
    }
    if let Some(folder) = wishes.places.settings.first()
        && let Err(e) = openers::write(folder, &list)
    {
        tracing::warn!("other programs don't hear which apps open files: {e}");
    }
    Round {
        state,
        look,
        questions,
        list,
        was_changed,
    }
}

fn look(wishes: &Wishes) -> Look {
    let mut others = wishes.places.clone();
    let own = others.settings.first().cloned().unwrap_or_default();
    // The same folder can be in there twice.
    others.settings.retain(|folder| *folder != own);
    let read = |name: &str| {
        let text = std::fs::read_to_string(own.join(name));
        text.map(|text| List::read(&text)).unwrap_or_default()
    };
    // Before its words: if somebody writes it in between, the next look is about that.
    let stamp = std::fs::metadata(own.join(LISTS[1]));
    let stamp =
        stamp.map(|about| format!("{} {} {}", about.ino(), about.mtime(), about.mtime_nsec()));
    let mut lists: Vec<List> = LISTS.map(read).into();
    lists.extend(apps::lists(&others));
    let id_of = |app: &String| (app.clone(), apps::id_of(app, &wishes.places));
    Look {
        apps: apps::installed(&wishes.places),
        profile: wishes.open_with.clone(),
        lists,
        stamp: stamp.unwrap_or_default(),
        setup: wishes.apps.iter().map(id_of).collect(),
    }
}

fn read_state(file: &Path) -> State {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!("{} can't be read: {e}", file.display());
            }
            return State::default();
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|e| {
        tracing::warn!(
            "{} is damaged, so what opens files now is right: {e}",
            file.display()
        );
        State::default()
    })
}

fn write_state(file: &Path, state: &State) {
    let write = || openers::replace(file, &serde_json::to_vec(state)?);
    if let Err(e) = write() {
        tracing::warn!(
            "{} can't be written, so Doma may ask again: {e}",
            file.display()
        );
    }
}

/// All in one change, as with **Open with** in Explorer.
async fn apply(bus: Option<&Connection>, kinds: &[String], app: &str) -> Result<(), String> {
    let changes = kinds.iter().map(|kind| Change::Set {
        key: format!("open-with.{kind}"),
        value: app.into(),
        computers: Computers::All,
    });
    let changes = serde_json::to_string(&changes.collect::<Vec<_>>());
    let changes = changes.map_err(|e| e.to_string())?;
    let apply = async {
        let bus = bus.ok_or_else(|| zbus::Error::Failure("there is no message bus".into()))?;
        let profile = doma_bus::ProfileProxy::new(bus).await?;
        profile.apply(&changes).await
    };
    match tokio::time::timeout(PATIENCE, apply).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(zbus::Error::MethodError(_, Some(why), _))) => Err(why),
        Ok(Err(e)) => Err(format!("Your profile can't be changed: {e}")),
        Err(_) => Err("The profile service doesn't answer.".into()),
    }
}

/// What the window says. Without a word of it, it is a no.
#[derive(Debug, Default, PartialEq)]
struct Answer {
    /// By their places in the question.
    ticked: BTreeSet<usize>,
    quiet: bool,
}

impl Answer {
    fn read(line: &[u8]) -> Answer {
        let said: Value = serde_json::from_slice(line).unwrap_or_default();
        let ticked = said["kinds"].as_array().filter(|_| said["answer"] == "use");
        let numbers = ticked.into_iter().flatten().filter_map(Value::as_u64);
        Answer {
            ticked: numbers.filter_map(|at| at.try_into().ok()).collect(),
            quiet: said["quiet"] == true,
        }
    }

    fn kinds(&self, question: &Question) -> Vec<String> {
        let kinds = self.ticked.iter().filter_map(|at| question.kinds.get(*at));
        kinds.map(|(kind, _)| kind.clone()).collect()
    }
}

/// What `apps/question/src/kinds/opens.rs` reads.
fn words(question: &Question) -> Value {
    let kinds = question
        .kinds
        .iter()
        .map(|(kind, now)| json!({ "kind": doma_profile::files_called(kind), "now": now }));
    json!({
        "app": question.name,
        "icon": question.icon,
        "kinds": kinds.collect::<Vec<_>>(),
        "more": question.more,
    })
}

/// Opens the window and waits for what it says. It goes if nobody waits any more.
async fn ask(question: Question, wishes: Wishes) -> Answer {
    let asked = async {
        let build = wishes.places.build.as_deref();
        let build = build.ok_or_else(|| io::Error::other("there is no build"))?;
        let mut window = Command::new(build.join("bin/doma-question"))
            .arg("opens")
            .env_clear()
            .envs(&wishes.environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(mut input) = window.stdin.take() {
            let words = words(&question).to_string();
            input.write_all(words.as_bytes()).await?;
        }
        window.wait_with_output().await
    };
    match asked.await {
        Ok(said) => Answer::read(&said.stdout),
        Err(e) => {
            let app = &question.app;
            tracing::warn!("nobody could be asked what {app:?} may open: {e}");
            Answer::default()
        }
    }
}

/// Hears of every change to an app and to the lists, and of nothing else.
struct Watch {
    changes: AsyncFd<OwnedFd>,
    /// What counts in each folder. `None`: every app.
    names: HashMap<i32, Option<BTreeSet<OsString>>>,
}

impl Watch {
    fn new(places: &Places) -> io::Result<Watch> {
        let flags = inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC;
        let changes = inotify::init(flags)?;
        // SAFETY: the descriptor belongs to the `AsyncFd` from here on, which is the only one to close it.
        let changes = unsafe { AsyncFd::register(changes)? };
        let mut watch = Watch {
            changes,
            names: HashMap::new(),
        };
        if let Some(own) = places.settings.first() {
            for list in LISTS {
                watch.follow(&own.join(list));
            }
        }
        for data in &places.data {
            if let Some(folder) = watch.follow(&data.join("applications")) {
                watch.all_in(&folder, 0);
            }
        }
        Ok(watch)
    }

    fn add(&mut self, folder: &Path, name: Option<OsString>) {
        if folder.starts_with(STORE) {
            return;
        }
        let flags = WatchFlags::CREATE
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::DELETE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE
            | WatchFlags::MOVE_SELF;
        // A folder that nobody may read has no news.
        let Ok(number) = inotify::add_watch(&self.changes, folder, flags) else {
            return;
        };
        let names = self.names.entry(number);
        let names = names.or_insert_with(|| Some(BTreeSet::new()));
        match (name, &mut *names) {
            (Some(name), Some(all)) => drop(all.insert(name)),
            (Some(_), None) => {}
            (None, _) => *names = None,
        }
    }

    /// Goes to a file or folder, and hears of every link on the way and of what is missing. Returns where it really is, if that is a
    /// folder.
    fn follow(&mut self, path: &Path) -> Option<PathBuf> {
        let parts = |path: &Path| -> Vec<OsString> {
            let parts = path.components();
            let parts = parts.filter(|part| !matches!(part, Component::RootDir));
            parts.map(|part| part.as_os_str().to_owned()).collect()
        };
        let mut rest: VecDeque<OsString> = parts(path).into();
        let (mut at, mut links) = (PathBuf::from("/"), 0);
        while let Some(name) = rest.pop_front() {
            if name == ".." {
                at.pop();
                continue;
            }
            let next = at.join(&name);
            match next.symlink_metadata() {
                Ok(about) if about.is_dir() => at = next,
                Ok(about) if about.is_symlink() => {
                    self.add(&at, Some(name));
                    links += 1;
                    // As many as the kernel follows.
                    let to = next.read_link().ok().filter(|_| links <= 40)?;
                    if to.is_absolute() {
                        at = PathBuf::from("/");
                    }
                    for part in parts(&to).into_iter().rev() {
                        rest.push_front(part);
                    }
                }
                _ => {
                    self.add(&at, Some(name));
                    return None;
                }
            }
        }
        Some(at)
    }

    /// As deep as [`apps`] looks for them.
    fn all_in(&mut self, folder: &Path, depth: u32) {
        if folder.starts_with(STORE) {
            return;
        }
        self.add(folder, None);
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_folder && depth < 4 {
                self.all_in(&entry.path(), depth + 1);
            }
        }
    }

    /// Waits until something has changed that counts.
    async fn news(&self) {
        while let Ok(mut ready) = self.changes.readable().await {
            if self.drain() {
                return;
            }
            ready.clear_ready();
        }
        std::future::pending().await
    }

    /// Takes everything that has come, and says whether any of it counts.
    fn drain(&self) -> bool {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut news = inotify::Reader::new(&self.changes, &mut buffer);
        let mut counts = false;
        while let Ok(event) = news.next() {
            let name = event
                .file_name()
                .map(|name| OsStr::from_bytes(name.to_bytes()));
            counts |= match (name, self.names.get(&event.wd())) {
                (Some(name), Some(Some(names))) => names.contains(name),
                (Some(name), Some(None)) => {
                    let is_app = name.as_bytes().ends_with(b".desktop");
                    is_app || event.events().contains(ReadFlags::ISDIR)
                }
                // The folder itself has gone, or there was too much to say.
                _ => true,
            };
        }
        counts
    }
}

#[cfg(test)]
mod tests;
