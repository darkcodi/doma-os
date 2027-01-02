//! Runs of apps, first starts, and changes. The questions are in `line.rs`.

use crate::caller::{self, Process, ROOM};
use crate::line::Open;
use crate::places::Places;
use crate::runs::{self, Run, Runs, new_id, now};
use crate::store::{Store, is_app};
use crate::{balloon, before, bus};
use doma_bus::{AskProxy, Error, PERMISSIONS, ProfileProxy};
use doma_permissions::{
    App, Change, Everywhere, FileRule, FirstStart, Kind, Level, May, Patience, Request, Source,
    Start, Started, Verdict, written,
};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use zbus::names::{OwnedUniqueName, UniqueName};

/// How long things take. Tests have less patience.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// After this, a question is a no that nobody remembers.
    pub question: Duration,
    /// So long after its start, an app without a window counts as seen.
    pub young: Duration,
    /// So long after the last app has ended, this service ends itself.
    pub linger: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            question: Duration::from_secs(5 * 60),
            young: Duration::from_secs(60),
            linger: Duration::from_secs(10),
        }
    }
}

/// What comes of the window of a first start: whether the app starts. Everybody who waits for it hears it.
type First = Arc<watch::Sender<Option<Result<bool, String>>>>;

pub(crate) struct State {
    pub store: Store,
    pub runs: Runs,
    pub line: Vec<Open>,
    pub patience: Patience,
    firsts: HashMap<String, First>,
    /// Calls that are being answered.
    calls: usize,
}

pub struct Service {
    pub places: Places,
    pub pace: Pace,
    pub bus: zbus::Connection,
    /// Which bus this is. Names of rooms are only good on one.
    bus_id: String,
    state: Mutex<State>,
    /// Rings when the line may have something to do.
    pub(crate) matter: Notify,
    /// Goes up with everything that happens, for [`Service::over`].
    activity: watch::Sender<u64>,
    has_begun: watch::Sender<bool>,
}

/// For whom a program asks.
#[derive(Debug, Clone)]
pub struct Whose {
    pub app: String,
    pub(crate) process: Arc<Process>,
    /// `None`: the portal asks, and names the app.
    pub run: Option<String>,
}

/// As long as this is there, the service stays.
pub struct Busy(Arc<Service>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.state().calls -= 1;
        self.0.activity.send_modify(|count| *count += 1);
    }
}

impl Service {
    /// Reads the answers. Nothing is written yet, and nobody can ask.
    pub async fn new(places: Places, pace: Pace, bus: zbus::Connection) -> zbus::Result<Arc<Self>> {
        let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
        let bus_id = dbus.get_id().await?.to_string();
        let mut runs = runs::load(&places, &bus_id);
        for (id, mut run) in std::mem::take(&mut runs) {
            if let Ok(sender) = UniqueName::try_from(run.sender.clone())
                && let Some((name, room)) = caller::program(&bus, &places, &sender).await
                && name == ROOM
                && run.pid == Some(room.pid)
            {
                run.process = Some(room);
                runs.insert(id, run);
            }
        }
        let mut store = Store::load(&places);
        // What was allowed until an app is closed is over, also if nobody was there to see it close.
        for mut app in store.apps() {
            if !runs.values().any(|run| run.app == app.app) && app.close() {
                store.put(app);
            }
        }
        Ok(Arc::new(Service {
            places,
            pace,
            bus,
            bus_id,
            state: Mutex::new(State {
                store,
                runs,
                line: Vec::new(),
                patience: Patience::default(),
                firsts: HashMap::new(),
                calls: 0,
            }),
            matter: Notify::new(),
            activity: watch::Sender::new(0),
            has_begun: watch::Sender::new(false),
        }))
    }

