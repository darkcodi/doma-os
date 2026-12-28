//! The logic of System Properties, without a window.
//!
//! [`About::act`] is what a person does, [`About::answer`] and [`About::news`] what the service says. Neither waits. What
//! has to be asked is in [`About::take_asks`], what has to happen outside in [`About::take_effects`].
//!
//! Two things change this computer from here, and both show what they would change first: another Doma build, and on a computer
//! without a profile, everything from the owner's repository.
//!
//! ```text
//! where Doma comes from ──┐
//!                         ├──▶ what changes ──▶ done
//! address of the profile ─┘
//! ```
//!
//! The snapshot that was opened is the one that is used. Nothing here ever reads the address a second time.

mod origin;
mod review;

pub use origin::*;
pub use review::*;

use crate::ask::{Answer, Ask, Asked, Code, Desk, Failure, Load, News, Reply, Ticket};
use crate::chooser::{self, Chooser, Step};
use crate::offers::{self, Place};
use crate::words::{self, place, plain};
use doma_bus::types::{
    BuildsAt, Job, JobState, Opened, Pending, PendingState, Sources, Status, Unchecked, Updates,
};
use doma_profile::{Change, Computers, Setup, is_official_build};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One of the reviews that are open. Stays the same for as long as it is.
pub type Key = usize;

/// The locked versions, as the list of differences calls them.
const LOCK: &str = "lock";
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
    /// **Change…** at the Doma build.
    ChangeBuild,
    /// Puts a new build in place, once it is ready.
    Activate,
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

    /// Where Doma comes from.
    Source(Source),
    /// A line in the menu of branches.
    Branch(usize),
    Repository(String),
    /// The address of the repository is complete.
    RepositoryDone,
    Folder(String),
    Browse,
    UseSource,
    CloseOrigin,

    /// Looks for a newer version.
    Check,
    Update,
    /// Ends that, before anything has changed.
    StopUpdate,
    /// The menu of **Other versions…** opens.
    Versions,
    /// The build of one of them.
    Version(String),

    /// The click that makes it so.
    UseNow(Key),
    ShowChanges(Key),
    CloseUse(Key),

    Chooser(chooser::Act),
}

/// The tabs of System Properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    General,
    Name,
    Hardware,
    Updates,
    Advanced,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::General,
        Tab::Name,
        Tab::Hardware,
        Tab::Updates,
        Tab::Advanced,
    ];

    /// What it is called in an address and in what is saved: `doma:system/hardware`.
    pub fn key(self) -> &'static str {
        match self {
            Tab::General => "general",
            Tab::Name => "name",
            Tab::Hardware => "hardware",
            Tab::Updates => "updates",
            Tab::Advanced => "advanced",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Name => "Computer name",
            Tab::Hardware => "Hardware",
            Tab::Updates => "Updates",
            Tab::Advanced => "Advanced",
        }
    }
    pub fn named(key: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|tab| tab.key() == key)
    }
}

/// What has to happen outside of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Ask what there is of Doma, and answer with [`About::offered`].
    Ask(Ticket, offers::Ask),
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
    /// Everything from the owner's repository. Otherwise it is another Doma build for the profile of this computer.
    pub restores: bool,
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

/// The line below **Doma build** while another one is on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextBuild {
    pub text: String,
    /// That it needs a restart, and why.
    pub restart: Option<String>,
    pub percent: Option<u8>,
    pub can_activate: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    Sources,
    Status,
    Setup,
    Open,
    /// Whether its build is an official release.
    Check(Key),
    Apply,
    /// This computer gets another name.
    Rename,
    Build,
    Activate,
    Job(String),
    Use(Key),
    Folder,
    /// **Stop** beside the newer version.
    Stop,
    Aside,
}

