//! What Doma Update knows and decides. It draws nothing, waits for nothing and asks nobody directly.
//!
//! One click does everything, and the profile service goes on with it if the window is closed. So this model mostly follows
//! what the service says. It also shows a way that began elsewhere, or that stopped halfway.

use doma_bus::types::{Job, JobState, Pending, PendingState, Update, Updates};
use doma_changes::alert::{Alert, Choice, Next, go_on_restarting};
use doma_changes::service::{Call, Code, Failure, Reply as Answer};
use doma_profile::{At, Origin, repository_name};
use doma_software::parts::shorten;
use doma_software::service::{Ask, Kind, Reply, Told, Trouble};
use doma_software::words::{number, size};
use doma_software::work::{Going, News, Work, over};
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

/// The locked versions, as the list of differences calls them.
const LOCK: &str = "lock";
/// The Doma build that the profile names. Another release changes it together with the lock file.
const BUILD: &str = "build";

/// How the names of apps from Flathub begin. They are new without the rest of the system, and need no restart.
const FLATHUB: &str = "flathub.";

/// While the new versions are on their way.
const GETTING: &str = "Getting the new versions";
pub(crate) const CLOSE_DURING_WORK: &str = "You can close this window and come back later.";

/// Whoever opens the window wants to know how things are now. In seconds.
const FRESH: i64 = 10 * 60;

/// More than a sentence or two is the output of a build, and nobody reads that in here.
const REASON: usize = 220;

/// Where the way to the new versions is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nobody has answered yet.
    Starting,
    /// Doma's own services have a problem, or there is no profile.
    Trouble,
    Looking,
    Ready,
    /// The finished programs of the new Doma aren't there yet.
    Unfinished,
    Downloading,
    /// Everything is there, and is being built, tried out and activated.
    Installing,
    /// The new versions are in the profile and not in the running system, and wait for the owner.
    Halfway,
    Restart,
    /// The new versions are running.
    Done,
    /// There is nothing newer.
    Nothing,
    Offline,
    /// The last look didn't work, for another reason.
    LookFailed,
    /// Nothing has changed, and it can be tried again.
    Failed,
    /// They are in the profile already, and their build failed.
    BuildFailed,
}

/// The large sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Doma,
    Good,
    Restart,
    Warning,
    Error,
}

/// What somebody can do about it, from left to right. The first one is what `Return` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Install,
    Stop,
    /// Goes on halfway.
    Finish,
    TryAgain,
    LookAgain,
    /// Asks Doma's services once more.
    AskAgain,
    Undo,
    Restart,
    Later,
    Close,
}

/// A way out that is less often the right one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Doesn't wait for the finished programs.
    Compile,
    /// Storage in Control Panel.
    Storage,
}

/// Everything the window shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub phase: Phase,
    pub sign: Sign,
    pub title: String,
    /// Shows a bar. `Some(None)` while nobody knows how far it is.
    pub progress: Option<Option<u8>>,
    /// One sentence each.
    pub under: Vec<String>,
    pub link: Option<Link>,
    pub news: Option<Fresh>,
    pub buttons: Vec<Button>,
    pub can_stop: bool,
    /// What **Details** shows.
    pub rows: Vec<Line>,
    pub looked: String,
    pub can_look: bool,
    /// Where Doma comes from.
    pub origin: String,
}

/// What is new in Doma.
#[derive(Debug, Clone, PartialEq)]
pub struct Fresh {
    pub title: String,
    pub lines: Vec<String>,
    /// `and 12 more`
    pub more: Option<String>,
    pub has_page: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub name: String,
    pub title: String,
    pub versions: String,
    /// How much it is to download, if that is known.
    pub size: String,
    pub about: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Choices {
    details: bool,
}

/// What is kept while the app isn't running. It is replaced together with the rest of Doma, in the middle of an update.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    selected: Option<String>,
    /// The new versions on their way into the system. The service lists only what is newer than those.
    taken: Vec<Update>,
    /// They are in the profile.
    arrived: bool,
}

/// What didn't work, and what kind of trouble that is.
#[derive(Debug, Clone, PartialEq)]
struct Failed {
    code: String,
    text: String,
}

#[derive(Default)]
pub struct Model {
    work: Work,
    updates: Option<Updates>,
    /// Why nobody can say what is new.
    unknown: Option<String>,
    /// The question what the last look found is under way.
    asking: bool,
    asking_again: bool,
    /// Somebody looks for updates.
    looking: Option<Option<Job>>,
    /// This window has looked by itself, or found that it doesn't have to.
    has_looked: bool,
    look_failed: Option<Failed>,
    /// The new versions are being downloaded, tried out and taken into the profile. Another window can have begun that.
    update: Option<Job>,
    /// This one has begun it.
    taking: bool,
    /// **Stop** was clicked, and it hasn't ended yet.
    stopping: bool,
    update_failed: Option<Failed>,
    /// Goes on until the new versions run, and these are the changes that the owner knows to take effect with them.
    goes_on: Option<Vec<String>>,
    /// The new versions are in the profile. Once nothing waits any more, they are running.
    arrived: bool,
    /// They are.
    finished: bool,
    folder_restart: bool,
    taken: Vec<Update>,
    /// The apps from Flathub that were wanted when the rest failed. Whichever isn't in the list any more is new.
    wanted_apps: Vec<String>,
    selected: Option<String>,
    pub(crate) choices: Choices,
    /// Asks whether to keep the version on the visit first.
    keep_first: bool,
    /// About a restart.
    alert: Option<Alert>,
}

