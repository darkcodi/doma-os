//! The part of the world that is other programs: the profile service, the folder helper and the session manager.
//!
//! Every request has a deadline, and every failure is a sentence. A service that isn't there is started by the bus if it
//! can be. If it ends, its requests fail and [`News::Service`] says so.

use super::apps::Apps;
use super::{downloads, send, versions};
use crate::disk::{self, drives::Drive};
use crate::home::Home;
use crate::model::{Answers, Ask, News, NotOpened, Rights, Sent};
use doma_bus::{FoldersProxy, ProfileProxy, SessionProxy, types};
use doma_guard::files::Files;
use doma_permission_windows::{Permissions, words};
use doma_platform::drives::{Access, Drives, DrivesState, FakeDrives, Sort, UDisks, Volume};
use doma_platform::tailscale::{FakeTailscale, Tailscale, Tailscaled};
use doma_profile::Setup;
use doma_protected_windows::service::in_words;
use doma_protected_windows::{Guard, Protection as _, picker};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{OnceCell, oneshot};
use zbus::Connection;

/// For answers that need no work.
const SOON: Duration = Duration::from_secs(10);
/// For answers that need Git, or a copy of a file.
const LATER: Duration = Duration::from_secs(120);

/// The other programs. One for all of Explorer.
pub struct Services {
    home: Home,
    apps: Apps,
    session: OnceCell<Connection>,
    system: OnceCell<Connection>,
    drives: OnceCell<Arc<dyn Drives>>,
    tailscale: OnceCell<Arc<dyn Tailscale>>,
    /// What apps may do.
    permissions: OnceCell<Arc<dyn Permissions>>,
    /// Which files are protected.
    guard: OnceCell<Guard>,
    /// Stops what is being sent, by the number of the work.
    sending: Mutex<HashMap<u64, oneshot::Sender<()>>>,
}

/// What the profile service does, as the end of "the part of Doma that …".
const PROFILE: &str = "looks after your profile";

type Said<T> = Result<T, String>;

impl Services {
    pub fn new(home: Home, apps: Apps) -> Self {
        Services {
            home,
            apps,
            session: OnceCell::new(),
            system: OnceCell::new(),
            drives: OnceCell::new(),
            tailscale: OnceCell::new(),
            permissions: OnceCell::new(),
            guard: OnceCell::new(),
            sending: Mutex::default(),
        }
    }

    async fn session_bus(&self) -> Said<&Connection> {
        let bus = self.session.get_or_try_init(Connection::session).await;
        bus.map_err(|e| format!("the session's message bus can't be reached: {e}"))
    }

    async fn system_bus(&self) -> Said<&Connection> {
        let bus = self.system.get_or_try_init(Connection::system).await;
        bus.map_err(|e| format!("the system's message bus can't be reached: {e}"))
    }