    /// Now this is the one service, and may write.
    pub fn begin(self: &Arc<Self>) {
        let mut state = self.state();
        state.store.arrive();
        state.store.write();
        for (id, run) in &state.runs {
            if let Ok(sender) = OwnedUniqueName::try_from(run.sender.clone())
                && let Some(room) = &run.process
            {
                self.watch_run(id.clone(), sender, Arc::clone(room));
            }
        }
        drop(state);
        self.has_begun.send_replace(true);
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For each call. Nobody hears anything before [`Service::begin`].
    pub async fn busy(self: &Arc<Self>) -> Busy {
        let _ = self.has_begun.subscribe().wait_for(|begun| *begun).await;
        self.state().calls += 1;
        self.activity.send_modify(|count| *count += 1);
        Busy(Arc::clone(self))
    }

    /// Returns once nobody needs this service any more.
    pub async fn over(&self) {
        let mut activity = self.activity.subscribe();
        loop {
            activity.borrow_and_update();
            let is_idle = {
                let state = self.state();
                state.calls == 0 && state.runs.is_empty()
            };
            if !is_idle {
                let _ = activity.changed().await;
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(self.pace.linger) => return,
                _ = activity.changed() => {}
            }
        }
    }

    /// The last thing it does. **Last used** may not be on the disk yet.
    pub fn end(&self) {
        self.state().store.write();
    }

    /// The profile has answers that this computer doesn't have yet: from **Get changes**, an edit by hand or **Undo**.
    pub fn arrived(&self) {
        let mut state = self.state();
        for app in state.store.arrive() {
            self.tell_here(&app);
            let is_decided = state.store.app(&app).decided;
            if let Some(first) = state.firsts.get(&app).filter(|_| is_decided) {
                first.send_replace(Some(Ok(true)));
            }
            state.patience.forgive(&app);
            self.settle(
                &mut state,
                Some(&app).filter(|app| !app.is_empty()).map(|app| &**app),
            );
        }
    }

    /// Tells everybody that this app has other answers now, and the profile service, too, which takes the lasting ones. Nobody waits for
    /// that one. If it is gone, it compares both when it starts, see [`doma_permissions::files`].
    pub(crate) fn tell(&self, app: &str) {
        self.tell_here(app);
        let bus = self.bus.clone();
        tokio::spawn(async move {
            let told = async { ProfileProxy::new(&bus).await?.answers_changed().await };
            if let Err(error) = told.await {
                tracing::warn!("The profile gets the new answers later: {error}");
            }
        });
    }

    /// Tells every window and room that this app has other answers now. Empty: what counts for all of them.
    fn tell_here(&self, app: &str) {
        let (bus, app) = (self.bus.clone(), app.to_owned());
        tokio::spawn(async move {
            let Ok(emitter) = zbus::object_server::SignalEmitter::new(&bus, PERMISSIONS.path)
            else {
                return;
            };
            if let Err(error) = bus::Interface::permissions_changed(&emitter, app).await {
                tracing::warn!("Nobody hears about new answers: {error}");
            }
        });
    }

    // ---- What there is ----

    pub fn apps(&self) -> Vec<App> {
        self.state().store.apps()
    }

    pub fn app(&self, app: &str) -> Result<App, Error> {
        checked(app)?;
        Ok(self.state().store.app(app))
    }

    pub fn everywhere(&self) -> Everywhere {
        self.state().store.everywhere().clone()
    }

    // ---- What the owner changes ----

    pub fn change(&self, app: &str, changes: &[Change]) -> Result<bool, Error> {
        checked(app)?;
        let changes = changes.iter().map(|change| self.in_short(change));
        let changes: Vec<Change> = changes.collect();
        let mut state = self.state();
        let before = state.store.app(app);
        let mut new = before.clone();
        new.apply(&changes).map_err(Error::Refused)?;
        new.date_noes(now());
        let runs = state.runs.values().any(|run| run.app == app);
        let restarts = runs && before.needs_restart(&new);
        let decided = new.decided;
        state.patience.forgive(app);
        if state.store.put(new) {
            state.store.write();
            self.tell(app);
        }
        // The owner has decided in another window, so the one of the first start isn't needed any more.
        if let Some(first) = state.firsts.get(app).filter(|_| decided) {
            first.send_replace(Some(Ok(true)));
        }
        self.settle(&mut state, Some(app));
        Ok(restarts)
    }

    pub fn set_everywhere(&self, everywhere: Everywhere) -> Result<(), Error> {
        let folders = everywhere.closed_folders.iter();
        let closed_folders = folders.map(|folder| self.path_in_short(folder)).collect();
        let everywhere = Everywhere {
            closed_folders,
            ..everywhere
        };
        let everywhere = everywhere.checked().map_err(Error::Refused)?;
        let mut state = self.state();
        if *state.store.everywhere() != everywhere {
            if everywhere.camera_off && !state.store.everywhere().camera_off {
                self.warn_of_cameras(&state);
            }
            state.store.put_everywhere(everywhere);
            state.store.write();
            self.tell("");
            self.settle(&mut state, None);
        }
        Ok(())
    }

    /// The owner turns the camera off for all apps. Those that take it from the portal lose it at once. One that was allowed to use it
    /// when its room was made has the device itself, and the owner has to know that.
    fn warn_of_cameras(&self, state: &State) {
        let with_camera = |run: &&Run| run.before.level(Kind::Camera) == Level::Yes;
        let apps = state.runs.values().filter(with_camera).map(|run| &run.app);
        let apps: std::collections::BTreeSet<&String> = apps.collect();
        for app in apps {
            let app = state.store.app(app);
            let (bus, name) = (self.bus.clone(), self.called(&state.store, &app));
            tokio::spawn(async move {
                balloon::still_has_the_camera(&bus, &app.app, &name).await;
            });
        }
    }

    /// `~/Pictures` for `/home/amber/Pictures`. What is no path stays as it is, and is refused by the rules.
    fn path_in_short(&self, path: &str) -> String {
        written(path.as_ref(), &self.places.home).unwrap_or_else(|| path.into())
    }

    fn file_in_short(&self, file: &FileRule) -> FileRule {
        FileRule {
            path: self.path_in_short(&file.path),
            ..file.clone()
        }
    }

    /// Where a path really leads. Apps come by that one, so a rule for a link would say nothing.
    fn real(&self, path: &str) -> String {
        let home = &self.places.home;
        let short = self.path_in_short(path);
        let on_disk = match short.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => short.clone().into(),
        };
        let real = on_disk.is_absolute().then(|| on_disk.canonicalize().ok());
        let (Some(Some(real)), Ok(real_home)) = (real, home.canonicalize()) else {
            return short;
        };
        // Home itself can be behind a link, too, and stays what it is.
        let real = match real.strip_prefix(&real_home) {
            Ok(rest) => home.join(rest),
            Err(_) => real,
        };
        written(&real, home).unwrap_or(short)
    }