impl Model {
    pub fn start(saved: Option<serde_json::Value>) -> Model {
        let saved: Saved = saved
            .and_then(|saved| serde_json::from_value(saved).ok())
            .unwrap_or_default();
        Model {
            selected: saved.selected,
            taken: saved.taken,
            arrived: saved.arrived,
            ..Model::default()
        }
    }

    pub fn save(&self) -> serde_json::Value {
        let saved = Saved {
            selected: self.selected.clone(),
            taken: self.taken.clone(),
            arrived: self.arrived || self.finished,
        };
        serde_json::to_value(saved).unwrap_or_default()
    }

    /// The owner closes the window, and has seen how it ended.
    pub fn close(&mut self) {
        (self.arrived, self.finished) = (false, false);
    }

    /// The previous check, including any error, was about the old source.
    pub(crate) fn source_activated(&mut self, job: &Job) {
        self.folder_restart = job
            .result
            .as_ref()
            .is_some_and(|result| result["needs-restart"] == true);
        self.has_looked = self.folder_restart;
        self.look_failed = None;
        self.update_failed = None;
        self.unknown = None;
        self.updates = None;
        self.taken.clear();
        (self.arrived, self.finished) = (false, false);
        self.ask_updates();
    }

    /// What has to be asked now. Ask after every call that changes something.
    pub fn asks(&mut self) -> Vec<Ask> {
        self.work.asks()
    }

    /// Looks for updates if nobody has done so lately. Does that once, as soon as it is known how things are.
    pub fn look_once(&mut self, now: &ZonedDateTime) {
        let Some(updates) = &self.updates else {
            return;
        };
        if self.has_looked || self.asking || !self.work.is_free() || !self.can_look() {
            return;
        }
        self.has_looked = true;
        let checked = updates.checked.as_deref();
        let checked = checked.and_then(|checked| checked.parse::<Timestamp>().ok());
        let is_old = checked.is_none_or(|checked| {
            // A clock that was wrong for a while says "tomorrow".
            (now.timestamp().as_second() - checked.as_second()).abs() >= FRESH
        });
        // Whoever is halfway goes on with that first.
        if is_old && !self.arrived && !self.finished {
            self.look();
        }
    }

    /// Something came back, or happened by itself.
    pub fn told(&mut self, told: Told) {
        match self.work.told(told) {
            Some(News::Ready) => {
                // An answer that was on its way when the service stopped doesn't come any more.
                self.asking = false;
                self.ask_updates();
            }
            Some(News::Gone) => {
                self.looking = None;
                self.asking = false;
                self.stopping = false;
                self.taking = false;
                // It may be replaced right now, together with everything else. Before that point, it takes its work along.
                if self.update.take().is_some() {
                    self.goes_on = None;
                }
            }
            Some(News::State) => {
                // Another program can have looked for updates, or taken them.
                if self.work.is_there() {
                    self.ask_updates();
                }
                self.go_on();
            }
            Some(News::Kept) => self.take(),
            Some(News::Job(job)) => match job.kind.as_str() {
                "look-for-updates" if over(&job) => self.has_looked_up(job),
                // One that began in another window counts too.
                "look-for-updates" => self.looking = Some(Some(job)),
                "update" if over(&job) => self.updated(job),
                "update" => {
                    self.update_failed = None;
                    self.update = Some(job);
                }
                _ => {}
            },
            Some(News::Answer { ask, reply }) => self.answered(ask, reply),
            Some(News::Refused) | None => {}
        }
    }

    fn has_looked_up(&mut self, job: Job) {
        // Its end can be told twice, by itself and in the late answer.
        if self.looking.take().is_some() {
            self.look_failed = failed(job);
        }
        self.ask_updates();
    }

    /// The job of **Install** has ended.
    fn updated(&mut self, job: Job) {
        self.update = None;
        self.stopping = false;
        // Now it is known what is in it, or why it didn't work.
        self.ask_updates();
        let taking = std::mem::take(&mut self.taking);
        if job.state == JobState::Done
            && job
                .result
                .as_ref()
                .is_some_and(|result| result["needs-restart"] == true)
        {
            self.folder_restart = true;
            self.goes_on = None;
            self.work.settle();
            return;
        }
        let activates = |job: &Job| job.result.as_ref()?.get("activate").cloned();
        if job.state == JobState::Done && activates(&job).is_some() {
            // The service does the rest.
            self.goes_on = None;
            self.arrived = true;
            self.work.settle();
        } else if !taking {
            // Somebody else has begun this, and goes on with it.
        } else if job.state == JobState::Done {
            self.arrived = true;
            self.work.settle();
        } else {
            self.goes_on = None;
            let apps = self.taken.drain(..).filter(is_from_flathub);
            self.wanted_apps = apps.map(|update| update.name).collect();
            self.update_failed = failed(job);
            self.work.stopped();
        }
    }

