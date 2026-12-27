//! The logic of System Properties, without a window.
//!
//! [`About::act`] is what a person does, [`About::answer`] and [`About::news`] what the service says. Neither waits. What
//! has to be asked is in [`About::take_asks`], what has to happen outside in [`About::take_effects`].
//!
//! One desktop of somebody else goes through these steps, each in a window or question of its own:
//!
//! ```text
//! address ──▶ which computer? ──▶ how it differs ──▶ preview ──▶ review ──▶ your own
//!                                       │               │
//!                                       └─ save a copy ─┴─▶ the files made inside
//! ```
//!
//! The snapshot that was opened is the one that is tried and used. Nothing here ever reads the address a second time, so
//! an author who changes the profile meanwhile changes nothing.

mod names;
mod origin;
mod review;

pub use names::*;
pub use origin::*;
pub use review::*;

use crate::offers::{self, Place};
use doma_bus::types::{
    BuildsAt, Job, JobState, Opened, Pending, PendingState, PreviewRunning, SharedFile, Sources,
    Status, Unchecked, Updates,
};
use doma_profile::{Change, Computers, FileRule, Setup, is_official_build};
use doma_share::ask::{Answer, Ask, Asked, Code, Desk, Failure, Load, News, Reply, Ticket};
use doma_share::chooser::{self, Chooser, Step};
use doma_share::words::{self, and_more, last, place, plain};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One of the desktops that are open. Stays the same for as long as it is.
pub type Key = usize;

/// The locked versions, as the list of differences calls them.
const LOCK: &str = "lock";

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// **Change…** at the Doma build.
    ChangeBuild,
    /// **Change…** at the profile, and **Open someone’s desktop…**
    ChangeProfile,
    Share,
    /// Puts a new build in place, once it is ready.
    Activate,
    TryAgain,
    CloseAbout,
    /// One of the tabs of System Properties.
    Show(Tab),
    /// **Change…** beside the name of the computer.
    Rename,
    /// **Device Manager…**
    Devices,

    Address(String),
    Browse,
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

    /// A file, a folder or a link was dropped on a window.
    Drop(String),

    /// The build that somebody's profile runs on: its own, or the one here.
    RunOn(Key, Build),
    Try(Key),
    /// **Save Profile As…**
    SaveAs(Key),
    /// **Use on This Machine…**
    Use(Key),
    CloseReview(Key),

    /// The close button of a preview.
    ClosePreview(Key),

    UseOn(Key, String, bool),
    /// The click that makes it so.
    UseNow(Key),
    ShowChanges(Key),
    CloseUse(Key),

    /// A button of the question in front, counted from the left.
    Answer(usize),
    /// Whether a file made inside a preview comes along.
    Take(String, bool),
    CloseQuestion,
    Chooser(chooser::Act),

    /// The wallpaper of an opened profile was drawn, or can't be.
    Pictured(Key, bool),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Build {
    /// The one the profile was made with.
    #[default]
    Theirs,
    Mine,
}

/// What has to happen outside of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Decode this picture in a process that can't reach anything, and answer with [`Act::Pictured`].
    Picture(Key, String),
    /// Ask what there is of Doma, and answer with [`About::offered`].
    Ask(Ticket, offers::Ask),
}

/// The window **Open a profile**.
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

/// A desktop that was opened, and everything that is going on with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Desktop {
    pub key: Key,
    pub whose: Whose,
    pub opened: Opened,
    /// The build it was made with. `opened.build` is the one it was put together with.
    pub made_with: String,
    pub on: Build,
    /// It is being put together with another build.
    pub changing: bool,
    pub picture: Load<()>,
    pub review: bool,
    pub preview: Option<Preview>,
    pub using: Option<Using>,
    /// What went wrong last, in the window of the review.
    pub trouble: Option<Failure>,
}

/// Somebody else's desktop, running in a window.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub job: Option<String>,
    pub state: PreviewState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreviewState {
    Starting {
        text: String,
        percent: Option<u8>,
    },
    Running(PreviewRunning),
    /// It crashed. Files made inside are still there.
    Stopped(Failure),
    /// Somebody shut it down from the inside. Files made inside are still there.
    Ended,
    /// Waiting for the service to come back.
    Unknown,
}

