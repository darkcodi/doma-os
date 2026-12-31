//! The logic of System Properties, without a window.
//!
//! [`About::act`] is what a person does, [`About::answer`] and [`About::news`] what the service says. Neither waits. What
//! has to be asked is in [`About::take_asks`]. Doma Update handles changing the running build.
//! A restore from a repository always shows what will change first.
//! The snapshot that was opened is the one that is used. Nothing here ever reads the address a second time.

mod origin;
mod review;

pub use origin::*;
pub use review::*;

use crate::ask::{Answer, Ask, Asked, Code, Desk, Failure, Load, News, Reply, Ticket};
use crate::words::{self, place, plain};
use doma_bus::types::{Job, JobState, Opened, Sources, Status, Unchecked};
use doma_profile::{Change, Setup, is_official_build};
use serde::{Deserialize, Serialize};

/// One of the reviews that are open. Stays the same for as long as it is.
pub type Key = usize;

/// Where Control Panel makes a recovery key, and where one is typed in on a computer that can't open anything yet.
const RECOVERY_KEY: &str = "doma:settings/users/recovery-key";
/// Names of others are cut, or they could push everything else out of a sentence.
const LONGEST: usize = 40;

fn short(name: &str) -> String {
    let name = plain(name.trim());
    if name.chars().count() <= LONGEST {
        return name;
    }
    let start: String = name.chars().take(LONGEST - 1).collect();
    format!("{}…", start.trim_end())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// Show the same Doma Update window as the Start menu.
    Updates,
    TryAgain,
    CloseAbout,
    /// One of the tabs of System Properties.
    Show(Tab),
    /// Another name for this computer is being typed, or given up again.
    TypeName(String),
    ForgetName,
    /// **Change** beside the name of the computer.
    Rename,
    /// **Device Manager…**
    Devices,
    /// **History…**
    History,
    /// **Recovery key…**
    RecoveryKey,
    /// **Event Viewer…**
    Events,

    /// The address of the owner's repository.
    Address(String),
    Go,
    /// Which of the computers in a profile.
    Computer(String),
    CloseSource,

    /// The click that makes it so.
    UseNow(Key),
    ShowChanges(Key),
    CloseUse(Key),
}

/// The tabs of System Properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    General,
    Name,
    Hardware,
    Advanced,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::General, Tab::Name, Tab::Hardware, Tab::Advanced];

    /// What it is called in an address and in what is saved: `doma:system/hardware`.
    pub fn key(self) -> &'static str {
        match self {
            Tab::General => "general",
            Tab::Name => "name",
            Tab::Hardware => "hardware",
            Tab::Advanced => "advanced",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Name => "Computer name",
            Tab::Hardware => "Hardware",
            Tab::Advanced => "Advanced",
        }
    }
    pub fn named(key: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|tab| tab.key() == key)
    }
}

/// The window **Restore your setup**.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceDialog {
    pub address: String,
    pub step: SourceStep,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum SourceStep {
    #[default]
    Typing,
    Reading,
    /// The profile holds several computers, and a desktop is the setup of one.
    Which {
        computers: Vec<String>,
        chosen: Option<String>,
    },
    Failed(Failure),
}

impl SourceDialog {
    pub fn can_go(&self) -> bool {
        match &self.step {
            SourceStep::Reading => false,
            SourceStep::Which { chosen, .. } => chosen.is_some(),
            _ => !self.address.trim().is_empty(),
        }
    }
}

/// What was opened, and what it would change here.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub key: Key,
    pub opened: Opened,
    pub state: UseState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseState {
    Reviewing,
    /// The job, once it is known.
    Working(Option<Job>),
    Done {
        needs_restart: bool,
        /// Strangers can read the repository that everything came from, so nothing gets pushed there.
        open_to_strangers: bool,
    },
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    Sources,
    Status,
    Setup,
    Open,
    /// Whether its build is an official release.
    Check(Key),
    /// This computer gets another name.
    Rename,
    Build,
    Job(String),
    Use(Key),
    Aside,
}

#[derive(Debug)]
pub struct About {
    desk: Desk<Why>,
    about_open: bool,
    /// The one in front.
    tab: Tab,
    name: Naming,
    sources: Load<Sources>,
    status: Status,
    setup: Option<Box<Setup>>,
    dialog: Option<SourceDialog>,
    reviews: Vec<Review>,
    next: Key,
    note: Option<Failure>,
}