    /// The next step, once the last one shows.
    fn go_on(&mut self) {
        match self.work.going(LOCK) {
            Some(Going::Working { .. }) => {}
            // They were tried out before they got into the profile, so that is nearly nothing.
            Some(Going::Waiting) if self.goes_on.is_some() => self.work.build(),
            Some(Going::Built { .. }) => {
                if let Some(known) = self.goes_on.take()
                    && self
                        .others()
                        .all(|other| known.contains(&other.difference.key))
                {
                    self.work.activate(LOCK);
                }
            }
            Some(_) => self.goes_on = None,
            None if self.arrived && self.work.is_free() => {
                (self.arrived, self.finished) = (false, true);
                self.goes_on = None;
            }
            None if self.update.is_none() && !self.taking && !self.finished => self.taken.clear(),
            None => {}
        }
    }

    fn answered(&mut self, ask: Ask, reply: Result<Reply, Trouble>) {
        match (ask, reply) {
            (Ask::Updates, reply) => {
                self.asking = false;
                match reply {
                    Ok(Reply::Updates(updates)) => {
                        self.updates = Some(*updates);
                        self.unknown = None;
                    }
                    // What was found before is still true.
                    Err(trouble) if self.updates.is_none() => self.unknown = Some(trouble.text),
                    _ => {}
                }
                if std::mem::take(&mut self.asking_again) {
                    self.ask_updates();
                }
            }
            (Ask::LookForUpdates | Ask::Update | Ask::Install(_), Ok(Reply::Job(job))) => {
                self.told(Told::JobChanged(job));
            }
            (Ask::LookForUpdates, Err(trouble)) => {
                self.looking = None;
                self.look_failed = Some(Failed {
                    code: String::new(),
                    text: trouble.text,
                });
            }
            // An earlier service takes the new versions into the profile, and this window does the rest.
            (Ask::Install(_), Err(trouble)) if trouble.kind == Kind::Unsupported => {
                self.work.ask(Ask::Update);
            }
            (Ask::Update | Ask::Install(_), Err(trouble)) => {
                self.taking = false;
                self.goes_on = None;
                self.taken.clear();
                self.update_failed = Some(Failed {
                    code: String::new(),
                    text: trouble.text,
                });
                self.work.stopped();
            }
            (Ask::AtRisk, reply) => {
                let reply = reply.map(|reply| match reply {
                    Reply::Paths(paths) => Answer::Paths(paths),
                    _ => Answer::Paths(Vec::new()),
                });
                self.restarting(Call::AtRisk, reply);
            }
            (Ask::Leave(how), Err(trouble)) => {
                let anyway = how.ends_with("-anyway");
                self.restarting(Call::Restart { anyway }, Err(trouble));
            }
            (Ask::Open(_) | Ask::OpenAt(..) | Ask::OpenPage(_), Err(trouble)) => {
                let text = Failure::new(Code::Failed, trouble.text);
                self.alert = Some(Alert::failed("Doma Update", &text));
            }
            // It is over, or about to be.
            (Ask::Cancel(_), Err(_)) => self.stopping = false,
            _ => {}
        }
    }

    fn ask_updates(&mut self) {
        if self.asking {
            self.asking_again = true;
        } else {
            self.asking = true;
            self.work.ask(Ask::Updates);
        }
    }

    /// What waits to take effect and isn't a part of the update. Apps of the set don't wait for it: they are there as soon as
    /// they can be, and the update takes them along.
    fn others(&self) -> impl Iterator<Item = &Pending> {
        let pending = self.work.state().into_iter();
        let pending = pending.flat_map(|state| &state.status.pending);
        pending.filter(|one| {
            let waits = !matches!(
                one.state,
                PendingState::NeedsRestart | PendingState::NeedsSignIn
            );
            let is_apart = one.app_of_the_set().is_none();
            waits && is_apart && ![LOCK, BUILD].contains(&one.difference.key.as_str())
        })
    }
}

/// Why a job didn't work. `None` if it did, or if somebody stopped it.
fn failed(job: Job) -> Option<Failed> {
    (job.state == JobState::Failed).then(|| Failed {
        code: job.code.unwrap_or_default(),
        text: job.error.unwrap_or_else(|| "Nobody said why.".into()),
    })
}

// Doing something.

impl Model {
    /// Looks for updates now.
    pub fn look(&mut self) {
        if self.can_look() {
            (self.look_failed, self.update_failed) = (None, None);
            self.finished = false;
            self.looking = Some(None);
            self.work.ask(Ask::LookForUpdates);
        }
    }