    async fn profile(&self) -> Said<ProfileProxy<'static>> {
        let bus = self.session_bus().await?;
        ProfileProxy::new(bus).await.map_err(|e| say(e, PROFILE))
    }

    async fn folders(&self) -> Said<FoldersProxy<'static>> {
        let bus = self.system_bus().await?;
        FoldersProxy::new(bus)
            .await
            .map_err(|e| say(e, "keeps folders"))
    }

    /// The drives of this computer. A virtual screen never touches those. It has the folders in `$DOMA_PERSISTENT/drives`.
    async fn drives(&self) -> Said<&Arc<dyn Drives>> {
        self.drives
            .get_or_try_init(|| async {
                if std::env::var_os("DOMA_SCREEN").is_some() {
                    let place = std::env::var_os("DOMA_PERSISTENT").map(PathBuf::from);
                    let drives = place.map(|place| FakeDrives::following(place.join("drives")));
                    return Ok(match drives {
                        Some(Ok(drives)) => drives as Arc<dyn Drives>,
                        _ => Arc::new(FakeDrives::default()),
                    });
                }
                let bus = self.system_bus().await?;
                Ok(Arc::new(UDisks::start(bus).await) as Arc<dyn Drives>)
            })
            .await
    }

    /// The private network. A virtual screen has the folder `$DOMA_PERSISTENT/tailscale` for it, and never the real one.
    async fn tailscale(&self) -> Said<&Arc<dyn Tailscale>> {
        self.tailscale
            .get_or_try_init(|| async {
                if std::env::var_os("DOMA_SCREEN").is_some() {
                    let place = std::env::var_os("DOMA_PERSISTENT").map(PathBuf::from);
                    let network = place.map(|p| FakeTailscale::following(p.join("tailscale")));
                    return Ok(match network {
                        Some(Ok(network)) => network as Arc<dyn Tailscale>,
                        _ => Arc::new(FakeTailscale::absent()),
                    });
                }
                let bus = self.system_bus().await?;
                Ok(Arc::new(Tailscaled::start(bus).await) as Arc<dyn Tailscale>)
            })
            .await
    }

    async fn guard(&self) -> Said<&Guard> {
        let over = || async { Guard::over(self.system_bus().await?).await };
        self.guard.get_or_try_init(over).await
    }

    /// What was in a protected folder stays protected in the Trash.
    async fn say_trashed(&self, trashed: Vec<(String, PathBuf)>) -> Said<()> {
        let files = Files::on(self.system_bus().await?)
            .await
            .map_err(in_words)?;
        let problems = files.all_trashed(&trashed).await.into_iter();
        let problems: Vec<String> = problems
            .map(|(item, why)| format!("{}: {}", item.display(), in_words(why)))
            .collect();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(problems.join(", ")),
        }
    }

    async fn permissions(&self) -> Said<&Arc<dyn Permissions>> {
        let over = || async {
            let bus = self.session_bus().await?;
            Ok(doma_permission_windows::service::over(bus.clone()))
        };
        self.permissions.get_or_try_init(over).await
    }

    /// All apps with an answer, and all others that are installed.
    async fn answers(&self) -> Said<Answers> {
        let permissions = self.permissions().await?;
        let apps = permissions.apps().await.map_err(|problem| problem.0)?;
        let everywhere = permissions
            .everywhere()
            .await
            .map_err(|problem| problem.0)?;
        let known = self.apps.clone();
        let apps = tokio::task::spawn_blocking(move || known.with_answers(apps)).await;
        Ok(Answers {
            apps: apps.map_err(|e| e.to_string())?,
            everywhere,
        })
    }

    /// Says which of the apps run and have to be started again.
    async fn change_apps(&self, rights: Rights) -> Said<Vec<(String, String)>> {
        let permissions = self.permissions().await?;
        let mut again = Vec::new();
        for (app, changes) in rights.changes {
            let known = permissions.app(app.clone()).await;
            let runs = permissions.change(app.clone(), changes).await;
            if runs.map_err(|problem| problem.0)? {
                let name = known.map_or_else(|_| app.clone(), |app| words::app(&app));
                again.push((app, name));
            }
        }
        if let Some((folder, closed)) = rights.closed {
            let mut everywhere = permissions.everywhere().await.map_err(|p| p.0)?;
            everywhere.closed_folders.retain(|own| *own != folder);
            if closed {
                everywhere.closed_folders.push(folder);
            }
            let done = permissions.set_everywhere(everywhere).await;
            done.map_err(|problem| problem.0)?;
        }
        Ok(again)
    }

    fn sending(&self) -> MutexGuard<'_, HashMap<u64, oneshot::Sender<()>>> {
        self.sending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends files to another device. From the first moment on, [`Ask::StopSending`] finds the work.
    pub fn send(
        self: Arc<Self>,
        work: u64,
        device: String,
        files: Vec<PathBuf>,
        tell: impl Fn(News) + Send + Sync + 'static,
    ) -> impl Future<Output = News> + Send {
        let (stop, stopped) = oneshot::channel();
        self.sending().insert(work, stop);
        async move {
            let done = match self.tailscale().await {
                Ok(tailscale) => {
                    let progress = |progress| tell(News::Progress { work, progress });
                    send::send(&**tailscale, &device, files, stopped, progress).await
                }
                Err(why) => Sent {
                    left: files.into_iter().map(|file| (file, why.clone())).collect(),
                    stopped: false,
                },
            };
            self.sending().remove(&work);
            News::Sent { work, done }
        }
    }

    /// The profile. Without it, nobody knows what is kept, so the answer counts whenever it comes: `late` hears it if the
    /// service took longer than usual, such as while the computer starts.
    pub async fn setup(self: Arc<Self>, late: impl FnOnce(News) + Send + 'static) -> News {
        let call = async move {
            let answer = async {
                self.profile()
                    .await?
                    .setup()
                    .await
                    .map_err(|e| say(e, PROFILE))
            };
            let setup = answer.await.and_then(|text| read::<Setup>(&text));
            if let Ok(setup) = &setup {
                self.apps.follow(&setup.open_with);
            }
            News::Setup(setup.map(Box::new))
        };
        match in_time_or_late(SOON, call, late).await {
            Some(news) => news,
            // Nobody has to try again: Explorer goes on waiting.
            None => News::Setup(Err(format!(
                "the part of Doma that {PROFILE} doesn't answer yet"
            ))),
        }
    }

    /// Answers an ask that goes to another program. `None` if it was none of these.
    pub async fn answer(&self, ask: Ask) -> Option<News> {
        Some(match ask {
            Ask::Status => {
                let result = self
                    .ask_profile(SOON, |p| async move { p.status().await })
                    .await;
                News::Status(
                    result
                        .and_then(|text| read::<types::Status>(&text))
                        .map(Box::new),
                )
            }
            Ask::Lapsing(folders) => {
                let mut known = Vec::new();
                for folder in folders {
                    let path = folder.clone();
                    let said = self
                        .ask_profile(SOON, |p| async move { p.folder(&path).await })
                        .await;
                    match said.and_then(|text| read::<types::Folder>(&text)) {
                        Ok(state) => known.push((folder, state.until_reboot)),
                        // One that doesn't answer won't for the others either.
                        Err(_) => break,
                    }
                }
                News::Lapsing(known)
            }
            Ask::Keep(folder) => {
                let path = folder.clone();
                let job = self
                    .ask_profile(LATER, |p| async move { p.keep(&path).await })
                    .await;
                News::KeepStarted { folder, job }
            }
            Ask::StopKeeping(folder) => {
                let path = folder.clone();
                let result = self
                    .ask_profile(LATER, |p| async move { p.stop_keeping(&path).await })
                    .await;
                News::StoppedKeeping { folder, result }
            }
            Ask::Cancel(job) => {
                let result = self
                    .ask_profile(SOON, |p| async move { p.cancel(&job).await })
                    .await;
                match result {
                    Ok(()) => return None,
                    Err(why) => News::NotStarted {
                        what: "Stop".into(),
                        why,
                    },
                }
            }
            Ask::Apply { changes, about } => {
                let result = match serde_json::to_string(&changes) {
                    Ok(changes) => {
                        self.ask_profile(LATER, |p| async move { p.apply(&changes).await })
                            .await
                    }
                    Err(e) => Err(e.to_string()),
                };
                News::Applied {
                    about,
                    result: result.map(|_| ()),
                }
            }
            Ask::Versions { path, turn } => {
                let result = self
                    .ask_profile(LATER, |p| async move { p.file_versions(&path).await })
                    .await;
                News::Versions {
                    turn,
                    result: result.and_then(|text| read::<Vec<types::FileVersion>>(&text)),
                }
            }
            Ask::Apps { turn } => News::Apps {
                turn,
                result: self.answers().await.map(Box::new),
            },
            Ask::ChangeApps(rights) => News::AppsChanged(self.change_apps(*rights).await),
            Ask::Protect(steps) => News::Protected(match self.guard().await {
                Ok(guard) => guard.change(steps).await,
                Err(why) => Err(why),
            }),
            Ask::Using { folder, turn } => {
                let using = match self.guard().await {
                    Ok(guard) => guard.using(folder).await,
                    Err(why) => Err(why),
                };
                // Without an answer, there are only fewer suggestions.
                let using = using.unwrap_or_default();
                News::Using { turn, using }
            }
            Ask::Programs => {
                let apps = tokio::task::spawn_blocking(picker::Apps::from_env).await;
                News::Programs(Arc::new(apps.ok()?))
            }
            Ask::LookAt {
                window,
                turn,
                apps,
                wanted,
            } => News::LookedAt {
                window,
                turn,
                seen: match self.guard().await {
                    Ok(guard) => picker::look(apps, Arc::new(guard.clone()), wanted).await,
                    Err(why) => Err(why),
                },
            },
            Ask::Trashed(trashed) => {
                if let Err(why) = self.say_trashed(trashed).await {
                    tracing::warn!("Something in the Trash isn't protected any more: {why}");
                }
                return None;
            }
            Ask::RestartApp(app) => News::AppsChanged(match self.permissions().await {
                Ok(permissions) => {
                    let done = permissions.restart(app).await;
                    done.map(|()| Vec::new()).map_err(|problem| problem.0)
                }
                Err(why) => Err(why),
            }),
            Ask::BringBack { path, version } => {
                let of = path.clone();
                let result = self
                    .ask_profile(LATER, |p| async move { p.bring_back(&of, &version).await })
                    .await;
                News::BroughtBack { path, result }
            }
            Ask::ViewVersion { path, version } => {
                let result = match self.version(&path, &version).await {
                    Ok(bytes) => versions::to_look_at(&path, &version, &bytes).map(Some),
                    Err(why) => Err(why),
                };
                News::VersionThere { path, result }
            }
            Ask::CopyVersion { path, version } => {
                let result = match versions::ask_where(&path).await {
                    Ok(Some(to)) => match self.version(&path, &version).await {
                        Ok(bytes) => versions::put(&to, &bytes),
                        Err(why) => Err(why),
                    },
                    Ok(None) => Ok(()),
                    Err(why) => Err(why),
                };
                News::VersionThere {
                    path,
                    result: result.map(|()| None),
                }
            }
            Ask::Cleared => {
                let result = self
                    .ask_folders(|p| async move { p.cleared("~/").await })
                    .await;
                News::Cleared(result.and_then(|text| read::<Vec<types::Cleared>>(&text)))
            }
            Ask::BringBackCleared(ids) => {
                let mut results = Vec::new();
                for id in ids {
                    results.push(
                        self.ask_folders(|p| async move { p.bring_back(&id).await })
                            .await,
                    );
                }
                News::BroughtBackCleared(results)
            }
            Ask::EraseCleared(ids) => {
                let erase = |p: FoldersProxy<'static>| async move {
                    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                    p.erase(&ids).await
                };
                News::ErasedCleared(self.ask_folders(erase).await)
            }
            Ask::Mount(drive) => {
                let result = match self.drives().await {
                    Ok(drives) => drives.mount(&drive).await.map_err(|e| e.to_string()),
                    Err(why) => Err(why),
                };
                News::Mounted { drive, result }
            }
            Ask::Unlock { drive, password } => {
                let result = match self.drives().await {
                    Ok(drives) => drives
                        .unlock(&drive, password.reveal())
                        .await
                        .map_err(|e| e.to_string()),
                    Err(why) => Err(why),
                };
                News::Unlocked { drive, result }
            }
            Ask::StopSending(work) => {
                if let Some(stop) = self.sending().remove(&work) {
                    let _ = stop.send(());
                }
                return None;
            }
            Ask::Eject(drive) => {
                let result = match self.drives().await {
                    Ok(drives) => drives.eject(&drive).await.map_err(|e| e.to_string()),
                    Err(why) => Err(why),
                };
                News::Ejected { drive, result }
            }
            Ask::Open(path) => {
                let result = self.open_file(&path).await;
                News::Opened { path, result }
            }
            Ask::OpenWith { files, app, name } => {
                let files: Vec<PathBuf> = files;
                let names: Vec<String> = files.iter().map(|file| text(file)).collect();
                let result = self.start(&app, &names).await;
                if result.is_ok() {
                    self.remember(files).await;
                }
                failed(&name, result)?
            }
            Ask::Terminal(folder) => {
                let app = tokio::task::spawn_blocking(doma_bus::handler::terminal).await;
                let app = app.unwrap_or_else(|_| "terminal".into());
                failed("Terminal", self.start(&app, &[text(&folder)]).await)?
            }
            Ask::Browse(page) => {
                let find = || doma_bus::handler::find(doma_bus::handler::WEB);
                let browser = tokio::task::spawn_blocking(find).await;
                let result = match browser.ok().flatten() {
                    Some(browser) => self.start(&browser, &[page]).await,
                    None => Err("there is no browser yet. Look for one in Software".into()),
                };
                failed("The web page", result)?
            }
            Ask::Software => failed("Software", self.start("software", &[]).await)?,
            Ask::About => failed("System Properties", self.start("about", &[]).await)?,
            Ask::Installer => failed("The installer", self.start("installer", &[]).await)?,
            Ask::Settings(page) => failed(
                "Control Panel",
                self.start("settings", &[format!("doma:settings/{page}")])
                    .await,
            )?,
            _ => return None,
        })
    }

    /// What was in a file then.
    async fn version(&self, path: &str, version: &str) -> Said<Vec<u8>> {
        let (path, version) = (path.to_owned(), version.to_owned());
        self.ask_profile(
            LATER,
            |p| async move { p.file_version(&path, &version).await },
        )
        .await
    }

    async fn ask_profile<T, F>(
        &self,
        patience: Duration,
        call: impl FnOnce(ProfileProxy<'static>) -> F,
    ) -> Said<T>
    where
        F: Future<Output = zbus::Result<T>>,
    {
        let proxy = self.profile().await?;
        within(patience, call(proxy), PROFILE).await
    }

    async fn ask_folders<T, F>(&self, call: impl FnOnce(FoldersProxy<'static>) -> F) -> Said<T>
    where
        F: Future<Output = zbus::Result<T>>,
    {
        let proxy = self.folders().await?;
        within(LATER, call(proxy), "keeps folders").await
    }

    /// Looking for apps reads a few hundred small files. That blocks, so it gets a thread.
    async fn apps_look<T: Send + 'static>(
        &self,
        look: impl FnOnce(&Apps) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let apps = self.apps.clone();
        tokio::task::spawn_blocking(move || look(&apps))
            .await
            .ok()
            .flatten()
    }

    async fn open_file(&self, path: &Path) -> Result<(), NotOpened> {
        let file = path.to_owned();
        if let Some(to) = self.apps_look(move |_| disk::leads_nowhere(&file)).await {
            return Err(NotOpened::Link(to));
        }
        let file = path.to_owned();
        let is_download = self.apps_look(move |_| downloads::is_one(&file).then_some(()));
        if is_download.await.is_some() {
            return downloads::open(path).map_err(NotOpened::Because);
        }
        let file = path.to_owned();
        let app = self.apps_look(move |apps| apps.for_file(&file)).await;
        let Some(app) = app else {
            return Err(NotOpened::NoApp);
        };
        self.start(&app, &[text(path)])
            .await
            .map_err(NotOpened::Because)?;
        self.remember(vec![path.to_owned()]).await;
        Ok(())
    }

    async fn remember(&self, files: Vec<PathBuf>) {
        let remember = move |apps: &Apps| {
            files.iter().for_each(|file| apps.remember(file));
            Some(())
        };
        self.apps_look(remember).await;
    }

    /// Has the session manager start an app, or show the one that is running.
    async fn start(&self, app: &str, files: &[String]) -> Said<()> {
        let bus = self.session_bus().await?;
        let proxy = SessionProxy::new(bus)
            .await
            .map_err(|e| say(e, "starts apps"))?;
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        within(SOON, proxy.open(app, &files, ""), "starts apps")
            .await
            .map(|_| ())
    }

    /// Listens to the services for as long as Explorer runs.
    pub async fn listen(&self, tell: impl Fn(News) + Clone + Send) {
        tokio::join!(
            self.listen_to_profile(tell.clone()),
            self.listen_to_drives(tell.clone()),
            self.listen_to_rights(tell.clone()),
            self.listen_to_guard(tell.clone()),
            self.listen_to_devices(tell)
        );
    }

    async fn listen_to_profile(&self, tell: impl Fn(News)) {
        let Ok(proxy) = self.profile().await else {
            return;
        };
        let streams = tokio::join!(
            proxy.receive_changed(),
            proxy.receive_status_changed(),
            proxy.receive_job_changed(),
            proxy.inner().receive_owner_changed()
        );
        let (Ok(mut changed), Ok(mut status), Ok(mut jobs), Ok(mut owner)) = streams else {
            tracing::warn!("Changes of the profile don't show by themselves.");
            return;
        };
        // The first one only says who is there now.
        let mut there = true;
        loop {
            tokio::select! {
                Some(signal) = changed.next() => {
                    if let Ok(args) = signal.args() {
                        tell(News::ProfileChanged(args.keys.clone()));
                    }
                }
                Some(_) = status.next() => tell(News::StatusChanged),
                Some(signal) = jobs.next() => {
                    let job = signal.args().ok().and_then(|args| read::<types::Job>(&args.job).ok());
                    if let Some(job) = job.filter(|job| job.kind == "keep") {
                        tell(News::Job(job));
                    }
                }
                Some(new) = owner.next() => {
                    let is = new.is_some();
                    if is != there {
                        there = is;
                        tell(News::Service(is));
                    }
                }
                else => return,
            }
        }
    }

    async fn listen_to_rights(&self, tell: impl Fn(News) + Send) {
        if let Ok(permissions) = self.permissions().await {
            let (hears, mut heard) = tokio::sync::mpsc::unbounded_channel();
            let watch = permissions.watch(Arc::new(move || {
                let _ = hears.send(());
            }));
            let pass_on = async {
                while heard.recv().await.is_some() {
                    tell(News::RightsChanged);
                }
            };
            tokio::join!(watch, pass_on);
        }
    }

    /// Says to the guard that Explorer is here, which may open everything, and learns what is protected. A guard that was replaced has to hear
    /// it again.
    async fn listen_to_guard(&self, tell: impl Fn(News)) {
        let files = match self.system_bus().await {
            Ok(bus) => Files::on(bus).await.map_err(in_words),
            Err(why) => Err(why),
        };
        let files = match files {
            Ok(files) => files,
            Err(why) => return tell(News::Protection(Err(why))),
        };
        let streams = tokio::join!(
            files.proxy().receive_files_changed(),
            files.proxy().inner().receive_owner_changed()
        );
        let (Ok(mut changed), Ok(mut owner)) = streams else {
            tracing::warn!("Changes of what is protected don't show by themselves.");
            return;
        };
        let look = async || {
            let state = files.state().await;
            tell(News::Protection(state.map(Box::new).map_err(in_words)));
        };
        let here = async || {
            if let Err(why) = files.here().await {
                tracing::warn!("The guard doesn't know Explorer: {why}");
            }
        };
        // The bus starts it on a virtual screen, and an ordinary computer has it always.
        here().await;
        look().await;
        loop {
            tokio::select! {
                Some(_) = changed.next() => look().await,
                Some(new) = owner.next() => {
                    // The first one only says who is there now.
                    if new.is_some() {
                        here().await;
                    }
                    look().await;
                }
                else => return,
            }
        }
    }

    async fn listen_to_drives(&self, tell: impl Fn(News)) {
        let Ok(drives) = self.drives().await else {
            return;
        };
        let mut state = drives.state();
        loop {
            let now = volumes(&state.borrow_and_update());
            tell(News::Drives(now));
            if state.changed().await.is_err() {
                return;
            }
        }
    }

    async fn listen_to_devices(&self, tell: impl Fn(News)) {
        let Ok(tailscale) = self.tailscale().await else {
            return;
        };
        let mut state = tailscale.state();
        let mut last = None;
        loop {
            // Much of the network changes without a difference for the menu.
            let now = send::devices(&state.borrow_and_update());
            if now != last {
                last.clone_from(&now);
                tell(News::Devices(now));
            }
            if state.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn home(&self) -> &Home {
        &self.home
    }
}

/// Each part of a disk or a drive that has files is a drive of its own for its owner. Those that are built in come first.
fn volumes(state: &DrivesState) -> Vec<Drive> {
    let one = |volume: &Volume, icon, maker: &str, device: &Path| Drive {
        id: volume.id.clone(),
        label: volume.label.clone(),
        size: volume.size,
        mounted: match &volume.access {
            Access::Open(place) => Some(place.clone()),
            Access::Closed | Access::Locked => None,
        },
        locked: volume.access == Access::Locked,
        icon,
        maker: maker.to_owned(),
        whole: crate::home::name_of(device),
        windows: false,
    };
    let built_in = state.built_in.iter().flat_map(|disk| {
        disk.volumes.iter().map(move |volume| Drive {
            windows: disk.windows.as_ref() == Some(&volume.id),
            ..one(volume, "storage", &disk.name, &disk.device)
        })
    });
    let drives = state.drives.iter().flat_map(|drive| {
        let icon = match drive.sort {
            Sort::Usb => "usb",
            Sort::Card => "sd-card",
            Sort::Disc => "disc",
        };
        let volumes = drive.volumes.iter();
        volumes.map(move |volume| one(volume, icon, &drive.name, &drive.device))
    });
    built_in.chain(drives).collect()
}

fn failed(what: &str, result: Said<()>) -> Option<News> {
    let why = result.err()?;
    Some(News::NotStarted {
        what: what.into(),
        why,
    })
}

fn text(path: &Path) -> String {
    PathBuf::from(path).to_string_lossy().into_owned()
}

fn read<T: DeserializeOwned>(text: &str) -> Said<T> {
    serde_json::from_str(text)
        .map_err(|e| format!("another part of Doma gave an answer that Explorer can't read: {e}"))
}

async fn within<T>(
    patience: Duration,
    call: impl Future<Output = zbus::Result<T>>,
    does: &str,
) -> Said<T> {
    match tokio::time::timeout(patience, call).await {
        Ok(result) => result.map_err(|e| say(e, does)),
        Err(_) => Err(format!(
            "the part of Doma that {does} doesn't answer. Try again in a moment"
        )),
    }
}

/// The answer to a call, or `None` after `patience`. The call goes on then, and `late` gets its answer. Waiting for a message
/// costs nothing, and asking again and again would.
async fn in_time_or_late<T: Send + 'static>(
    patience: Duration,
    call: impl Future<Output = T> + Send + 'static,
    late: impl FnOnce(T) + Send + 'static,
) -> Option<T> {
    let mut call = Box::pin(call);
    match tokio::time::timeout(patience, &mut call).await {
        Ok(answer) => Some(answer),
        Err(_) => {
            tokio::spawn(async move { late(call.await) });
            None
        }
    }
}

/// What a service says, or what its silence means. `does` completes "the part of Doma that …".
fn say(error: zbus::Error, does: &str) -> String {
    let gone = || format!("the part of Doma that {does} isn't running");
    match error {
        zbus::Error::MethodError(_, Some(text), _) if !text.trim().is_empty() => text,
        zbus::Error::FDO(error) => match *error {
            zbus::fdo::Error::ServiceUnknown(_)
            | zbus::fdo::Error::NameHasNoOwner(_)
            | zbus::fdo::Error::NoReply(_)
            | zbus::fdo::Error::Disconnected(_)
            | zbus::fdo::Error::SpawnFailed(_)
            | zbus::fdo::Error::SpawnExecFailed(_)
            | zbus::fdo::Error::SpawnServiceNotFound(_) => gone(),
            error => error.to_string(),
        },
        zbus::Error::InputOutput(_) => gone(),
        error => error.to_string(),
    }
}

/// What other programs ask of Explorer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// Explorer was started once more, without a file.
    Activate,
    /// Open these files and folders: `~/…`, a path, or an address.
    Open(Vec<String>),
    /// Show where these are.
    Show(Vec<String>),
}

const OWN_NAME: &str = "os.doma.App.explorer";
const OWN_PATH: &str = "/os/doma/App/explorer";
/// How other programs, such as browsers, find the file manager.
const COMMON_NAME: &str = "org.freedesktop.FileManager1";

/// Asks the Explorer that runs in this session to open something. False if none does, or if there is no bus.
pub async fn hand_over(files: &[String]) -> bool {
    match tokio::time::timeout(SOON, try_hand_over(files)).await {
        Ok(Ok(done)) => done,
        // A second one is better than none.
        Ok(Err(e)) => {
            tracing::info!("No other Explorer can be asked: {e}");
            false
        }
        Err(_) => {
            tracing::warn!("The message bus doesn't answer, so Explorer runs without it.");
            false
        }
    }
}

async fn try_hand_over(files: &[String]) -> zbus::Result<bool> {
    let bus = Connection::session().await?;
    let names = zbus::fdo::DBusProxy::new(&bus).await?;
    if !names.name_has_owner(OWN_NAME.try_into()?).await? {
        return Ok(false);
    }
    let mut about: std::collections::HashMap<&str, zbus::Variant<'_>> = Default::default();
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    if !token.is_empty() {
        about.insert("activation-token", token.as_str().into());
    }
    let to = Some(OWN_NAME);
    let interface = Some("org.freedesktop.Application");
    if files.is_empty() {
        bus.call_method(to, OWN_PATH, interface, "Activate", &(about,))
            .await?;
    } else {
        bus.call_method(to, OWN_PATH, interface, "Open", &(files, about))
            .await?;
    }
    Ok(true)
}

/// Makes this process the one that everybody talks to, and passes on what they ask for. Never ends.
pub async fn serve(tell: impl Fn(Call)) {
    let (calls, mut heard) = tokio::sync::mpsc::unbounded_channel();
    // The connection lives as long as this.
    let _bus = match try_serve(calls).await {
        Ok(bus) => bus,
        Err(e) => {
            tracing::warn!("Nobody can ask Explorer to open something: {e}");
            return;
        }
    };
    while let Some(call) = heard.recv().await {
        tell(call);
    }
}

async fn try_serve(calls: tokio::sync::mpsc::UnboundedSender<Call>) -> zbus::Result<Connection> {
    let bus = zbus::connection::Builder::session()
        .serve_at(OWN_PATH, Application(calls.clone()))
        .serve_at("/org/freedesktop/FileManager1", FileManager(calls))
        .build()
        .await?;
    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
    bus.request_name_with_flags(OWN_NAME, flags).await?;
    // Nice to have. Another file manager can only have it in another desktop.
    if let Err(e) = bus.request_name_with_flags(COMMON_NAME, flags).await {
        tracing::info!("Other programs can't show files here: {e}");
    }
    Ok(bus)
}

type About = std::collections::HashMap<String, zbus::OwnedVariant>;

struct Application(tokio::sync::mpsc::UnboundedSender<Call>);

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _about: About) {
        let _ = self.0.send(Call::Activate);
    }

    fn open(&self, files: Vec<String>, _about: About) {
        let _ = self.0.send(Call::Open(files));
    }

    fn activate_action(&self, _name: String, _values: Vec<zbus::OwnedVariant>, _about: About) {}
}

struct FileManager(tokio::sync::mpsc::UnboundedSender<Call>);

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, folders: Vec<String>, _startup: String) {
        let _ = self.0.send(Call::Open(folders));
    }

    fn show_items(&self, files: Vec<String>, _startup: String) {
        let _ = self.0.send(Call::Show(files));
    }

    fn show_item_properties(&self, files: Vec<String>, _startup: String) {
        let _ = self.0.send(Call::Show(files));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_answer_still_arrives() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let quick = in_time_or_late(SOON, async { 1 }, |_| panic!("it wasn't late")).await;
            assert_eq!(quick, Some(1));
            let (service, answer) = tokio::sync::oneshot::channel::<u8>();
            let (late, heard) = tokio::sync::oneshot::channel();
            let call = async move { answer.await.unwrap() };
            let first = in_time_or_late(Duration::from_millis(1), call, move |answer| {
                late.send(answer).unwrap();
            });
            assert_eq!(first.await, None);
            service.send(2).unwrap();
            let heard = tokio::time::timeout(SOON, heard).await;
            assert_eq!(heard.unwrap().unwrap(), 2);
        });
    }
}