/// What survives a restart of the app.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    about_closed: bool,
    /// By its key. Another version may have other tabs.
    tab: String,
    /// The address in the open dialog.
    address: Option<String>,
    /// A previous System Properties session could leave its source dialog open.
    #[serde(skip_serializing)]
    origin: Option<serde_json::Value>,
    reviews: Vec<SavedReview>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct SavedReview {
    /// Exactly what was opened: the address could lead to something else by now.
    opened: Opened,
    restores: bool,
    /// The job that makes it so.
    job: Option<String>,
}

/// Another name for this computer, as far as it is typed.
#[derive(Debug, Default)]
struct Naming {
    typed: Option<String>,
    problem: Option<String>,
    busy: bool,
}

impl About {
    /// `address` is what another program asked to open: `doma:sources?open=…`. Then only that window opens.
    pub fn new(saved: Option<Saved>, address: Option<String>) -> About {
        let saved = saved.unwrap_or_default();
        let mut about = About {
            desk: Desk::default(),
            about_open: !saved.about_closed && address.is_none(),
            tab: Tab::named(&saved.tab).unwrap_or_default(),
            name: Naming::default(),
            sources: Load::Loading,
            status: Status::default(),
            setup: None,
            dialog: None,
            reviews: Vec::new(),
            next: 1,
            note: None,
        };
        about.ask_all();
        let updates = saved.tab == "updates"
            || saved.origin.is_some()
            || saved.reviews.iter().any(|r| !r.restores);
        for saved in saved.reviews.into_iter().filter(|r| r.restores) {
            let key = about.add(saved.opened);
            if let Some(job) = saved.job {
                about.set_use(key, UseState::Working(Some(started(job.clone()))));
                about.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
        }
        if let Some(address) = address.or(saved.address) {
            about.show_dialog(address);
        } else if updates {
            about.act(Act::Updates);
        } else {
            about.about_open |= about.reviews.is_empty();
        }
        about
    }

    pub fn save(&self) -> Saved {
        let reviews = self.reviews.iter().map(|review| SavedReview {
            opened: review.opened.clone(),
            restores: true,
            job: match &review.state {
                UseState::Working(Some(job)) => Some(job.id.clone()),
                _ => None,
            },
        });
        Saved {
            about_closed: !self.about_open,
            tab: self.tab.key().into(),
            address: self.dialog.as_ref().map(|d| d.address.clone()),
            origin: None,
            reviews: reviews.collect(),
        }
    }

    /// Another program asks to open something while this one runs.
    pub fn open_address(&mut self, address: String) {
        self.show_dialog(address);
    }
    pub fn open_about(&mut self) {
        self.about_open = true;
    }
    pub fn open_at(&mut self, tab: Tab) {
        self.tab = tab;
        self.about_open = true;
    }

    fn ask_all(&mut self) {
        self.desk.ask_anew(Why::Sources, Ask::Sources);
        self.desk.ask_anew(Why::Status, Ask::Status);
        self.desk.ask_anew(Why::Setup, Ask::Setup);
    }

    // What the view shows

    pub fn is_about_open(&self) -> bool {
        self.about_open
    }
    /// The tab in front.
    pub fn tab(&self) -> Tab {
        self.tab
    }
    /// Whose computer it is, by the full name if the profile has one.
    pub fn owner(&self) -> String {
        let account = self.setup.as_ref().and_then(|setup| setup.account.as_ref());
        let name = account.map(|account| account.full_name.as_ref().unwrap_or(&account.name));
        name.map(|name| plain(name)).unwrap_or_default()
    }
    /// Nothing is open any more, so the app can end.
    pub fn is_over(&self) -> bool {
        !self.about_open
            && self.dialog.is_none()
            && self.reviews.is_empty()
            // The last words to the service still have to go out.
            && !self.desk.is_waiting(|why| *why == Why::Aside)
    }
    pub fn dialog(&self) -> Option<&SourceDialog> {
        self.dialog.as_ref()
    }
    pub fn reviews(&self) -> &[Review] {
        &self.reviews
    }
    pub fn review(&self, key: Key) -> Option<&Review> {
        self.reviews.iter().find(|review| review.key == key)
    }
    fn review_mut(&mut self, key: Key) -> Option<&mut Review> {
        self.reviews.iter_mut().find(|review| review.key == key)
    }
    pub fn computer(&self) -> Option<&str> {
        self.status.computer.as_deref()
    }
    pub fn trouble(&self) -> Option<&Failure> {
        self.sources.failure().or(self.note.as_ref())
    }

    /// The running version of the profile: its message, and its commit.
    pub fn profile(&self) -> (String, String) {
        match self.sources.ready() {
            Some(Sources {
                profile: Some(version),
                ..
            }) => (
                plain(&version.message),
                plain(words::short_revision(&version.id)),
            ),
            Some(_) => ("Not committed yet".into(), String::new()),
            None => (String::new(), String::new()),
        }
    }

    // Asking

    pub fn take_asks(&mut self) -> Vec<Asked> {
        self.desk.take()
    }

    /// There is one at a time, and whatever the one before was waiting for doesn't matter any more.
    fn close_dialogs(&mut self) {
        self.dialog = None;
        self.desk.forget(|why| *why == Why::Open);
    }

    fn show_dialog(&mut self, address: String) {
        self.close_dialogs();
        self.dialog = Some(SourceDialog {
            address,
            step: SourceStep::Typing,
        });
    }

    fn add(&mut self, opened: Opened) -> Key {
        let key = self.next;
        self.next += 1;
        self.reviews.push(Review {
            key,
            opened,
            state: UseState::Reviewing,
        });
        self.check_build(key);
        key
    }

    // The name of this computer

    /// What the field shows.
    pub fn typed_name(&self) -> &str {
        let typed = self.name.typed.as_deref();
        typed.or(self.computer()).unwrap_or_default()
    }

    /// Why the new name can't be used.
    pub fn name_problem(&self) -> Option<&str> {
        self.name.problem.as_deref()
    }

    pub fn can_rename(&self) -> bool {
        let typed = self.name.typed.as_deref();
        !self.name.busy && typed.is_some_and(|name| !name.trim().is_empty())
    }

    fn rename(&mut self) {
        let from = self.computer().map(str::to_owned);
        let (Some(from), true) = (from, self.can_rename()) else {
            return;
        };
        let to = self.typed_name().trim().to_owned();
        if let Err(problem) = doma_profile::check_computer_name(&to) {
            self.name.problem = Some(problem.message);
        } else if self.status.computers.contains(&to) && to != from {
            self.name.problem = Some(format!("{to} is in your setup already."));
        } else {
            self.name.busy = true;
            let change = Change::RenameComputer { from, to };
            self.desk.ask_anew(Why::Rename, Ask::Apply(vec![change]));
        }
    }

    // Acting

    pub fn act(&mut self, act: Act) {
        match act {
            Act::Updates => self.show("updates", None),
            Act::TryAgain => {
                self.note = None;
                self.sources = Load::Loading;
                self.ask_all();
            }
            Act::CloseAbout => {
                self.about_open = false;
                // The next time, it begins with the first one.
                self.tab = Tab::default();
            }
            Act::Show(tab) => self.tab = tab,
            Act::TypeName(name) => {
                self.name.problem = None;
                self.name.typed = Some(name).filter(|name| Some(&**name) != self.computer());
            }
            Act::Rename => self.rename(),
            Act::ForgetName => self.name = Naming::default(),
            Act::Devices => self.show("devices", None),
            Act::History => self.show("history", None),
            Act::RecoveryKey => self.show("settings", Some(RECOVERY_KEY.into())),
            Act::Events => self.show("events", None),

            Act::Address(address) => {
                if let Some(dialog) = &mut self.dialog
                    && dialog.address != address
                {
                    dialog.address = address;
                    dialog.step = SourceStep::Typing;
                    self.desk.forget(|why| *why == Why::Open);
                }
            }
            Act::Go => self.go(),
            Act::Computer(name) => {
                if let Some(SourceDialog {
                    step: SourceStep::Which { computers, chosen },
                    ..
                }) = &mut self.dialog
                    && computers.contains(&name)
                {
                    *chosen = Some(name);
                }
            }
            Act::CloseSource => self.close_dialogs(),
            Act::UseNow(key) => {
                if let Some(review) = self.review_mut(key)
                    && review.can_confirm()
                {
                    review.state = UseState::Working(None);
                    let ask = Ask::UseHere(review.opened.snapshot.clone());
                    self.desk.ask_anew(Why::Use(key), ask);
                }
            }
            Act::ShowChanges(_) => self.show("changes", None),
            // The service goes on by itself, and Your changes shows how far it is.
            Act::CloseUse(key) => self.reviews.retain(|review| review.key != key),
        }
    }

    fn show(&mut self, app: &str, what: Option<String>) {
        let ask = Ask::Show {
            app: app.into(),
            what: what.into_iter().collect(),
        };
        self.desk.ask(Why::Aside, ask);
    }

    fn go(&mut self) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if !dialog.can_go() {
            return;
        }
        let computer = match &dialog.step {
            SourceStep::Which { chosen, .. } => chosen.clone().unwrap_or_default(),
            _ => String::new(),
        };
        dialog.step = SourceStep::Reading;
        let ask = Ask::Open {
            source: dialog.address.trim().to_string(),
            computer,
            build: None,
        };
        self.desk.ask_anew(Why::Open, ask);
    }