    pub fn press(&mut self, button: Button) {
        if !self.phase_buttons().contains(&button) {
            return;
        }
        match button {
            Button::Install | Button::TryAgain if self.phase() != Phase::BuildFailed => {
                self.install();
            }
            Button::Finish | Button::TryAgain | Button::Install => {
                let others = self.others().map(|other| other.difference.key.clone());
                self.goes_on = Some(others.collect());
                self.arrived = true;
                match self.work.going(LOCK) {
                    Some(Going::Built { .. }) => self.go_on(),
                    _ => self.work.build(),
                }
            }
            Button::Stop => self.stop(),
            Button::LookAgain => self.look(),
            Button::AskAgain => self.work.try_service_again(),
            Button::Undo => self.undo(),
            Button::Restart => self.work.ask(Ask::AtRisk),
            // The window goes away.
            Button::Later | Button::Close => {}
        }
    }

    pub fn follow(&mut self, link: Link) {
        match link {
            Link::Compile if self.phase() == Phase::Unfinished => self.install(),
            Link::Compile => {}
            Link::Storage => {
                let place = "doma:settings/storage".into();
                self.work.ask(Ask::OpenAt("settings".into(), place));
            }
        }
    }

    fn install(&mut self) {
        match self.work.visiting().is_some() {
            true => self.keep_first = true,
            false => self.take(),
        }
    }

    fn take(&mut self) {
        let others = self.others().map(|other| other.difference.key.clone());
        let others: Vec<String> = others.collect();
        self.taking = true;
        self.update_failed = None;
        self.wanted_apps.clear();
        if let Some(updates) = &self.updates {
            self.taken.clone_from(&updates.list);
        }
        self.goes_on = Some(others.clone());
        self.work.begin(LOCK, GETTING, Ask::Install(others), false);
    }

    /// While the new versions are being downloaded and tried out. Nothing has changed by then.
    fn stop(&mut self) {
        if let Some(job) = self.update.as_ref().filter(|_| !self.stopping) {
            self.stopping = true;
            self.work.ask(Ask::Cancel(job.id.clone()));
        }
    }

    /// Takes a failed update back out of the profile. Once it is committed, the way back leads through History.
    fn undo(&mut self) {
        if self.work.is_uncommitted(LOCK) {
            self.arrived = false;
            self.work.undo(LOCK, Ask::State);
        } else {
            self.open_history();
        }
    }

    pub fn open_history(&mut self) {
        self.work.ask(Ask::Open("history".into()));
    }

    /// The page with everything that is new. The service has made its address, so it leads to no other place than the
    /// repository that Doma comes from.
    pub fn open_page(&mut self) {
        let news = self
            .updates
            .as_ref()
            .and_then(|updates| updates.news.as_ref());
        if let Some(page) = news.and_then(|news| news.page.clone())
            && page.starts_with("https://")
        {
            self.work.ask(Ask::OpenPage(page));
        }
    }

    pub fn fold(&mut self) {
        self.choices.details = !self.choices.details;
    }

    pub fn has_details(&self) -> bool {
        self.choices.details
    }

    pub fn select(&mut self, row: usize) {
        self.selected = self.shown().get(row).map(|update| update.name.clone());
    }

    pub fn selected(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.row_of(selected)
    }

    /// Where an update is in the list. Also for tests, which look for rows that are out of sight.
    pub fn row_of(&self, name: &str) -> Option<usize> {
        self.shown().iter().position(|update| update.name == name)
    }

    /// The question that comes first during a visit: the message of the version, if it is open.
    pub fn question(&self) -> Option<&str> {
        self.work.visiting().filter(|_| self.keep_first)
    }

    pub fn dismiss(&mut self) {
        self.keep_first = false;
    }

    pub fn keep_version(&mut self) {
        if self.question().is_some() && self.work.is_free() {
            self.keep_first = false;
            self.work
                .begin(LOCK, "Keeping this version", Ask::KeepVersion, false);
        }
    }

    /// Something to answer before a restart, or bad news.
    pub fn alert(&self) -> Option<&Alert> {
        self.alert.as_ref()
    }

    /// A button in there, by its ID. Anything else only closes it.
    pub fn answer(&mut self, id: &str) {
        let choice = self.alert.take().and_then(|alert| alert.choice(id));
        match choice {
            Some(Choice::Restart) => self.work.ask(Ask::Leave("restart".into())),
            Some(Choice::RestartAnyway) => self.work.ask(Ask::Leave("restart-anyway".into())),
            Some(Choice::ShowStorage) => self.follow(Link::Storage),
            Some(Choice::ShowInFiles) => self.work.ask(Ask::Open("explorer".into())),
            _ => {}
        }
    }

    /// The next step of a restart. Your changes and History ask the same questions.
    fn restarting(&mut self, call: Call, reply: Result<Answer, Trouble>) {
        let reply = reply.map_err(|trouble| {
            let code = match trouble.kind {
                Kind::Refused => Code::Refused,
                Kind::Gone | Kind::Late => Code::Unavailable,
                Kind::Unsupported | Kind::NotFound => Code::Failed,
            };
            Failure::new(code, trouble.text)
        });
        match go_on_restarting(&call, &reply, &mut None) {
            Some(Next::Restart) => self.work.ask(Ask::Leave("restart".into())),
            Some(Next::Ask(alert)) => self.alert = Some(alert),
            None => {}
        }
    }
}

// What there is to see.

impl Model {
    /// On their way into the system, or waiting to be taken.
    fn shown(&self) -> &[Update] {
        match &self.updates {
            Some(updates) if !updates.list.is_empty() && !self.finished => &updates.list,
            _ => &self.taken,
        }
    }