#[derive(Debug)]
pub struct About {
    desk: Desk<Why>,
    effects: Vec<Effect>,
    about_open: bool,
    /// The one in front.
    tab: Tab,
    name: Naming,
    sources: Load<Sources>,
    updates: Load<Updates>,
    /// What repositories offer, as far as somebody wanted to know.
    offers: BTreeMap<Place, Load<BuildsAt>>,
    offers_open: BTreeMap<Ticket, offers::Ask>,
    next_offer: Ticket,
    /// Doma looks for a newer version.
    checking: bool,
    /// What the look is doing now.
    looking: Option<String>,
    /// The newer version is being downloaded, tried out and taken into the profile. Another window can have begun that.
    getting: Option<Job>,
    /// This one has begun it, and goes on with it afterwards.
    taking: bool,
    /// **Stop** was clicked, and it hasn't ended yet.
    stopping: bool,
    status: Status,
    setup: Option<Box<Setup>>,
    dialog: Option<SourceDialog>,
    /// Never at the same time as `dialog`.
    origin: Option<OriginDialog>,
    reviews: Vec<Review>,
    next: Key,
    /// For the folder with the source of a build.
    chooser: Option<Box<Chooser>>,
    working: Option<Job>,
    note: Option<Failure>,
    gone: bool,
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
    origin: Option<OriginDialog>,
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
            effects: Vec::new(),
            about_open: !saved.about_closed && address.is_none(),
            tab: Tab::named(&saved.tab).unwrap_or_default(),
            name: Naming::default(),
            sources: Load::Loading,
            updates: Load::Loading,
            offers: BTreeMap::new(),
            offers_open: BTreeMap::new(),
            next_offer: 1,
            checking: false,
            looking: None,
            getting: None,
            taking: false,
            stopping: false,
            status: Status::default(),
            setup: None,
            dialog: None,
            origin: None,
            reviews: Vec::new(),
            next: 1,
            chooser: None,
            working: None,
            note: None,
            gone: false,
        };
        about.ask_all();
        for saved in saved.reviews {
            let key = about.add(saved.opened, saved.restores);
            if let Some(job) = saved.job {
                about.set_use(key, UseState::Working(Some(started(job.clone()))));
                about.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
        }
        match (address.or(saved.address), saved.origin) {
            (Some(address), _) => about.show_dialog(address),
            (None, Some(origin)) => {
                about.origin = Some(origin);
                about.ask_there();
            }
            // Whoever closed the last window and opens the app again wants to see it.
            (None, None) => about.about_open |= about.reviews.is_empty(),
        }
        about
    }

    pub fn save(&self) -> Saved {
        let reviews = self.reviews.iter().map(|review| SavedReview {
            opened: review.opened.clone(),
            restores: review.restores,
            job: match &review.state {
                UseState::Working(Some(job)) => Some(job.id.clone()),
                _ => None,
            },
        });
        Saved {
            about_closed: !self.about_open,
            tab: self.tab.key().into(),
            address: self.dialog.as_ref().map(|d| d.address.clone()),
            origin: self.origin.clone(),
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
        self.ask_offers(offers::Ask::Updates);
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
            && self.origin.is_none()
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
    pub fn chooser(&self) -> Option<&Chooser> {
        self.chooser.as_deref()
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

    /// Another Doma. What was added to a branch only changes the locked versions.
    fn pending_build(&self) -> Option<&Pending> {
        let find = |key: &str| {
            let mut pending = self.status.pending.iter();
            pending.find(|p| p.difference.key == key)
        };
        find("build").or_else(|| find(LOCK))
    }

    /// The build that waits to be the running one.
    pub fn next_build(&self) -> Option<NextBuild> {
        let pending = self.pending_build()?;
        let wanted = self.setup.as_ref().map(|s| build_words(&s.build));
        let wanted = match pending.difference.key.as_str() {
            LOCK => "the update".into(),
            _ => wanted.unwrap_or_else(|| plain(&pending.difference.text)),
        };
        let activating = matches!(&self.working, Some(job) if job.kind == "activate");
        let compiling = self.working.as_ref().map(|job| job.text.as_str());
        let compiling = compiling.filter(|text| text.starts_with("Compiling Doma"));
        let (text, can_activate) = match pending.state {
            PendingState::Failed => {
                let error = pending.error.as_deref().unwrap_or("The build failed.");
                (plain(error), false)
            }
            _ if activating => (format!("Switching to {wanted}"), false),
            PendingState::Waiting => (format!("{wanted} waits to be built"), false),
            // Its finished programs aren't there. Whoever waits should know that this isn't a matter of minutes.
            PendingState::Building if compiling.is_some() => (plain(compiling?), false),
            PendingState::Building => (format!("Building {wanted}"), false),
            PendingState::Built => (format!("{wanted} is ready"), true),
            PendingState::NeedsRestart => (format!("{wanted} starts with the next restart"), false),
            PendingState::NeedsSignIn => (format!("{wanted} starts when you sign in again"), false),
        };
        let can_activate = can_activate && pending.snapshot.is_some();
        Some(NextBuild {
            restart: self.status.restart.clone().filter(|_| can_activate),
            // An address stays as it is.
            text: match text.strip_prefix("the ") {
                Some(rest) => format!("The {rest}"),
                None => text,
            },
            percent: self
                .working
                .as_ref()
                .filter(|_| pending.state == PendingState::Building || activating)
                .and_then(|job| job.percent),
            can_activate,
            failed: pending.state == PendingState::Failed,
        })
    }

    // Asking

    pub fn take_asks(&mut self) -> Vec<Asked> {
        self.desk.take()
    }
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// There is one at a time, and whatever the one before was waiting for doesn't matter any more.
    fn close_dialogs(&mut self) {
        self.dialog = None;
        self.origin = None;
        self.chooser = None;
        self.desk
            .forget(|why| matches!(why, Why::Open | Why::Apply));
    }

    fn show_dialog(&mut self, address: String) {
        self.close_dialogs();
        self.dialog = Some(SourceDialog {
            address,
            step: SourceStep::Typing,
        });
    }

    fn add(&mut self, opened: Opened, restores: bool) -> Key {
        let key = self.next;
        self.next += 1;
        self.reviews.push(Review {
            key,
            opened,
            restores,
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
            Act::ChangeBuild => self.show_origin(),
            Act::Activate => {
                let snapshot = self.pending_build().and_then(|p| p.snapshot.clone());
                if let (Some(snapshot), true) =
                    (snapshot, self.next_build().is_some_and(|b| b.can_activate))
                {
                    self.note = None;
                    self.desk.ask_anew(Why::Activate, Ask::Activate(snapshot));
                }
            }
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
            Act::Browse if self.origin.is_some() => {
                let what = chooser::What::There {
                    files: false,
                    folders: true,
                    many: false,
                };
                let chooser = Chooser::new("The source of a Doma build", "Open", what, "~");
                self.desk
                    .ask_anew(Why::Folder, Ask::Folder(chooser.folder.clone()));
                self.chooser = Some(Box::new(chooser));
            }
            Act::Browse => {}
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
            Act::CloseSource | Act::CloseOrigin => self.close_dialogs(),
            Act::Source(source) => self.choose_source(source),
            Act::Branch(at) => self.choose_branch(at),
            Act::Repository(text) => self.type_repository(text),
            Act::RepositoryDone => self.ask_there(),
            Act::Folder(text) => self.type_folder(text),
            Act::UseSource => self.use_source(),
            Act::Check => self.check(),
            Act::Update => self.update(),
            Act::StopUpdate => self.stop(),
            Act::Versions => self.look_for_versions(),
            Act::Version(build) => self.use_version(build),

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

            Act::Chooser(act) => {
                let Some(chooser) = &mut self.chooser else {
                    return;
                };
                match chooser.act(act) {
                    Step::Stay => {}
                    Step::Look => {
                        let folder = chooser.folder.clone();
                        self.desk.ask_anew(Why::Folder, Ask::Folder(folder));
                    }
                    Step::Cancelled => self.chooser = None,
                    Step::Chosen(paths) => {
                        self.chooser = None;
                        if let Some(path) = paths.into_iter().next() {
                            self.type_folder(path);
                        }
                    }
                }
            }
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
            (Why::Apply, Ok(_)) => {
                self.origin = None;
                self.desk.ask_anew(Why::Status, Ask::Status);
                self.desk.ask_anew(Why::Setup, Ask::Setup);
                self.desk.ask_anew(Why::Build, Ask::Build);
            }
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
            (Why::Apply, Err(failure)) => match &mut self.origin {
                Some(dialog) => dialog.step = OriginStep::Failed(failure),
                None => self.note = Some(failure),
            },
            (Why::Build | Why::Activate, Ok(Answer::Name(job))) => {
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
            (Why::Build | Why::Activate, reply) => self.note = Some(failure(reply)),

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
            (Why::Folder, reply) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.seen(match reply {
                        Ok(Answer::Entries(entries)) => Ok(entries),
                        reply => Err(failure(reply)),
                    });
                }
            }
            // It is over, or about to be. Its job says how.
            (Why::Stop, reply) => self.stopping &= reply.is_ok(),
            (Why::Aside, Err(failure)) => self.note = Some(failure),
            (Why::Aside, Ok(_)) => {}
        }
    }

    fn new_status(&mut self, status: Status) {
        self.status = status;
    }

    fn opened(&mut self, reply: Reply) {
        if let Some(dialog) = &mut self.origin {
            match reply {
                Ok(Answer::Opened(opened)) if !opened.snapshot.is_empty() => {
                    self.origin = None;
                    self.add(*opened, false);
                }
                reply => dialog.step = OriginStep::Failed(failure(reply)),
            }
            return;
        }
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
                self.add(*opened, true);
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
        if self.working.as_ref().is_some_and(|j| j.id == id) {
            self.working = None;
        }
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
        let over = !matches!(job.state, JobState::Running | JobState::Waiting);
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
            return;
        }
        if matches!(&*job.kind, "look-for-updates" | "update") {
            self.versions_moved(job);
        } else if job.kind == "build" || job.kind == "activate" {
            // An older one can still wait for apps, and has nothing to do with the system.
            if self
                .working
                .as_ref()
                .is_some_and(|w| begun(w) > begun(&job))
            {
                return;
            }
            if job.state == JobState::Failed {
                // A failed build is in the status, with its reason. Nobody else says why a switch failed.
                if job.kind == "activate" {
                    self.note = Some(error(job));
                }
                self.working = None;
            } else {
                self.working = (!over).then_some(job);
            }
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
                self.ask_offers(offers::Ask::Updates);
            }
            News::Gone => self.service_gone(),
            News::Back => {
                self.gone = false;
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
                let jobs = jobs.chain(self.working.as_ref().map(|j| j.id.clone()));
                for job in jobs.collect::<Vec<_>>() {
                    self.desk.ask_anew(Why::Job(job.clone()), Ask::Job(job));
                }
            }
        }
    }

    fn service_gone(&mut self) {
        self.gone = true;
        // Its jobs ended with it.
        self.checking = false;
        self.getting = None;
        self.taking = false;
        self.stopping = false;
        for why in self.desk.give_up() {
            match why {
                Why::Open | Why::Apply => {
                    if let Some(dialog) = &mut self.dialog {
                        dialog.step = SourceStep::Failed(Failure::gone());
                    } else if let Some(dialog) = &mut self.origin {
                        dialog.step = OriginStep::Failed(Failure::gone());
                    } else {
                        self.note = Some(Failure::gone());
                    }
                }
                Why::Rename => {
                    self.name.busy = false;
                    self.name.problem = Some(Failure::gone().text);
                }
                Why::Use(key) => self.set_use(key, UseState::Failed(Failure::gone())),
                Why::Build | Why::Activate => self.note = Some(Failure::gone()),
                // Asked again when it is back.
                Why::Sources
                | Why::Status
                | Why::Setup
                | Why::Job(_)
                | Why::Check(_)
                | Why::Folder
                | Why::Stop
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

/// Jobs are numbered in the order in which they start.
fn begun(job: &Job) -> Option<u64> {
    job.id.rsplit('-').next()?.parse().ok()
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