    // Listening

    pub fn answer(&mut self, ticket: Ticket, reply: Reply) {
        let Some(why) = self.desk.answered(ticket) else {
            return;
        };
        match (why, reply) {
            (Why::Sources, Ok(Answer::Sources(sources))) => self.sources = Load::Ready(sources),
            (Why::Sources, reply) => {
                let failure = failure(reply);
                // An older service can't say it in one answer. The setup says at least which build it is.
                if failure.code != Code::Unknown {
                    self.sources = Load::Failed(failure);
                } else if let Some(setup) = &self.setup {
                    self.sources = Load::Ready(from_setup(setup));
                } else {
                    self.sources = Load::Failed(failure);
                }
            }
            (Why::Status, Ok(Answer::Status(status))) => self.new_status(*status),
            (Why::Setup, Ok(Answer::Setup(setup))) => {
                if self
                    .sources
                    .failure()
                    .is_some_and(|f| f.code == Code::Unknown)
                {
                    self.sources = Load::Ready(from_setup(&setup));
                }
                self.setup = Some(setup);
            }
            (Why::Status | Why::Setup, _) => {}

            (Why::Open, reply) => self.opened(reply),
            (Why::Check(key), reply) => self.checked_build(key, reply),
            (Why::Rename, Ok(_)) => {
                self.name = Naming::default();
                self.desk.ask_anew(Why::Status, Ask::Status);
                self.desk.ask_anew(Why::Build, Ask::Build);
            }
            (Why::Rename, Err(failure)) => {
                self.name.busy = false;
                // Whoever has said no knows why.
                self.name.problem = (failure.code != Code::Refused).then_some(failure.text);
            }
            (Why::Build, Ok(Answer::Name(job))) => {
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
            (Why::Build, reply) => self.note = Some(failure(reply)),

            (Why::Job(_), Ok(Answer::Job(job))) => self.moved(job),
            (Why::Job(id), Err(f)) if f.code == Code::NotFound => {
                self.lost_job(&id);
            }
            (Why::Job(_), _) => {}

            (Why::Use(key), Ok(Answer::Name(job))) => {
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job.clone()));
                self.set_use(key, UseState::Working(Some(started(job))));
            }
            (Why::Use(key), reply) => self.set_use(key, UseState::Failed(failure(reply))),
            (Why::Aside, Err(failure)) => {
                self.about_open = true;
                self.note = Some(failure);
            }
            (Why::Aside, Ok(_)) => {}
        }
    }

    fn new_status(&mut self, status: Status) {
        self.status = status;
    }

    fn opened(&mut self, reply: Reply) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        match reply {
            Ok(Answer::Opened(opened)) if opened.snapshot.is_empty() => {
                dialog.step = match opened.computers.is_empty() {
                    true => SourceStep::Failed(Failure::new(
                        Code::Failed,
                        "Doma’s service couldn’t read your profile, and didn’t say why.",
                    )),
                    false => SourceStep::Which {
                        computers: opened.computers,
                        chosen: None,
                    },
                };
            }
            Ok(Answer::Opened(opened)) => {
                self.dialog = None;
                self.add(*opened);
            }
            reply => dialog.step = SourceStep::Failed(failure(reply)),
        }
    }

    /// Asks whether its build is the official release that it is called. Nothing waits for the answer.
    fn check_build(&mut self, key: Key) {
        let Some(review) = self.review(key) else {
            return;
        };
        if review.opened.unchecked == Some(Unchecked::NotYet) {
            let ask = Ask::CheckBuild(review.opened.snapshot.clone());
            self.desk.ask_anew(Why::Check(key), ask);
        }
    }

    fn checked_build(&mut self, key: Key, reply: Reply) {
        // Without an answer, the review goes on saying that nobody has checked it.
        if let Ok(Answer::Opened(opened)) = reply
            && let Some(review) = self.review_mut(key)
            && review.opened.snapshot == opened.snapshot
        {
            review.opened = *opened;
        }
    }

    fn set_use(&mut self, key: Key, state: UseState) {
        if let Some(review) = self.review_mut(key) {
            review.state = state;
        }
    }

    /// The service came back and doesn't know this job any more.
    fn lost_job(&mut self, id: &str) {
        for review in &mut self.reviews {
            if matches!(&review.state, UseState::Working(Some(job)) if job.id == id) {
                review.state = UseState::Failed(Failure::new(
                    Code::Failed,
                    "Doma’s service stopped in between. Look at Your changes to see how far it came.",
                ));
            }
        }
    }

    /// A job moved on.
    fn moved(&mut self, job: Job) {
        if let Some(review) = self.reviews.iter_mut().find(
            |review| matches!(&review.state, UseState::Working(Some(ours)) if ours.id == job.id),
        ) {
            review.state = match job.state {
                JobState::Running | JobState::Waiting => UseState::Working(Some(job)),
                JobState::Done => {
                    let said = |key: &str| job.result.as_ref()?.get(key)?.as_bool();
                    UseState::Done {
                        needs_restart: said("needs-restart").unwrap_or(false),
                        open_to_strangers: said("pushes") == Some(false),
                    }
                }
                JobState::Cancelled => UseState::Reviewing,
                JobState::Failed => UseState::Failed(error(job)),
            };
        }
    }

    pub fn news(&mut self, news: News) {
        match news {
            News::Job(job) => {
                let id = job.id.clone();
                self.desk.forget(|why| *why == Why::Job(id.clone()));
                self.moved(*job);
            }
            News::Changed => self.ask_all(),
            News::StatusChanged => {
                self.desk.ask_anew(Why::Status, Ask::Status);
                self.desk.ask_anew(Why::Sources, Ask::Sources);
            }
            News::Gone => self.service_gone(),
            News::Back => {
                self.note = None;
                self.ask_all();
                // The service may have ended before it had an answer.
                let keys: Vec<Key> = self.reviews.iter().map(|review| review.key).collect();
                keys.into_iter().for_each(|key| self.check_build(key));
                let jobs = self
                    .reviews
                    .iter()
                    .filter_map(|review| match &review.state {
                        UseState::Working(Some(job)) => Some(job.id.clone()),
                        _ => None,
                    });
                for job in jobs.collect::<Vec<_>>() {
                    self.desk.ask_anew(Why::Job(job.clone()), Ask::Job(job));
                }
            }
        }
    }

    fn service_gone(&mut self) {
        for why in self.desk.give_up() {
            match why {
                Why::Open => {
                    if let Some(dialog) = &mut self.dialog {
                        dialog.step = SourceStep::Failed(Failure::gone());
                    } else {
                        self.note = Some(Failure::gone());
                    }
                }
                Why::Rename => {
                    self.name.busy = false;
                    self.name.problem = Some(Failure::gone().text);
                }
                Why::Use(key) => self.set_use(key, UseState::Failed(Failure::gone())),
                Why::Build => self.note = Some(Failure::gone()),
                // Asked again when it is back.
                Why::Sources
                | Why::Status
                | Why::Setup
                | Why::Job(_)
                | Why::Check(_)
                | Why::Aside => {}
            }
        }
    }
}