    fn in_short(&self, change: &Change) -> Change {
        match change {
            Change::File { file } => Change::File {
                file: self.file_in_short(&FileRule {
                    path: self.real(&file.path),
                    ..file.clone()
                }),
            },
            Change::RemoveFile { path } => Change::RemoveFile {
                path: self.path_in_short(path),
            },
            other => other.clone(),
        }
    }

    pub(crate) fn request_in_short(&self, request: Request) -> Option<Request> {
        let request = match request {
            Request::File {
                path,
                is_folder,
                change,
            } => Request::File {
                path: self.path_in_short(&path),
                is_folder,
                change,
            },
            other => other,
        };
        request.tidy()
    }

    // ---- Runs ----

    /// An app is about to start in this room. Waits for the window of the first start, if it is one.
    pub async fn start(
        self: &Arc<Self>,
        sender: &UniqueName<'_>,
        room: Option<Arc<Process>>,
        start: Start,
    ) -> Result<Started, Error> {
        checked(&start.app)?;
        let ended = || Error::Failed("The room has ended.".into());
        let room = match room {
            Some(room) => room,
            None => Process::of(&self.bus, sender).await.ok_or_else(ended)?,
        };
        let mut gone = std::pin::pin!(gone(&self.bus, sender.to_owned()));
        let is_decided = {
            let mut state = self.state();
            let mut app = state.store.app(&start.app);
            for (known, new) in [(&mut app.name, &start.name), (&mut app.icon, &start.icon)] {
                if !new.is_empty() {
                    known.clone_from(new);
                }
            }
            if app.decided || app.everything {
                app.last_opened = Some(now());
            }
            let is_decided = app.decided || app.everything;
            state.store.put(app);
            is_decided
        };
        if !is_decided {
            let starts = tokio::select! {
                starts = self.first_start(&start) => starts?,
                () = &mut gone => return Err(ended()),
                () = room.exited() => return Err(ended()),
            };
            if !starts {
                let state = self.state();
                return Ok(Started {
                    start: false,
                    run: String::new(),
                    app: state.store.app(&start.app),
                    everywhere: state.store.everywhere().clone(),
                });
            }
        }
        if !room.live() {
            return Err(ended());
        }
        let id = new_id().map_err(|error| Error::Failed(format!("No run can begin: {error}.")))?;
        let mut state = self.state();
        let mut app = state.store.app(&start.app);
        // The portal may have asked for it after it was closed, and then nobody has ended what was allowed until that.
        if !state.runs.values().any(|run| run.app == start.app) {
            app.close();
        }
        app.last_opened = Some(now());
        if !app.everything {
            self.takes_files(&mut app, state.store.everywhere(), &start.files);
        }
        let has_more = app.files != state.store.app(&start.app).files;
        if has_more {
            app.date_noes(now());
        }
        state.store.put(app.clone());
        if has_more {
            state.store.write();
            self.tell(&start.app);
        }
        state.runs.insert(
            id.clone(),
            Run {
                app: start.app.clone(),
                sender: sender.to_string(),
                pid: Some(room.pid),
                process: Some(Arc::clone(&room)),
                started: now(),
                before: app.clone(),
                told: Default::default(),
            },
        );
        runs::save(&self.places, &self.bus_id, &state.runs);
        self.watch_run(id.clone(), sender.to_owned().into(), room);
        Ok(Started {
            start: true,
            run: id,
            app,
            everywhere: state.store.everywhere().clone(),
        })
    }