    pub fn phase(&self) -> Phase {
        if self.folder_restart {
            return Phase::Restart;
        }
        if self.finished {
            return Phase::Done;
        }
        if self.work.service_trouble().is_some() {
            // The service is a part of Doma, so it is replaced as well, and comes back in a moment.
            return match self.arrived {
                true => Phase::Installing,
                false => Phase::Trouble,
            };
        }
        if let Some(update) = &self.update {
            return match update.text.starts_with("Downloading") {
                true => Phase::Downloading,
                false => Phase::Installing,
            };
        }
        match self.work.going(LOCK) {
            Some(Going::Working { text, .. }) if text.starts_with("Downloading") => {
                return Phase::Downloading;
            }
            Some(Going::Working { .. }) => return Phase::Installing,
            Some(Going::Waiting | Going::Built { .. }) if self.goes_on.is_some() => {
                return Phase::Installing;
            }
            Some(Going::Waiting | Going::Built { .. }) => return Phase::Halfway,
            Some(Going::Failed { .. }) => return Phase::BuildFailed,
            Some(Going::Note(_)) => return Phase::Restart,
            None => {}
        }
        if self.looking.is_some() {
            return Phase::Looking;
        }
        let Some(updates) = &self.updates else {
            return match self.unknown {
                Some(_) => Phase::LookFailed,
                None => Phase::Starting,
            };
        };
        let is_here = updates.list.iter().any(|update| update.tested);
        match &self.look_failed {
            Some(failed) if failed.code == "not-reachable" && !is_here => return Phase::Offline,
            // What was found before can be had all the same.
            Some(_) if updates.list.is_empty() => return Phase::LookFailed,
            _ => {}
        }
        match &self.update_failed {
            // It is said by the service, for every window.
            Some(failed) if failed.code != "unfinished" => return Phase::Failed,
            _ => {}
        }
        match updates {
            updates if updates.list.is_empty() && updates.checked.is_none() => Phase::Starting,
            updates if updates.list.is_empty() => Phase::Nothing,
            updates if updates.compiles => Phase::Unfinished,
            updates if updates.trouble.is_some() => Phase::Failed,
            _ => Phase::Ready,
        }
    }

    fn phase_buttons(&self) -> Vec<Button> {
        match self.phase() {
            Phase::Ready => vec![Button::Install],
            Phase::Downloading | Phase::Installing => vec![Button::Stop],
            Phase::Halfway => vec![Button::Finish],
            Phase::Restart => vec![Button::Restart, Button::Later],
            Phase::Unfinished | Phase::Offline | Phase::LookFailed => vec![Button::LookAgain],
            Phase::Failed => vec![Button::TryAgain],
            Phase::BuildFailed => vec![Button::TryAgain, Button::Undo],
            Phase::Trouble => vec![Button::AskAgain],
            Phase::Starting | Phase::Looking | Phase::Done | Phase::Nothing => vec![Button::Close],
        }
    }

    fn can_look(&self) -> bool {
        let busy = self.looking.is_some() || self.update.is_some();
        self.work.is_there() && !busy && self.work.going(LOCK).is_none()
    }

    pub fn window(&self, now: &ZonedDateTime) -> Window {
        let phase = self.phase();
        let going = self.work.going(LOCK);
        let mut progress = match (phase, &self.update, &going) {
            (Phase::Looking, ..) => {
                let job = self.looking.as_ref().and_then(Option::as_ref);
                Some(job.and_then(|job| job.percent))
            }
            (Phase::Downloading | Phase::Installing, Some(update), _) => Some(update.percent),
            (
                Phase::Downloading | Phase::Installing,
                None,
                Some(Going::Working { percent, .. }),
            ) => Some(*percent),
            (Phase::Installing, ..) => Some(None),
            _ => None,
        };
        let is_full = self.is_full();
        if phase == Phase::Downloading {
            progress = progress.filter(Option::is_some);
        }
        let mut title = self.title(phase);
        if phase == Phase::Installing
            && !self.stopping
            && self
                .update
                .as_ref()
                .map(|job| &job.text)
                .or(match &going {
                    Some(Going::Working { text, .. }) => Some(text),
                    _ => None,
                })
                .is_some_and(|text| text.starts_with("Compiling Doma"))
        {
            title = "Building Doma".into();
            progress = progress.filter(Option::is_some);
        }
        Window {
            phase,
            sign: match phase {
                Phase::Done | Phase::Nothing => Sign::Good,
                Phase::Restart => Sign::Restart,
                Phase::Offline | Phase::Unfinished | Phase::Trouble => Sign::Warning,
                Phase::LookFailed | Phase::Failed | Phase::BuildFailed => Sign::Error,
                _ => Sign::Doma,
            },
            title,
            progress,
            under: self.under(phase, going),
            link: match phase {
                Phase::Unfinished => Some(Link::Compile),
                Phase::Failed if is_full => Some(Link::Storage),
                _ => None,
            },
            news: self.news(phase),
            buttons: self.phase_buttons(),
            can_stop: self.update.is_some() && !self.stopping,
            rows: match phase {
                Phase::Starting | Phase::Looking | Phase::Trouble | Phase::Nothing => Vec::new(),
                _ => self.shown().iter().map(line).collect(),
            },
            looked: self.looked(phase, now),
            can_look: self.can_look(),
            origin: self.origin(),
        }
    }