impl Review {
    pub fn can_confirm(&self) -> bool {
        matches!(self.state, UseState::Reviewing | UseState::Failed(_))
    }
}

fn started(id: String) -> Job {
    Job {
        id,
        kind: String::new(),
        about: None,
        state: JobState::Running,
        text: String::new(),
        percent: None,
        error: None,
        code: None,
        result: None,
    }
}

fn error(job: Job) -> Failure {
    let text = job.error.unwrap_or_else(|| "That didn’t work.".into());
    Failure::new(Code::Failed, plain(&text))
}

fn failure(reply: Reply) -> Failure {
    match reply {
        Err(failure) => failure,
        Ok(_) => Failure::new(Code::Failed, "Doma’s service answered something else."),
    }
}

fn from_setup(setup: &Setup) -> Sources {
    Sources {
        build: setup.build.clone(),
        official_build: is_official_build(&setup.build),
        build_revision: None,
        build_time: None,
        profile: None,
    }
}

/// `Official release 1.0`, or where the source is.
pub fn build_words(build: &str) -> String {
    if is_official_build(build) {
        format!("Official release {build}")
    } else if build.starts_with(['/', '~']) {
        plain(place(build))
    } else if build.contains(' ') {
        // The service has words of its own for a folder.
        plain(build)
    } else {
        words::address(build)
    }
}

#[cfg(test)]
mod tests;