    /// Files that the owner opens with the app are chosen for it.
    fn takes_files(&self, app: &mut App, everywhere: &Everywhere, files: &[String]) {
        let there = files.iter().filter_map(|path| {
            let path = self.path_in_short(path);
            let on_disk = match path.strip_prefix('~') {
                Some(rest) => self.places.home.join(rest.trim_start_matches('/')),
                None => path.clone().into(),
            };
            // An address of the internet is none.
            let about = on_disk.is_absolute().then(|| on_disk.metadata().ok())??;
            Some(FileRule {
                path,
                may: May::ReadAndChange,
                is_folder: about.is_dir(),
                last_used: Some(now()),
                until_closed: false,
            })
        });
        let there: Vec<FileRule> = there.collect();
        if let Err(problem) = app.chosen(everywhere, &there) {
            tracing::warn!("{} doesn't get everything it opens: {problem}", app.app);
        }
    }

    /// Whether the owner lets it start. Two starts at once have one window.
    async fn first_start(self: &Arc<Self>, start: &Start) -> Result<bool, Error> {
        let mut answered = {
            let mut state = self.state();
            match state.firsts.get(&start.app) {
                // One that is answered is about to go.
                Some(first) if first.borrow().is_none() => first.subscribe(),
                _ => {
                    let first: First = Arc::new(watch::Sender::new(None));
                    let answered = first.subscribe();
                    state.firsts.insert(start.app.clone(), Arc::clone(&first));
                    let app = state.store.app(&start.app);
                    // What somebody has chosen in Control Panel before the first start goes before what the app's source says.
                    let levels = Kind::ALL.map(|kind| {
                        let known = app.levels.get(&kind).or(start.at_first.get(&kind));
                        (kind, known.copied().unwrap_or(kind.at_first()))
                    });
                    let window = FirstStart {
                        app: start.app.clone(),
                        name: self.called(&state.store, &app),
                        icon: app.icon,
                        source: Source::of(&start.app),
                        levels: levels.into(),
                        start: false,
                    };
                    tokio::spawn(Arc::clone(self).show_first_start(window, first));
                    answered
                }
            }
        };
        let answer = answered.wait_for(Option::is_some).await;
        let answer = answer.ok().and_then(|answer| answer.clone());
        match answer {
            Some(Ok(starts)) => Ok(starts),
            Some(Err(problem)) => Err(Error::Unavailable(problem)),
            None => Ok(false),
        }
    }