/// The window **Use on This Machine**, with the review.
#[derive(Debug, Clone, PartialEq)]
pub struct Using {
    /// All computers of the owner. Empty if there is only this one.
    pub computers: Vec<String>,
    pub chosen: BTreeSet<String>,
    pub state: UseState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseState {
    Reviewing,
    /// The job, once it is known.
    Working(Option<Job>),
    Done {
        needs_restart: bool,
    },
    Failed(Failure),
}

/// A question in front of everything else, as in the mock's small windows.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    /// The desktop it is about.
    pub key: Key,
    pub topic: Topic,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Topic {
    /// Save a copy, here?
    Save {
        folder: String,
        /// `None` while Doma looks for one that isn't taken.
        name: Option<String>,
        state: SaveState,
    },
    /// This makes it your own.
    Use,
    /// Files were made inside. What about them?
    Files {
        list: Load<Vec<(SharedFile, bool)>>,
        /// They are being copied.
        taking: bool,
        trouble: Option<Failure>,
    },
    /// Some files got another name.
    Renamed(String),
    Choosing(Box<Chooser>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SaveState {
    Asking,
    Saving,
    Failed(Failure),
}

/// A button of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// The end of its control ID: `alert.throw-away`.
    pub id: &'static str,
    pub text: &'static str,
    pub default: bool,
    pub enabled: bool,
}

/// What a question shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub icon: &'static str,
    pub title: &'static str,
    pub text: String,
    pub more: String,
    pub trouble: Option<String>,
    pub buttons: Vec<Button>,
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
    OtherBuild(Key, Build),
    /// Whether its build is an official release.
    Check(Key),
    Apply,
    Build,
    Activate,
    Job(String),
    Try(Key),
    Files(Key),
    Take(Key),
    Freeze(Key),
    Save(Key),
    Use(Key),
    Name,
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
    desktops: Vec<Desktop>,
    next: Key,
    question: Option<Question>,
    /// Behind the chooser: the question it was opened from. `None` if it is for the address.
    behind: Option<Box<Question>>,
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
    desktops: Vec<SavedDesktop>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct SavedDesktop {
    /// Exactly what was opened: the address could lead to something else by now.
    opened: Opened,
    made_with: String,
    on: Build,
    review: bool,
    /// The job of its preview.
    preview: Option<String>,
    using: bool,
    /// The job that makes it the owner's own.
    use_job: Option<String>,
}

/// How many entries of the owner a preview can read, and the first of their names.
fn readable(setup: &Setup) -> Vec<String> {
    let open = |rule: &FileRule| rule.include && !rule.encrypted;
    setup
        .files
        .iter()
        .filter(|(_, rule)| open(rule))
        .map(|(path, _)| plain(place(path)))
        .collect()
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
            desktops: Vec::new(),
            next: 1,
            question: None,
            behind: None,
            working: None,
            note: None,
            gone: false,
        };
        about.ask_all();
        for saved in saved.desktops {
            let key = about.add(saved.opened, saved.made_with);
            let desktop = &mut about.desktops[key - 1];
            desktop.on = saved.on;
            desktop.review = saved.review || (saved.preview.is_none() && !saved.using);
            if let Some(job) = saved.preview {
                desktop.preview = Some(Preview {
                    job: Some(job.clone()),
                    state: PreviewState::Unknown,
                });
                about.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
            if saved.using {
                about.start_using(key);
                if let Some(job) = saved.use_job {
                    about.set_use(key, UseState::Working(Some(started(job.clone()))));
                    about.desk.ask(Why::Job(job.clone()), Ask::Job(job));
                }
            }
        }
        match (address.or(saved.address), saved.origin) {
            (Some(address), _) => about.show_dialog(address),
            (None, Some(origin)) => {
                about.origin = Some(origin);
                about.ask_there();
            }
            // Whoever closed the last window and opens the app again wants to see it.
            (None, None) => about.about_open |= about.desktops.is_empty(),
        }
        about
    }

    pub fn save(&self) -> Saved {
        Saved {
            about_closed: !self.about_open,
            tab: self.tab.key().into(),
            address: self.dialog.as_ref().map(|d| d.address.clone()),
            origin: self.origin.clone(),
            desktops: self
                .desktops
                .iter()
                .map(|d| SavedDesktop {
                    opened: d.opened.clone(),
                    made_with: d.made_with.clone(),
                    on: d.on,
                    review: d.review,
                    preview: d.preview.as_ref().and_then(|p| p.job.clone()),
                    using: d.using.is_some(),
                    use_job: match &d.using {
                        Some(Using {
                            state: UseState::Working(Some(job)),
                            ..
                        }) => Some(job.id.clone()),
                        _ => None,
                    },
                })
                .collect(),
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
            && self.desktops.is_empty()
            && self.question.is_none()
            // The last words to the service still have to go out.
            && !self.desk.is_waiting(|why| *why == Why::Aside)
    }
    pub fn dialog(&self) -> Option<&SourceDialog> {
        self.dialog.as_ref()
    }
    pub fn desktops(&self) -> &[Desktop] {
        &self.desktops
    }
    pub fn desktop(&self, key: Key) -> Option<&Desktop> {
        self.desktops.iter().find(|d| d.key == key)
    }
    fn desktop_mut(&mut self, key: Key) -> Option<&mut Desktop> {
        self.desktops.iter_mut().find(|d| d.key == key)
    }
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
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

    /// "It can read a copy of studio-notes.txt and Projects, …"
    pub fn what_it_can_read(&self) -> String {
        let files = self.setup.as_deref().map(readable).unwrap_or_default();
        if files.is_empty() {
            "It can read none of your files.".into()
        } else {
            format!(
                "It can read a copy of {}, which you included without encryption.",
                and_more(&files, 2)
            )
        }
    }

    /// The build here, for "your Doma 1.0".
    pub fn my_build(&self) -> Option<&str> {
        self.sources.ready().map(|s| s.build.as_str())
    }

    /// Whether there is a choice of builds for this desktop.
    pub fn has_two_builds(&self, desktop: &Desktop) -> bool {
        self.my_build()
            .is_some_and(|mine| mine != desktop.made_with)
    }

    pub fn words(&self, question: &Question) -> Words {
        let desktop = self.desktop(question.key);
        let whose = desktop.map_or(&Whose::Nobody, |d| &d.whose);
        let button = |id, text, default, enabled| Button {
            id,
            text,
            default,
            enabled,
        };
        match &question.topic {
            Topic::Save {
                folder,
                name,
                state,
            } => {
                let changed = desktop.is_some_and(|d| d.is_running());
                let place = match name {
                    Some(name) => format!("{}/{}", place(folder), plain(name)),
                    None => place(folder).into(),
                };
                let ready = name.is_some() && *state != SaveState::Saving;
                Words {
                    icon: "toml",
                    title: "Save Profile As",
                    text: match changed {
                        true => format!("Save a copy of {}, with your changes.", whose.profile()),
                        false => format!("Save a copy of {}.", whose.profile()),
                    },
                    more: format!("It goes to {place}. Nothing is pushed or activated."),
                    trouble: match state {
                        SaveState::Failed(failure) => Some(plain(&failure.text)),
                        _ => None,
                    },
                    buttons: vec![
                        button("save", "Save", true, ready),
                        button("elsewhere", "Elsewhere…", false, ready),
                        button("cancel", "Cancel", false, true),
                    ],
                }
            }
            Topic::Use => Words {
                icon: "question",
                title: "Use on This Machine",
                text: format!("This makes {} your own.", whose.setup()),
                more: format!(
                    "{} Your files, hardware settings and passwords stay. It arrives as one change you can undo.",
                    desktop.map_or_else(String::new, |d| summary(&d.opened.differences))
                ),
                trouble: None,
                buttons: vec![
                    button("review", "Review…", false, true),
                    button("cancel", "Cancel", true, true),
                ],
            },
            Topic::Files {
                list,
                taking,
                trouble,
            } => {
                let over =
                    |p: &Preview| matches!(p.state, PreviewState::Stopped(_) | PreviewState::Ended);
                let running = desktop.is_some_and(|d| !d.preview.as_ref().is_some_and(over));
                let files = list.ready().map(Vec::as_slice).unwrap_or_default();
                let names: Vec<String> = files.iter().map(|(f, _)| plain(last(&f.path))).collect();
                let some = files.iter().any(|(_, take)| *take);
                let text = match (list, files.len()) {
                    (Load::Loading, _) => "Looking for files you made in this preview.".into(),
                    (Load::Failed(_), _) => {
                        "Doma can’t say which files you made in this preview.".into()
                    }
                    (_, 1) => format!("You made 1 file in this preview: {}", names[0]),
                    (_, n) => format!("You made {n} files in this preview"),
                };
                let take = match files.len() {
                    0 | 1 => "Take it with me",
                    _ => "Take them with me",
                };
                let can_throw_away = !taking && !list.is_loading();
                let mut buttons = vec![
                    button("take-it-with-me", take, true, !taking && some),
                    button("throw-away", "Throw away", false, can_throw_away),
                ];
                if running {
                    buttons.push(button("stay", "Stay", false, !taking));
                }
                let trouble = trouble.as_ref().or(list.failure());
                Words {
                    icon: "question",
                    title: "Close the preview",
                    text,
                    more: "Closing throws away everything you don’t take with you.".into(),
                    trouble: trouble.map(|f| plain(&f.text)),
                    buttons,
                }
            }
            Topic::Renamed(text) => Words {
                icon: "info",
                title: "Your files",
                text: text.clone(),
                more: "Files with these names were there already, and Doma never replaces one."
                    .into(),
                trouble: None,
                buttons: vec![button("ok", "OK", true, true)],
            },
            // It draws itself.
            Topic::Choosing(chooser) => Words {
                icon: "folder",
                title: "",
                text: chooser.title.clone(),
                more: String::new(),
                trouble: None,
                buttons: Vec::new(),
            },
        }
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

    fn add(&mut self, opened: Opened, made_with: String) -> Key {
        let key = self.next;
        self.next += 1;
        let picture = match &opened.wallpaper {
            Some(path) => {
                self.effects.push(Effect::Picture(key, path.clone()));
                Load::Loading
            }
            None => Load::Ready(()),
        };
        self.desktops.push(Desktop {
            key,
            whose: Whose::of(&opened),
            opened,
            made_with,
            on: Build::Theirs,
            changing: false,
            picture,
            review: true,
            preview: None,
            using: None,
            trouble: None,
        });
        self.check_build(key);
        key
    }

    /// A desktop without a window is closed.
    fn tidy(&mut self) {
        let asked = self.question.as_ref().map(|q| q.key);
        let behind = self.behind.as_ref().map(|q| q.key);
        self.desktops.retain(|d| {
            d.review
                || d.preview.is_some()
                || d.using.is_some()
                || asked == Some(d.key)
                || behind == Some(d.key)
        });
    }

    fn start_using(&mut self, key: Key) {
        let this = self.status.computer.clone();
        let several = self.status.computers.len() > 1;
        let computers = match several {
            true => self.status.computers.clone(),
            false => Vec::new(),
        };
        if let Some(desktop) = self.desktop_mut(key) {
            desktop.using = Some(Using {
                computers,
                chosen: this.into_iter().collect(),
                state: UseState::Reviewing,
            });
        }
    }

    // Acting

    pub fn act(&mut self, act: Act) {
        match act {
            Act::ChangeBuild => self.show_origin(),
            Act::ChangeProfile => self.show_dialog(String::new()),
            Act::Share => self.show("share", None),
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
            Act::Rename => self.show("settings", Some("doma:settings/computers/name".into())),
            Act::Devices => self.show("devices", None),

            Act::Address(address) => {
                if let Some(dialog) = &mut self.dialog
                    && dialog.address != address
                {
                    dialog.address = address;
                    dialog.step = SourceStep::Typing;
                    self.desk.forget(|why| *why == Why::Open);
                }
            }
            Act::Browse => {
                let title = match (&self.dialog, &self.origin) {
                    (Some(_), _) => "Open a profile",
                    (_, Some(_)) => "The source of a Doma build",
                    _ => return,
                };
                let what = chooser::What::There {
                    files: self.dialog.is_some(),
                    folders: true,
                    many: false,
                };
                self.browse(0, Chooser::new(title, "Open", what, "~"), None);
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
            Act::Drop(address) => {
                self.show_dialog(address);
                self.go();
            }

            Act::RunOn(key, build) => self.run_on(key, build),
            Act::Try(key) => self.start_preview(key),
            Act::SaveAs(key) => self.ask_where(key, "~/Documents".into()),
            Act::Use(key) => {
                if self.desktop(key).is_some_and(|d| !d.changing) {
                    self.question = Some(Question {
                        key,
                        topic: Topic::Use,
                    });
                }
            }
            Act::CloseReview(key) => {
                if let Some(desktop) = self.desktop_mut(key) {
                    desktop.review = false;
                }
                self.desk
                    .forget(|why| matches!(why, Why::OtherBuild(k, _) if *k == key));
                self.tidy();
            }
            Act::ClosePreview(key) => self.close_preview(key),

            Act::UseOn(key, computer, yes) => {
                if let Some(Using {
                    computers,
                    chosen,
                    state: UseState::Reviewing | UseState::Failed(_),
                }) = self.desktop_mut(key).and_then(|d| d.using.as_mut())
                    && computers.contains(&computer)
                {
                    match yes {
                        true => chosen.insert(computer),
                        false => chosen.remove(&computer),
                    };
                }
            }
            Act::UseNow(key) => {
                if let Some(desktop) = self.desktop_mut(key)
                    && let Some(using) = &mut desktop.using
                    && using.can_confirm()
                {
                    using.state = UseState::Working(None);
                    let ask = Ask::UseHere {
                        snapshot: desktop.opened.snapshot.clone(),
                        computers: using.chosen.iter().cloned().collect(),
                    };
                    self.desk.ask_anew(Why::Use(key), ask);
                }
            }
            Act::ShowChanges(_) => self.show("changes", None),
            Act::CloseUse(key) => {
                // The service goes on by itself, and Your changes shows how far it is.
                if let Some(desktop) = self.desktop_mut(key) {
                    desktop.using = None;
                }
                self.tidy();
            }

            Act::Answer(at) => self.answer_question(at),
            Act::Take(path, yes) => {
                if let Some(Question {
                    topic:
                        Topic::Files {
                            list: Load::Ready(files),
                            taking: false,
                            ..
                        },
                    ..
                }) = &mut self.question
                    && let Some((_, take)) = files.iter_mut().find(|(f, _)| f.path == path)
                {
                    *take = yes;
                }
            }
            Act::CloseQuestion => self.close_question(),
            Act::Chooser(act) => {
                let Some(Question {
                    topic: Topic::Choosing(chooser),
                    ..
                }) = &mut self.question
                else {
                    return;
                };
                match chooser.act(act) {
                    Step::Stay => {}
                    Step::Look => {
                        let folder = chooser.folder.clone();
                        self.desk.ask_anew(Why::Folder, Ask::Folder(folder));
                    }
                    Step::Cancelled => self.close_question(),
                    Step::Chosen(paths) => self.chosen(paths),
                }
            }
            Act::Pictured(key, fine) => {
                if let Some(desktop) = self.desktop_mut(key) {
                    desktop.picture = match fine {
                        true => Load::Ready(()),
                        false => Load::Failed(Failure::new(
                            Code::Failed,
                            "The wallpaper can’t be shown.",
                        )),
                    };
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

    fn run_on(&mut self, key: Key, build: Build) {
        let mine = self.my_build().map(String::from);
        let Some(desktop) = self.desktop_mut(key) else {
            return;
        };
        // What is tried or used already is what it is.
        if desktop.on == build || desktop.preview.is_some() || desktop.using.is_some() {
            return;
        }
        let build_name = match build {
            Build::Theirs => desktop.made_with.clone(),
            Build::Mine => match mine {
                Some(mine) => mine,
                None => return,
            },
        };
        desktop.on = build;
        desktop.changing = true;
        desktop.trouble = None;
        // The snapshot and not the address, which could lead to something else by now.
        let ask = Ask::Open {
            source: desktop.opened.snapshot.clone(),
            computer: String::new(),
            build: Some(build_name),
        };
        self.desk
            .forget(|why| matches!(why, Why::OtherBuild(k, _) if *k == key));
        self.desk.ask(Why::OtherBuild(key, build), ask);
    }

    fn start_preview(&mut self, key: Key) {
        let Some(desktop) = self.desktop_mut(key) else {
            return;
        };
        if desktop.changing || desktop.preview.is_some() {
            return;
        }
        desktop.trouble = None;
        desktop.review = false;
        desktop.preview = Some(Preview {
            job: None,
            state: PreviewState::Starting {
                text: "Getting ready".into(),
                percent: None,
            },
        });
        let ask = Ask::TryDesktop(desktop.opened.snapshot.clone());
        self.desk.ask_anew(Why::Try(key), ask);
    }

    fn close_preview(&mut self, key: Key) {
        let Some(preview) = self.desktop(key).and_then(|d| d.preview.clone()) else {
            return;
        };
        match (&preview.state, preview.job) {
            // Nothing could be made in there yet.
            (PreviewState::Starting { .. }, job) => {
                if let Some(job) = job {
                    self.desk.ask(Why::Aside, Ask::Cancel(job));
                }
                self.end_preview(key, false);
            }
            (_, Some(job)) => {
                self.question = Some(Question {
                    key,
                    topic: Topic::Files {
                        list: Load::Loading,
                        taking: false,
                        trouble: None,
                    },
                });
                self.desk.ask_anew(Why::Files(key), Ask::PreviewFiles(job));
            }
            (_, None) => self.end_preview(key, false),
        }
    }

    /// The preview is over. `tell` says so to the service, which then throws away what wasn't taken.
    fn end_preview(&mut self, key: Key, tell: bool) {
        self.desk.forget(|why| {
            matches!(why, Why::Try(k) | Why::Files(k) | Why::Take(k) | Why::Freeze(k) if *k == key)
        });
        let desktop = self.desktop_mut(key);
        let preview = desktop.and_then(|desktop| {
            let preview = desktop.preview.take()?;
            // After a crash, the way back to another try stays open.
            desktop.review |= matches!(preview.state, PreviewState::Stopped(_));
            Some(preview)
        });
        if let (true, Some(job)) = (tell, preview.and_then(|p| p.job)) {
            self.desk.ask(Why::Aside, Ask::EndPreview(job));
        }
        if self.question.as_ref().is_some_and(|q| q.key == key) {
            self.question = None;
        }
        self.tidy();
    }

    fn browse(&mut self, key: Key, chooser: Chooser, behind: Option<Question>) {
        self.desk
            .ask_anew(Why::Folder, Ask::Folder(chooser.folder.clone()));
        self.behind = behind.map(Box::new);
        self.question = Some(Question {
            key,
            topic: Topic::Choosing(Box::new(chooser)),
        });
    }

    fn ask_where(&mut self, key: Key, folder: String) {
        let Some(desktop) = self.desktop(key) else {
            return;
        };
        let name = folder_name(&desktop.opened);
        self.question = Some(Question {
            key,
            topic: Topic::Save {
                folder: folder.clone(),
                name: None,
                state: SaveState::Asking,
            },
        });
        self.desk
            .ask_anew(Why::Name, Ask::FreeName { folder, name });
    }

    fn close_question(&mut self) {
        let Some(question) = self.question.take() else {
            return;
        };
        match question.topic {
            Topic::Choosing(_) => self.question = self.behind.take().map(|q| *q),
            // While files are copied, there is nothing to decide.
            Topic::Files { taking: true, .. } => self.question = Some(question),
            Topic::Files { .. } => {
                let key = question.key;
                self.desk.forget(|why| *why == Why::Files(key));
            }
            Topic::Save { .. } => {
                let key = question.key;
                self.desk
                    .forget(|why| *why == Why::Name || *why == Why::Freeze(key));
            }
            _ => {}
        }
        self.tidy();
    }

    fn chosen(&mut self, paths: Vec<String>) {
        self.question = self.behind.take().map(|q| *q);
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        match &mut self.question {
            None if self.origin.is_some() => self.type_folder(path),
            None => self.act(Act::Address(path)),
            Some(Question {
                topic: Topic::Save { folder, name, .. },
                ..
            }) => {
                if let Some((above, chosen)) = path.rsplit_once('/') {
                    *folder = above.into();
                    *name = Some(chosen.into());
                }
            }
            Some(_) => {}
        }
    }

    fn answer_question(&mut self, at: usize) {
        let Some(question) = self.question.clone() else {
            return;
        };
        let key = question.key;
        let words = self.words(&question);
        let Some(button) = words.buttons.get(at).filter(|b| b.enabled) else {
            return;
        };
        match (question.topic.clone(), button.id) {
            (Topic::Save { folder, name, .. }, "elsewhere") => {
                let name = name.unwrap_or_default();
                let chooser = Chooser::new("Save Profile As", "Save", chooser::What::New, &folder);
                self.browse(key, chooser.named(&name), Some(question));
            }
            (Topic::Save { .. }, "save") => {
                self.set_save(key, SaveState::Saving);
                let Some(desktop) = self.desktop(key) else {
                    return;
                };
                // What was changed inside belongs to the copy.
                match &desktop.preview {
                    Some(Preview {
                        job: Some(job),
                        state: PreviewState::Running(_),
                    }) => {
                        let ask = Ask::PreviewSetup(job.clone());
                        self.desk.ask_anew(Why::Freeze(key), ask);
                    }
                    _ => {
                        let snapshot = desktop.opened.snapshot.clone();
                        self.save_copy(key, snapshot);
                    }
                }
            }
            (Topic::Use, "review") => {
                self.question = None;
                self.start_using(key);
            }
            (Topic::Files { .. }, "throw-away") => self.end_preview(key, true),
            (Topic::Files { list, .. }, "take-it-with-me") => {
                let files = list.ready().into_iter().flatten();
                let paths = files.filter(|(_, take)| *take);
                let paths: Vec<String> = paths.map(|(f, _)| f.path.clone()).collect();
                let job = self
                    .desktop(key)
                    .and_then(|d| d.preview.as_ref()?.job.clone());
                if let Some(job) = job {
                    if let Some(Question {
                        topic:
                            Topic::Files {
                                taking, trouble, ..
                            },
                        ..
                    }) = &mut self.question
                    {
                        *taking = true;
                        *trouble = None;
                    }
                    self.desk
                        .ask_anew(Why::Take(key), Ask::TakeFiles { job, paths });
                }
            }
            _ => self.close_question(),
        }
    }

    fn set_save(&mut self, key: Key, new: SaveState) {
        if let Some(Question {
            key: k,
            topic: Topic::Save { state, .. },
        }) = &mut self.question
            && *k == key
        {
            *state = new;
        }
    }

    fn save_copy(&mut self, key: Key, snapshot: String) {
        if let Some(Question {
            topic:
                Topic::Save {
                    folder,
                    name: Some(name),
                    ..
                },
            ..
        }) = &self.question
        {
            let folder = format!("{folder}/{name}");
            self.desk
                .ask_anew(Why::Save(key), Ask::SaveAs { snapshot, folder });
        }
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
            (Why::Status, Ok(Answer::Status(status))) => self.new_status(status),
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
            (Why::OtherBuild(key, _), reply) => self.changed_build(key, reply),
            (Why::Check(key), reply) => self.checked_build(key, reply),
            (Why::Apply, Ok(_)) => {
                self.origin = None;
                self.desk.ask_anew(Why::Status, Ask::Status);
                self.desk.ask_anew(Why::Setup, Ask::Setup);
                self.desk.ask_anew(Why::Build, Ask::Build);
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

            (Why::Try(key), Ok(Answer::Name(job))) => {
                if let Some(preview) = self.desktop_mut(key).and_then(|d| d.preview.as_mut()) {
                    preview.job = Some(job.clone());
                }
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
            (Why::Try(key), reply) => self.no_preview(key, failure(reply)),
            (Why::Files(key), reply) => self.files_inside(key, reply),
            (Why::Take(key), Ok(answer)) => {
                let new = match answer {
                    Answer::Names(names) => names,
                    _ => Vec::new(),
                };
                let renamed = self.renamed(&new);
                self.end_preview(key, true);
                if let Some(text) = renamed {
                    self.question = Some(Question {
                        key,
                        topic: Topic::Renamed(text),
                    });
                }
            }
            (Why::Take(_), Err(failure)) => {
                if let Some(Question {
                    topic:
                        Topic::Files {
                            taking, trouble, ..
                        },
                    ..
                }) = &mut self.question
                {
                    *taking = false;
                    *trouble = Some(failure);
                }
            }
            (Why::Freeze(key), Ok(Answer::Name(snapshot))) => self.save_copy(key, snapshot),
            (Why::Freeze(key), reply) => self.set_save(key, SaveState::Failed(failure(reply))),
            (Why::Save(key), Ok(_)) => {
                if let Some(Question {
                    key: k,
                    topic:
                        Topic::Save {
                            folder,
                            name: Some(name),
                            ..
                        },
                }) = &self.question
                    && *k == key
                {
                    let folder = format!("{folder}/{name}");
                    self.question = None;
                    self.show("explorer", Some(folder));
                    self.tidy();
                }
            }
            (Why::Save(key), Err(failure)) => self.set_save(key, SaveState::Failed(failure)),
            (Why::Use(key), Ok(Answer::Name(job))) => {
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job.clone()));
                self.set_use(key, UseState::Working(Some(started(job))));
            }
            (Why::Use(key), reply) => self.set_use(key, UseState::Failed(failure(reply))),
            (Why::Name, Ok(Answer::Name(new))) => {
                if let Some(Question {
                    topic: Topic::Save { name, .. },
                    ..
                }) = &mut self.question
                {
                    *name = Some(new);
                }
            }
            (Why::Name, reply) => {
                if let Some(Question {
                    topic: Topic::Save { state, .. },
                    ..
                }) = &mut self.question
                {
                    *state = SaveState::Failed(failure(reply));
                }
            }
            (Why::Folder, reply) => {
                if let Some(Question {
                    topic: Topic::Choosing(chooser),
                    ..
                }) = &mut self.question
                {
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
        // A window that opened before anybody knew the computers gets them now.
        for desktop in &mut self.desktops {
            if let Some(using) = &mut desktop.using
                && using.state == UseState::Reviewing
                && using.computers.is_empty()
            {
                if status.computers.len() > 1 {
                    using.computers = status.computers.clone();
                }
                if using.chosen.is_empty() {
                    using.chosen = status.computer.iter().cloned().collect();
                }
            }
        }
        self.status = status;
    }

    fn opened(&mut self, reply: Reply) {
        if let Some(dialog) = &mut self.origin {
            match reply {
                Ok(Answer::Opened(opened)) if !opened.snapshot.is_empty() => {
                    self.origin = None;
                    let made_with = opened.build.clone();
                    self.add(*opened, made_with);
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
                        "Doma’s service couldn’t read this profile, and didn’t say why.",
                    )),
                    false => SourceStep::Which {
                        computers: opened.computers,
                        chosen: None,
                    },
                };
            }
            Ok(Answer::Opened(opened)) => {
                self.dialog = None;
                let made_with = opened.build.clone();
                self.add(*opened, made_with);
            }
            reply => dialog.step = SourceStep::Failed(failure(reply)),
        }
    }

    fn changed_build(&mut self, key: Key, reply: Reply) {
        let Some(desktop) = self.desktop_mut(key) else {
            return;
        };
        desktop.changing = false;
        match reply {
            Ok(Answer::Opened(opened)) if !opened.snapshot.is_empty() => {
                desktop.opened = *opened;
                self.check_build(key);
            }
            reply => {
                // The one on screen is still the one before.
                desktop.on = match desktop.on {
                    Build::Mine => Build::Theirs,
                    Build::Theirs => Build::Mine,
                };
                desktop.trouble = Some(match reply {
                    Ok(_) => Failure::new(Code::Failed, "It doesn’t work with this build."),
                    Err(failure) => failure,
                });
            }
        }
    }

    /// Asks whether its build is the official release that it is called. Nothing waits for the answer.
    fn check_build(&mut self, key: Key) {
        let Some(desktop) = self.desktop(key) else {
            return;
        };
        if desktop.opened.unchecked == Some(Unchecked::NotYet) {
            let ask = Ask::CheckBuild(desktop.opened.snapshot.clone());
            self.desk.ask_anew(Why::Check(key), ask);
        }
    }

    fn checked_build(&mut self, key: Key, reply: Reply) {
        // Without an answer, the review goes on saying that nobody has checked it.
        if let Ok(Answer::Opened(opened)) = reply
            && let Some(desktop) = self.desktop_mut(key)
            && desktop.opened.snapshot == opened.snapshot
        {
            desktop.opened = *opened;
        }
    }

    fn no_preview(&mut self, key: Key, failure: Failure) {
        if let Some(desktop) = self.desktop_mut(key) {
            desktop.preview = None;
            desktop.review = true;
            desktop.trouble = Some(failure);
        }
    }

    fn files_inside(&mut self, key: Key, reply: Reply) {
        let Some(Question {
            key: k,
            topic: Topic::Files { list, .. },
        }) = &mut self.question
        else {
            return;
        };
        if *k != key {
            return;
        }
        match reply {
            // Nothing to lose, so nothing to ask.
            Ok(Answer::Files(files)) if files.is_empty() => self.end_preview(key, true),
            Ok(Answer::Files(files)) => {
                *list = Load::Ready(files.into_iter().map(|f| (f, true)).collect());
            }
            reply => *list = Load::Failed(failure(reply)),
        }
    }

    /// The names of files that got another one, because theirs was taken.
    fn renamed(&self, new: &[String]) -> Option<String> {
        let Some(Question {
            topic:
                Topic::Files {
                    list: Load::Ready(files),
                    ..
                },
            ..
        }) = &self.question
        else {
            return None;
        };
        let taken = files.iter().filter(|(_, take)| *take);
        let renamed: Vec<String> = taken
            .zip(new)
            .filter(|((file, _), new)| file.path != **new)
            .map(|((file, _), new)| {
                format!("{} is now {}", plain(last(&file.path)), plain(place(new)))
            })
            .collect();
        (!renamed.is_empty()).then(|| format!("{}.", and_more(&renamed, 3)))
    }

    fn set_use(&mut self, key: Key, state: UseState) {
        if let Some(using) = self.desktop_mut(key).and_then(|d| d.using.as_mut()) {
            using.state = state;
        }
    }

    /// The service came back and doesn't know this job any more.
    fn lost_job(&mut self, id: &str) {
        if self.working.as_ref().is_some_and(|j| j.id == id) {
            self.working = None;
        }
        let stopped = || {
            Failure::new(
                Code::Failed,
                "Doma’s service stopped, and the preview with it.",
            )
        };
        for desktop in &mut self.desktops {
            if let Some(preview) = &mut desktop.preview
                && preview.job.as_deref() == Some(id)
            {
                preview.state = PreviewState::Stopped(stopped());
            }
            if let Some(using) = &mut desktop.using
                && matches!(&using.state, UseState::Working(Some(job)) if job.id == id)
            {
                using.state = UseState::Failed(Failure::new(
                    Code::Failed,
                    "Doma’s service stopped in between. Look at Your changes to see how far it came.",
                ));
            }
        }
    }

    /// A job moved on.
    fn moved(&mut self, job: Job) {
        let over = !matches!(job.state, JobState::Running | JobState::Waiting);
        if let Some(desktop) = self.desktops.iter_mut().find(|d| {
            d.preview
                .as_ref()
                .is_some_and(|p| p.job.as_ref() == Some(&job.id))
        }) {
            let key = desktop.key;
            self.preview_moved(key, job);
            return;
        }
        if let Some(desktop) = self.desktops.iter_mut().find(|d| {
            matches!(&d.using, Some(Using { state: UseState::Working(Some(j)), .. }) if j.id == job.id)
        }) {
            let key = desktop.key;
            let state = match job.state {
                JobState::Running | JobState::Waiting => UseState::Working(Some(job)),
                JobState::Done => UseState::Done {
                    needs_restart: job
                        .result
                        .as_ref()
                        .and_then(|r| r.get("needs-restart")?.as_bool())
                        .unwrap_or(false),
                },
                JobState::Cancelled => UseState::Reviewing,
                JobState::Failed => UseState::Failed(error(job)),
            };
            self.set_use(key, state);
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

    fn preview_moved(&mut self, key: Key, job: Job) {
        let Some(preview) = self.desktop_mut(key).and_then(|d| d.preview.as_mut()) else {
            return;
        };
        match job.state {
            JobState::Running | JobState::Waiting => {
                let running = job.result.clone();
                let running = running.and_then(|r| serde_json::from_value(r).ok());
                preview.state = match running {
                    Some(running) => PreviewState::Running(running),
                    None => PreviewState::Starting {
                        text: match job.text.is_empty() {
                            true => "Getting ready".into(),
                            false => plain(&job.text),
                        },
                        percent: job.percent,
                    },
                };
            }
            JobState::Cancelled => self.end_preview(key, false),
            // Somebody shut it down from the inside. The files are still there.
            JobState::Done => {
                let files = job.result.as_ref().and_then(|r| r.get("new-files"));
                let files: Vec<SharedFile> = files
                    .and_then(|f| serde_json::from_value(f.clone()).ok())
                    .unwrap_or_default();
                if files.is_empty() {
                    self.end_preview(key, true);
                    return;
                }
                preview.state = PreviewState::Ended;
                self.question = Some(Question {
                    key,
                    topic: Topic::Files {
                        list: Load::Ready(files.into_iter().map(|f| (f, true)).collect()),
                        taking: false,
                        trouble: None,
                    },
                });
            }
            JobState::Failed => {
                let started = matches!(
                    preview.state,
                    PreviewState::Running(_) | PreviewState::Unknown
                );
                let failure = error(job);
                if started {
                    preview.state = PreviewState::Stopped(failure);
                } else {
                    self.no_preview(key, failure);
                }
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
                let keys: Vec<Key> = self.desktops.iter().map(|desktop| desktop.key).collect();
                keys.into_iter().for_each(|key| self.check_build(key));
                let mut jobs: Vec<String> = Vec::new();
                for desktop in &self.desktops {
                    jobs.extend(desktop.preview.as_ref().and_then(|p| p.job.clone()));
                    if let Some(Using {
                        state: UseState::Working(Some(job)),
                        ..
                    }) = &desktop.using
                    {
                        jobs.push(job.id.clone());
                    }
                }
                jobs.extend(self.working.as_ref().map(|j| j.id.clone()));
                for job in jobs {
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
                Why::OtherBuild(key, _) => self.changed_build(key, Err(Failure::gone())),
                Why::Try(key) => self.no_preview(key, Failure::gone()),
                Why::Files(key) => self.files_inside(key, Err(Failure::gone())),
                Why::Take(_) => {
                    if let Some(Question {
                        topic:
                            Topic::Files {
                                taking, trouble, ..
                            },
                        ..
                    }) = &mut self.question
                    {
                        *taking = false;
                        *trouble = Some(Failure::gone());
                    }
                }
                Why::Freeze(key) | Why::Save(key) => {
                    self.set_save(key, SaveState::Failed(Failure::gone()));
                }
                Why::Use(key) => self.set_use(key, UseState::Failed(Failure::gone())),
                Why::Build | Why::Activate => self.note = Some(Failure::gone()),
                // Asked again when it is back.
                Why::Sources
                | Why::Status
                | Why::Setup
                | Why::Job(_)
                | Why::Check(_)
                | Why::Name
                | Why::Folder
                | Why::Stop
                | Why::Aside => {}
            }
        }
    }
}

impl Desktop {
    pub fn is_running(&self) -> bool {
        matches!(
            &self.preview,
            Some(Preview {
                state: PreviewState::Running(_),
                ..
            })
        )
    }
}

impl Using {
    pub fn can_confirm(&self) -> bool {
        matches!(self.state, UseState::Reviewing | UseState::Failed(_))
            && (self.computers.is_empty() || !self.chosen.is_empty())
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