    fn is_full(&self) -> bool {
        let failed = self.update_failed.as_ref();
        failed.is_some_and(|failed| failed.code == "disk-full")
    }

    fn title(&self, phase: Phase) -> String {
        let code = self.update_failed.as_ref().map(|failed| &*failed.code);
        match phase {
            Phase::Starting => "Doma Update".into(),
            Phase::Trouble => "Doma can't be updated now".into(),
            Phase::Looking => "Looking for updates".into(),
            Phase::Ready => match self.shown().len() {
                1 => "1 update is ready".into(),
                n => format!("{} updates are ready", number(n)),
            },
            Phase::Unfinished => "The new Doma isn't finished yet".into(),
            Phase::Downloading => "Downloading updates".into(),
            Phase::Installing => "Installing the updates".into(),
            Phase::Halfway => "One step is left".into(),
            Phase::Restart => "Restart to finish".into(),
            Phase::Done => "The updates are installed".into(),
            Phase::Nothing => "Doma is up to date".into(),
            Phase::Offline => "There is no network".into(),
            Phase::LookFailed => "Doma can't say what is new".into(),
            Phase::Failed => match code {
                Some("not-reachable") => "The download broke off".into(),
                Some("disk-full") => "The disk is full".into(),
                Some("not-together") | None => "The new versions don't work together yet".into(),
                Some(_) => "The update didn't work".into(),
            },
            Phase::BuildFailed => "The update didn't work".into(),
        }
    }