    async fn show_first_start(self: Arc<Self>, window: FirstStart, first: First) {
        let _busy = self.busy().await;
        let app = window.app.clone();
        let asked = self.ask_first_start(&window);
        let mut asked = std::pin::pin!(asked);
        let answer = loop {
            tokio::select! {
                answer = &mut asked => break Some(answer),
                // Nobody waits any more: the rooms have ended, or have heard it from elsewhere.
                () = first.closed() => {
                    let mut state = self.state();
                    if first.receiver_count() == 0 {
                        remove_first(&mut state, &app, &first);
                        break None;
                    }
                }
            }
        };
        let Some(answer) = answer else {
            self.gone(&app).await;
            return;
        };
        let answer = answer.map(|answer| {
            if answer.start {
                let mut state = self.state();
                let mut known = state.store.app(&app);
                known.first_start(&answer.levels);
                known.date_noes(now());
                state.store.put(known);
                state.store.write();
                self.tell(&app);
            }
            answer.start
        });
        remove_first(&mut self.state(), &app, &first);
        first.send_replace(Some(answer));
    }

    async fn ask_first_start(&self, window: &FirstStart) -> Result<FirstStart, String> {
        let asked = async {
            let ask = AskProxy::new(&self.bus).await?;
            let window = serde_json::to_string(window).unwrap_or_default();
            ask.first_start(&window).await
        };
        let answer = asked.await.map_err(|error| {
            tracing::error!("The window of the first start doesn't come: {error}");
            format!(
                "Doma can't ask you what {} may do, so it doesn't start. Try it again.",
                window.name
            )
        })?;
        // Whatever can't be read allows nothing.
        Ok(serde_json::from_str(&answer).unwrap_or_default())
    }

    /// Takes the windows of an app away.
    pub(crate) async fn gone(&self, app: &str) {
        if let Ok(ask) = AskProxy::new(&self.bus).await
            && let Err(error) = ask.gone(app).await
        {
            tracing::debug!("No window goes away: {error}");
        }
    }

    fn watch_run(self: &Arc<Self>, id: String, sender: OwnedUniqueName, room: Arc<Process>) {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            tokio::select! {
                () = gone(&service.bus, sender.into_inner()) => {}
                () = room.exited() => {}
            }
            service.run_ended(&id);
        });
    }

    fn run_ended(&self, id: &str) {
        let mut state = self.state();
        let Some(run) = state.runs.remove(id) else {
            return;
        };
        runs::save(&self.places, &self.bus_id, &state.runs);
        let is_last = !state.runs.values().any(|other| other.app == run.app);
        state.line.retain_mut(|open| {
            let goes =
                |of: &Option<String>| of.as_deref() == Some(id) || is_last && open.app == run.app;
            open.waiting.retain(|wait| !goes(&wait.run));
            let stays = !open.waiting.is_empty();
            if !stays {
                open.over.notify_one();
            }
            stays
        });
        if is_last {
            let mut app = state.store.app(&run.app);
            if app.close() {
                app.date_noes(now());
                state.store.put(app);
                self.tell(&run.app);
            }
            state.store.write();
        }
        self.matter.notify_one();
        self.activity.send_modify(|count| *count += 1);
    }

    /// For whom this caller asks. The portal is only looked up if it matters.
    pub async fn whose(
        &self,
        sender: &UniqueName<'_>,
        run: &str,
        portal: impl Future<Output = Option<Arc<Process>>>,
    ) -> Result<Whose, Error> {
        if let Some(known) = self.state().runs.get(run)
            && known.sender == sender.as_str()
            && let Some(process) = &known.process
            && process.live()
        {
            return Ok(Whose {
                app: known.app.clone(),
                process: Arc::clone(process),
                run: Some(run.into()),
            });
        }
        if let Some(process) = portal.await {
            checked(run)?;
            return Ok(Whose {
                app: run.into(),
                process,
                run: None,
            });
        }
        Err(Error::Denied(
            "Only the room that an app runs in asks for it.".into(),
        ))
    }

    /// What people read. The maker of an app has chosen its name, so a download always says that it is one, and an app from Flathub says so
    /// if it is called like Doma or like another app. Nobody should allow something because they take it for Firefox.
    pub(crate) fn called(&self, store: &Store, app: &App) -> String {
        if Source::of(&app.app) != Source::Flathub {
            return shown_name(app);
        }
        let name = own_name(app);
        let own = bare(&name);
        let known = store
            .apps()
            .into_iter()
            .filter(|other| other.app != app.app);
        let is_taken = own.is_empty()
            || own.starts_with("doma")
            || known
                .map(|other| own_name(&other))
                .any(|other| bare(&other) == own)
            || before::names(&self.places, &app.app).any(|other| bare(&other) == own);
        match is_taken {
            true => format!("{name} (from Flathub)"),
            false => name,
        }
    }

    // ---- What an app does ----

    pub fn chosen(&self, whose: &Whose, files: &[FileRule]) -> Result<(), Error> {
        let mut state = self.state();
        let mut app = state.store.app(&whose.app);
        if app.everything {
            return Ok(());
        }
        let files: Vec<_> = files.iter().map(|file| self.file_in_short(file)).collect();
        let done = app.chosen(state.store.everywhere(), &files);
        app.date_noes(now());
        if state.store.put(app) {
            state.store.write();
            self.tell(&whose.app);
        }
        self.settle(&mut state, Some(&whose.app));
        done.map_err(Error::Refused)
    }

    /// Notes what was used, and says so if something failed because of an old no.
    pub fn used(&self, whose: &Whose, requests: Vec<Request>) {
        let mut state = self.state();
        let mut app = state.store.app(&whose.app);
        for request in requests {
            let Some(request) = self.request_in_short(request) else {
                continue;
            };
            match app.verdict(state.store.everywhere(), &request) {
                Verdict::No => self.refused(&mut state, whose, &request),
                Verdict::Ask => {}
                Verdict::Yes | Verdict::EmptyFolder => _ = app.used(&request, now()),
            }
        }
        // It comes to the disk when the app is closed, or together with something else.
        state.store.put(app);
    }

    /// An app has failed. If the reason is older than this run, the owner may have forgotten about it.
    pub(crate) fn refused(&self, state: &mut State, whose: &Whose, request: &Request) {
        let State { store, runs, .. } = state;
        let run = match &whose.run {
            Some(id) => runs.get_mut(id),
            None => runs.values_mut().find(|run| run.app == whose.app),
        };
        let Some(run) = run else { return };
        let Some(refusal) = run.before.refusal(store.everywhere(), request) else {
            return;
        };
        if !run.told.insert(refusal.rule.clone()) {
            return;
        }
        let app = store.app(&whose.app);
        let name = self.called(store, &app);
        let (bus, kind) = (self.bus.clone(), request.kind());
        tokio::spawn(async move {
            balloon::show(&bus, &app.app, &name, kind, &refusal).await;
        });
    }
}