    /// What that means for somebody, and what happens next.
    fn under(&self, phase: Phase, going: Option<Going>) -> Vec<String> {
        let updates = self.updates.as_ref();
        let one = |text: &str| vec![text.to_owned()];
        match phase {
            Phase::Starting => Vec::new(),
            Phase::Trouble => one(self.work.service_trouble().unwrap_or_default()),
            Phase::Looking => {
                let job = self.looking.as_ref().and_then(Option::as_ref);
                let doing = job.map(|job| &*job.text).filter(|text| !text.is_empty());
                vec![
                    format!("{}.", doing.unwrap_or("Asking what is new")),
                    "This only asks, and downloads nothing.".into(),
                ]
            }
            Phase::Ready => {
                let updates = updates.cloned().unwrap_or_default();
                let is_system = !updates.list.iter().all(is_from_flathub);
                [
                    Some(how_much(&updates)),
                    fixes(&updates),
                    is_system.then(|| the_end(&updates)),
                    self.also().filter(|_| is_system),
                ]
                .into_iter()
                .flatten()
                .chain(updates.notes)
                .collect()
            }
            Phase::Unfinished => {
                let mut lines = one(
                    "Its programs aren't uploaded yet. Look again later, or compile it on this computer, which takes long.",
                );
                lines.extend(self.has_new_apps().then(|| NEW_APPS.to_owned()));
                lines
            }
            Phase::Downloading | Phase::Installing => self.on_the_way(going),
            Phase::Halfway => {
                let restart = match &going {
                    Some(Going::Built { restart, .. }) => restart.clone(),
                    _ => None,
                };
                let what = "The new versions are in your profile, and wait to take effect.";
                [Some(what.into()), restart, self.also()]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            Phase::Restart => match going {
                Some(Going::Note(text)) if text.contains("sign in") => vec![text],
                _ => one("Everything is ready, and takes effect with the next restart."),
            },
            Phase::Done => {
                let signs_in = self.work.pending("session").is_some();
                let mut lines = one(match signs_in {
                    true => {
                        "Nothing was closed. The last part of it comes the next time you sign in."
                    }
                    false => "Nothing was closed. Apps are new when you open them again.",
                });
                lines.extend(self.notes());
                lines
            }
            Phase::Nothing if updates.is_some_and(|updates| updates.from_folder) => {
                let mut lines = one("Doma matches the source in its folder.");
                lines.extend(self.notes());
                lines
            }
            // Nobody knows whether it is the newest version of every app.
            Phase::Nothing if !self.notes().is_empty() => {
                let mut lines = one("Nothing newer was found.");
                lines.extend(self.notes());
                lines
            }
            Phase::Nothing => {
                let build = self
                    .work
                    .state()
                    .map(|state| Origin::of(&state.setup.build));
                vec![match build {
                    Some(Origin::Release(version)) => {
                        format!("You have Doma {version} and the newest version of every app.")
                    }
                    _ => "You have the newest Doma and the newest version of every app.".into(),
                }]
            }
            Phase::Offline => one("Connect, then look again."),
            Phase::LookFailed => {
                let failed = self.look_failed.as_ref().map(|failed| &failed.text);
                vec![tidy(
                    failed.or(self.unknown.as_ref()).map_or("", |text| text),
                )]
            }
            Phase::Failed => {
                let failed = self.update_failed.as_ref();
                let told = updates.and_then(|updates| updates.trouble.as_ref());
                match failed.map(|failed| &*failed.code) {
                    Some("not-reachable") => {
                        let left = updates.and_then(|updates| updates.download);
                        vec![match left {
                            Some(left) => format!(
                                "Nothing has changed. What has arrived is kept, {} are left.",
                                size(left)
                            ),
                            None => "Nothing has changed, and what has arrived is kept.".into(),
                        }]
                    }
                    Some("disk-full") => {
                        one("Nothing has changed. Make room for the new versions, then try again.")
                    }
                    Some("not-together") | None => {
                        let why = told.or(failed.map(|failed| &failed.text));
                        let why = why.map(|why| tidy(why.trim_start_matches(TOGETHER)));
                        let change = match self.has_new_apps() {
                            true => format!("{NEW_APPS} Nothing else has changed."),
                            false => "Nothing has changed.".into(),
                        };
                        [why, Some(change)].into_iter().flatten().collect()
                    }
                    Some(_) => vec![tidy(failed.map_or("", |failed| &failed.text))],
                }
            }
            Phase::BuildFailed => match going {
                Some(Going::Failed { text, .. }) => vec![tidy(&text)],
                _ => Vec::new(),
            },
        }
    }

    /// What the service has to say besides, such as that Flathub didn't answer.
    fn notes(&self) -> Vec<String> {
        let updates = self.updates.as_ref();
        updates.map_or_else(Vec::new, |updates| updates.notes.clone())
    }

    /// The apps from Flathub have come, although the system hasn't.
    fn has_new_apps(&self) -> bool {
        let Some(updates) = &self.updates else {
            return false;
        };
        let is_left = |name: &String| updates.list.iter().any(|update| update.name == *name);
        self.wanted_apps.iter().any(|name| !is_left(name))
    }

    fn on_the_way(&self, going: Option<Going>) -> Vec<String> {
        let Some(update) = &self.update else {
            // Nobody can stop it from here on.
            const SWITCHING: &str = "Switching to the new versions. Your windows stay open.";
            let text = match &going {
                _ if self.arrived && self.work.service_trouble().is_some() => SWITCHING,
                Some(Going::Working { text, .. }) if text == "Activating" => SWITCHING,
                Some(Going::Working { text, .. })
                    if text.starts_with("Downloading") || text.starts_with("Compiling Doma") =>
                {
                    return progress_lines(text);
                }
                Some(Going::Working { text, .. }) if text != GETTING => {
                    return vec![format!("{text}.")];
                }
                _ => "Beginning.",
            };
            return vec![text.into()];
        };
        if self.stopping {
            return vec!["Stopping.".into()];
        }
        let mut lines = progress_lines(&update.text);
        lines.push(CLOSE_DURING_WORK.into());
        lines
    }

    /// Changes of the owner that aren't active yet take effect together with the new versions.
    fn also(&self) -> Option<String> {
        let others = self.others().map(|other| &*other.difference.text);
        let others: Vec<&str> = others.collect();
        (!others.is_empty()).then(|| {
            format!(
                "Your other changes take effect with it: {}.",
                others.join(", ")
            )
        })
    }

    fn news(&self, phase: Phase) -> Option<Fresh> {
        let is_about_doma = match phase {
            Phase::Ready | Phase::Downloading | Phase::Installing | Phase::Restart => true,
            Phase::Unfinished | Phase::Done => true,
            // It is what there was last.
            Phase::Nothing => return self.fresh(),
            _ => false,
        };
        let has_doma = self.shown().iter().any(|update| update.name == "doma");
        self.fresh().filter(|_| is_about_doma && has_doma)
    }

    fn fresh(&self) -> Option<Fresh> {
        let news = self.updates.as_ref()?.news.as_ref()?;
        (!news.lines.is_empty()).then(|| Fresh {
            title: match &news.version {
                Some(version) => format!("New in Doma {version}"),
                None => "New in Doma".into(),
            },
            lines: news.lines.clone(),
            more: match news.more {
                Some(0) => None,
                Some(more) => Some(format!("and {} more", number(more as usize))),
                None => Some("and more".into()),
            },
            has_page: news.page.is_some(),
        })
    }

    fn looked(&self, phase: Phase, now: &ZonedDateTime) -> String {
        if phase == Phase::Looking {
            return "Looking now".into();
        }
        let checked = self
            .updates
            .as_ref()
            .and_then(|updates| updates.checked.as_deref());
        match checked.and_then(|checked| when(checked, now)) {
            Some(when) => format!("Checked {when}"),
            None if self.updates.is_some() => "Not checked yet".into(),
            None => String::new(),
        }
    }

    /// Where Doma comes from, short enough for the status bar.
    fn origin(&self) -> String {
        if self
            .updates
            .as_ref()
            .is_some_and(|updates| updates.from_folder)
        {
            return "A folder on this computer".into();
        }
        let Some(state) = self.work.state() else {
            return String::new();
        };
        match Origin::of(&state.setup.build) {
            Origin::Release(_) => "Official releases".into(),
            origin @ Origin::Repository { .. } => {
                let is_official = origin.is_official();
                let Origin::Repository { address, at } = &origin else {
                    return String::new();
                };
                let name = shorten(repository_name(address), 32);
                match (is_official, at) {
                    (true, At::Default) => "The main branch".into(),
                    (true, At::Branch(branch)) if branch == "main" => "The main branch".into(),
                    (true, At::Branch(branch)) => format!("Branch {}", shorten(branch, 24)),
                    (true, At::Release(_)) => "Official releases".into(),
                    (true, At::Commit(_)) => "One commit".into(),
                    (false, _) => name,
                }
            }
            Origin::Folder(_) => "A folder on this computer".into(),
        }
    }
}

/// The service also talks to older windows, which display the whole sentence at once.
pub(crate) fn progress_lines(message: &str) -> Vec<String> {
    if let Some(build) = message.strip_prefix("Compiling Doma") {
        return build
            .trim_start_matches(". ")
            .trim_end_matches('.')
            .splitn(2, ". ")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }
    let how_far = message.strip_prefix("Downloading, ").unwrap_or(message);
    match how_far.split_once(". Downloading ") {
        Some((bytes, package)) => vec![bytes.to_owned(), format!("Downloading {package}")],
        None => vec![how_far.to_owned()],
    }
}

/// How the service begins the sentence about versions that don't work together. The title says that already.
const TOGETHER: &str = "The new versions don't work together yet. ";

fn is_from_flathub(update: &Update) -> bool {
    update.name.starts_with(FLATHUB)
}

const NEW_APPS: &str = "The apps from Flathub are new.";

/// How much there is to download, as exactly as anybody knows.
fn how_much(updates: &Updates) -> String {
    if updates.from_folder
        && let Some(doma) = updates.list.iter().find(|update| update.name == "doma")
    {
        return doma.text.clone().unwrap_or_else(|| {
            "Doma has changed in its folder. Install compiles it using your build server.".into()
        });
    }
    let kept = updates.kept.map(size);
    match (updates.download, updates.at_least) {
        _ if updates.list.iter().any(|update| update.tested) => {
            match updates.list.iter().any(is_from_flathub) {
                true => "Only the apps from Flathub are left to download.".into(),
                false => "Everything is downloaded already.".into(),
            }
        }
        (Some(all), _) => match kept {
            Some(kept) => format!(
                "About {} to download. The other {kept} are here already.",
                size(all)
            ),
            None => format!("About {} to download.", size(all)),
        },
        (None, Some(least)) => format!(
            "More than {} to download. The exact size shows once it begins.",
            size(least)
        ),
        (None, None) => "How much there is to download shows once it begins.".into(),
    }
}

fn fixes(updates: &Updates) -> Option<String> {
    let fixes = updates.list.iter().filter(|update| update.security);
    match fixes.count() {
        0 => None,
        1 if updates.list.len() == 1 => Some("It is a security fix.".into()),
        1 => Some("1 of them is a security fix.".into()),
        n => Some(format!("{} of them are security fixes.", number(n))),
    }
}

/// How it will end, said before anything begins, and never more than is known.
fn the_end(updates: &Updates) -> String {
    let why = updates.restart.as_deref();
    match why.and_then(|why| why.strip_prefix("It needs a restart")) {
        Some(why) => format!("A restart is needed at the end{why}"),
        None => "A restart may be needed at the end.".into(),
    }
}

/// What didn't work, as one or two sentences.
fn tidy(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut text = shorten(&words.join(" "), REASON);
    if !text.is_empty() && !text.ends_with(['.', '!', '?', '\u{2026}']) {
        text.push('.');
    }
    text
}

fn line(update: &Update) -> Line {
    let kind = match (update.security, update.elsewhere) {
        (true, _) => "Security fix",
        (_, true) => "Not on this computer",
        _ => "New version",
    };
    Line {
        name: update.name.clone(),
        title: match update.title.is_empty() {
            true => update.name.clone(),
            false => update.title.clone(),
        },
        versions: format!("{} \u{2192} {}", update.from, update.to),
        size: update.download.map(size).unwrap_or_default(),
        about: match &update.text {
            Some(text) if update.security => format!("{kind}. {text}"),
            Some(text) => text.clone(),
            None => format!("{kind}."),
        },
    }
}

/// `today at 13:30`, `yesterday at 13:30`, `on Monday at 13:30` or `on 12 December`, seen from now.
pub fn when(time: &str, now: &ZonedDateTime) -> Option<String> {
    let time: Timestamp = time.parse().ok()?;
    let time = time.to_zoned_datetime(now.time_zone().clone());
    let days = now.date().since(time.date()).ok()?.get_days();
    Some(match days {
        // A clock that was wrong for a while says "tomorrow".
        ..=0 => format!("today at {}", time.strftime("%H:%M")),
        1 => format!("yesterday at {}", time.strftime("%H:%M")),
        2..=6 => format!("on {}", time.strftime("%A at %H:%M")),
        _ if time.year() == now.year() => format!("on {}", time.strftime("%-d %B")),
        _ => format!("on {}", time.strftime("%-d %B %Y")),
    })
}