fn remove_first(state: &mut State, app: &str, first: &First) {
    if state
        .firsts
        .get(app)
        .is_some_and(|known| Arc::ptr_eq(known, first))
    {
        state.firsts.remove(app);
    }
}

/// The name that its maker has chosen. An app that has never said it is called by its ID.
fn own_name(app: &App) -> String {
    let name = if app.name.is_empty() {
        &app.app
    } else {
        &app.name
    };
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn shown_name(app: &App) -> String {
    let name = own_name(app);
    match Source::of(&app.app) {
        // It says itself what it is called, and that can be Firefox or Doma.
        Source::Download => format!("{name} (downloaded)"),
        _ => name,
    }
}

/// A name as somebody sees it who reads quickly: only its letters, and those that look alike are the same.
fn bare(name: &str) -> String {
    /// Greek, Cyrillic and others, and the Latin letter that each looks like. After making them small.
    const TWINS: [(char, char); 33] = [
        ('а', 'a'),
        ('α', 'a'),
        ('ɑ', 'a'),
        ('в', 'b'),
        ('ь', 'b'),
        ('с', 'c'),
        ('ϲ', 'c'),
        ('ԁ', 'd'),
        ('е', 'e'),
        ('ё', 'e'),
        ('ε', 'e'),
        ('ɡ', 'g'),
        ('һ', 'h'),
        ('н', 'h'),
        ('і', 'l'),
        ('ι', 'l'),
        ('ı', 'l'),
        ('ј', 'j'),
        ('к', 'k'),
        ('κ', 'k'),
        ('м', 'm'),
        ('ո', 'n'),
        ('о', 'o'),
        ('ο', 'o'),
        ('р', 'p'),
        ('ρ', 'p'),
        ('ѕ', 's'),
        ('т', 't'),
        ('τ', 't'),
        ('у', 'y'),
        ('х', 'x'),
        ('χ', 'x'),
        ('ν', 'v'),
    ];
    let letters = name.chars().filter(|c| c.is_alphanumeric() || *c == '|');
    let letters = letters.flat_map(char::to_lowercase).map(|c| match c {
        'i' | '1' | '|' => 'l',
        '0' => 'o',
        '5' => 's',
        c => TWINS
            .iter()
            .find(|(odd, _)| *odd == c)
            .map_or(c, |(_, plain)| *plain),
    });
    letters
        .collect::<String>()
        .replace("rn", "m")
        .replace("vv", "w")
}

fn checked(app: &str) -> Result<(), Error> {
    match is_app(app) {
        true => Ok(()),
        false => Err(Error::Refused("This is no app.".into())),
    }
}

/// Returns once this connection to the bus is gone.
async fn gone(bus: &zbus::Connection, name: UniqueName<'_>) {
    let look = async {
        let dbus = zbus::fdo::DBusProxy::new(bus).await?;
        let mut changes = dbus
            .receive_name_owner_changed_with_args(&[(0, name.as_str())])
            .await?;
        // It may have been gone before.
        if !dbus.name_has_owner(name.to_owned().into()).await? {
            return Ok(());
        }
        while let Some(change) = changes.next().await {
            if change.args()?.new_owner().is_none() {
                break;
            }
        }
        zbus::Result::Ok(())
    };
    if let Err(error) = look.await {
        tracing::warn!("Nobody says when {name} ends: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_can_not_pass_for_another_app() {
        let called = |id: &str| {
            shown_name(&App {
                app: id.into(),
                name: "Fire\nfox".into(),
                ..App::default()
            })
        };
        assert_eq!(called("firefox"), "Firefox");
        assert_eq!(
            called("download.firefox.0123456789ab"),
            "Firefox (downloaded)"
        );
    }
}
