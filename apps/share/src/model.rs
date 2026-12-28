//! The logic of Share, without a window.
//!
//! [`Share::act`] is what a person does, [`Share::answer`] and [`Share::news`] what the service says. Neither waits.
//! What has to be asked is in [`Share::take_asks`], what has to happen outside in [`Share::take_effects`].
//!
//! - **What was reviewed is what leaves.** Every change to the choices makes a new review, and only a review that answers
//!   the present choices can be handed over. If saving needs a review of its own, because only then it is known where the
//!   share goes, it has to list the same things as the one on screen.
//! - **Nothing is lost when the service goes away.** What it was asked is asked again when it is back.

mod rows;

pub use rows::*;

use crate::ask::{Answer, Ask, Asked, Code, Desk, Failure, Load, News, Passphrase, Reply, Ticket};
use crate::chooser::{self, Chooser, Step};
use crate::words::{self, plain, size};
use doma_bus::types::{Drive, Job, JobState, ShareRequest, ShareReview, SharedFile};
use doma_profile::Setup;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// How the setup is handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Form {
    #[default]
    Repository,
    Bundle,
    Image,
    SingleFile,
}

impl Form {
    pub const ALL: [Form; 4] = [
        Form::Repository,
        Form::Bundle,
        Form::Image,
        Form::SingleFile,
    ];
    /// The end of its control ID: `share.form.repo`.
    pub fn id(self) -> &'static str {
        match self {
            Form::Repository => "repo",
            Form::Bundle => "bundle",
            Form::Image => "image",
            Form::SingleFile => "toml",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Form::Repository => "Git repository",
            Form::Bundle => "Folder or bundle",
            Form::Image => "Bootable image",
            Form::SingleFile => "Single doma.toml",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Form::Repository => "You send its link",
            Form::Bundle => "Everything in a single file",
            Form::Image => "Try or install it without a network",
            Form::SingleFile => "The setup alone, without files",
        }
    }
    pub fn carries_files(self) -> bool {
        self != Form::SingleFile
    }
    /// Whether any other file can go along, just this once.
    pub fn carries_extra(self) -> bool {
        matches!(self, Form::Bundle | Form::Image)
    }
}

/// The pages of the wizard, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// How to hand it over.
    How,
    /// Everything that goes along.
    What,
    /// Where it goes: a name and a folder, what is on the image, or which drive. [`Share::place`] says which of them.
    Where,
    /// It is on its way, it has arrived, or it didn't work.
    Going,
}

/// What is on a bootable image (docs/INSTALLER.md, "Making an image").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Offline,
    Lightweight,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Offline, Mode::Lightweight];
    pub fn id(self) -> &'static str {
        match self {
            Mode::Offline => "offline",
            Mode::Lightweight => "lightweight",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Mode::Offline => "Fully Offline",
            Mode::Lightweight => "Lightweight",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Mode::Offline => "Everything is on it. Trying and installing need no network",
            Mode::Lightweight => "A small image. The other computer downloads the rest",
        }
    }
}

/// What a person does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// To the page before, and to the next one.
    Back,
    Next,
    Form(Form),
    /// **Leave out** and **Put back** on a warning, by its path.
    LeaveOut(String),
    PutBack(String),
    /// Opens or closes a folder on the list.
    Unfold(String),
    Publish,
    CopyLink,
    /// Opens the page in Control Panel where the public repository is.
    ChooseRepository,
    /// Asks where it should go.
    Save,
    TryAgain,
    Stop,
    /// Shows what was saved in Explorer.
    ShowResult,
    OtherFiles,

    AsFolder(bool),
    SaveHere,
    SaveElsewhere,
    Mode(Mode),
    /// Whether the image goes to a USB drive or into a file.
    OnDrive(bool),
    ToFile,
    ToDrive,
    LookForDrives,
    Drive(String),
    ChooseDrive,
    Erase,
    AddFiles,
    RemoveFile(String),
    Encrypt(bool),
    Passphrase(Passphrase),
    Repeat(Passphrase),
    ExtrasDone,
    Chooser(chooser::Act),
    CloseDialog,
}

/// What has to happen outside of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Copy(String),
}

/// Where the share is on its way out.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Handing {
    #[default]
    Nothing,
    /// The review for exactly this target is being made.
    Checking,
    /// The service was asked and hasn't said which job it is.
    Starting,
    Running(Job),
    Done(Outcome),
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Published,
    /// Where it is now.
    Saved(String),
    /// The model of the drive.
    Written(String),
}

/// A version that others can open. Its link is for exactly this review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Published {
    review: String,
    link: String,
}

/// Other files, just this once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extra {
    pub paths: Vec<String>,
    /// The owner turned encryption off.
    pub unencrypted: bool,
    passphrase: Option<Passphrase>,
}

impl Extra {
    fn needs_passphrase(&self) -> bool {
        !self.paths.is_empty() && !self.unencrypted && self.passphrase.is_none()
    }
}

/// Where to save.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveAs {
    pub folder: String,
    /// `None` while Doma looks for a name that isn't taken.
    pub name: Option<String>,
}

/// The dialog **Other files**, before **Add** or **Done**.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherFiles {
    pub paths: Vec<String>,
    pub encrypt: bool,
    pub passphrase: Passphrase,
    pub repeat: Passphrase,
}

impl OtherFiles {
    /// Why **Done** can't be pressed yet.
    pub fn trouble(&self) -> Option<&'static str> {
        if self.paths.is_empty() || !self.encrypt {
            None
        } else if self.passphrase.is_empty() {
            Some("Choose a passphrase.")
        } else if self.passphrase != self.repeat {
            Some("Type the same passphrase twice.")
        } else {
            None
        }
    }
    /// Something to know that stops nobody.
    pub fn advice(&self) -> &'static str {
        if !self.encrypt {
            "Whoever gets the file can read them."
        } else if (1..12).contains(&self.passphrase.reveal().chars().count()) {
            "A short passphrase can be guessed. Four words are easy to remember."
        } else {
            "Send the passphrase another way than the file. Doma doesn’t keep it."
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    Save(SaveAs),
    /// Where should the image go?
    Image,
    Drives {
        list: Load<Vec<Drive>>,
        chosen: Option<String>,
    },
    Erase(Drive),
    OtherFiles(OtherFiles),
    Choosing(Box<Chooser>),
}

impl Dialog {
    fn is_page(&self) -> bool {
        matches!(
            self,
            Dialog::Save(_) | Dialog::Image | Dialog::Drives { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    Setup,
    Review,
    Share,
    Job(String),
    Drives,
    Folder,
    Name,
    /// Nothing depends on the answer, but an error should be seen.
    Aside,
}

/// What there is to say about the share as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Foot {
    Quiet(String),
    Good(String),
    Bad(String),
    Busy { text: String, percent: Option<u8> },
}

/// The button that goes on from the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Main {
    pub id: &'static str,
    pub text: &'static str,
    pub act: Act,
    pub enabled: bool,
}

#[derive(Debug)]
pub struct Share {
    desk: Desk<Why>,
    effects: Vec<Effect>,

    /// The list is open, or a page after it.
    listed: bool,
    form: Form,
    as_folder: bool,
    mode: Mode,
    on_drive: bool,
    left: BTreeSet<String>,
    extra: Extra,
    folder: String,

    setup: Option<Box<Setup>>,
    review: Load<ShareReview>,
    /// The question that `review` answers.
    asked: Option<ShareRequest>,
    /// The last review, for the screen while the next one is made.
    shown: Option<ShareReview>,
    cautions: Vec<Caution>,
    unfolded: BTreeSet<String>,
    rows: Vec<Row>,

    target: Option<String>,
    drive: Option<Drive>,
    handing: Handing,
    /// The review that is on its way out.
    handed: Option<String>,
    published: Option<Published>,
    copied: bool,
    note: Option<String>,
    dialogs: Vec<Dialog>,
    gone: bool,
}

/// What survives a restart of the app. Everything has a default, because an older or newer Doma may read it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    listed: bool,
    form: Form,
    as_folder: bool,
    mode: Mode,
    /// What was left out, with its words, so that it can be put back.
    left_out: Vec<Caution>,
    /// Paths only. The passphrase is never written anywhere.
    extra: Vec<String>,
    unencrypted: bool,
    folder: Option<String>,
    job: Option<String>,
    /// What the job is going to do, for the words at its end.
    drive: Option<Drive>,
    target: Option<String>,
    /// What the job hands over.
    review: Option<String>,
    published: Option<Published>,
}

const DOCUMENTS: &str = "~/Documents";

impl Share {
    pub fn new(saved: Option<Saved>) -> Share {
        let saved = saved.unwrap_or_default();
        let mut share = Share {
            desk: Desk::default(),
            effects: Vec::new(),
            listed: saved.listed,
            form: saved.form,
            as_folder: saved.as_folder,
            mode: saved.mode,
            on_drive: true,
            left: saved
                .left_out
                .iter()
                .filter_map(|c| c.path.clone())
                .collect(),
            extra: Extra {
                paths: saved.extra,
                unencrypted: saved.unencrypted,
                passphrase: None,
            },
            folder: saved.folder.unwrap_or_else(|| DOCUMENTS.into()),
            setup: None,
            review: Load::Loading,
            asked: None,
            shown: None,
            cautions: saved.left_out,
            unfolded: BTreeSet::new(),
            rows: Vec::new(),
            target: saved.target,
            drive: saved.drive,
            handing: Handing::Nothing,
            handed: saved.review,
            published: saved.published,
            copied: false,
            note: None,
            dialogs: Vec::new(),
            gone: false,
        };
        share.desk.ask(Why::Setup, Ask::Setup);
        if let Some(id) = saved.job {
            share.follow(id);
        }
        if share.listed {
            share.ask_passphrase();
        }
        share.look();
        share
    }

    pub fn save(&self) -> Saved {
        let running = match &self.handing {
            Handing::Running(job) => Some(job.id.clone()),
            _ => None,
        };
        Saved {
            listed: self.listed,
            form: self.form,
            as_folder: self.as_folder,
            mode: self.mode,
            left_out: self
                .cautions
                .iter()
                .filter(|c| c.left_out)
                .cloned()
                .collect(),
            extra: self.extra.paths.clone(),
            unencrypted: self.extra.unencrypted,
            folder: (self.folder != DOCUMENTS).then(|| self.folder.clone()),
            drive: running.as_ref().and(self.drive.clone()),
            target: running.as_ref().and(self.target.clone()),
            review: running.as_ref().and(self.handed.clone()),
            job: running,
            published: self.published.clone(),
        }
    }

    // What the view shows

    pub fn page(&self) -> Page {
        if self.place().is_some() {
            Page::Where
        } else if self.is_busy() || matches!(self.handing, Handing::Done(_) | Handing::Failed(_)) {
            Page::Going
        } else if self.listed {
            Page::What
        } else {
            Page::How
        }
    }
    /// The dialog that is a page of the wizard: where it goes.
    pub fn place(&self) -> Option<&Dialog> {
        self.dialogs.iter().rev().find(|d| d.is_page())
    }
    /// The dialog in front of the wizard.
    pub fn question(&self) -> Option<&Dialog> {
        self.dialogs.last().filter(|d| !d.is_page())
    }
    /// An image goes to a USB drive.
    pub fn on_drive(&self) -> bool {
        self.on_drive
    }
    pub fn form(&self) -> Form {
        self.form
    }
    pub fn as_folder(&self) -> bool {
        self.as_folder
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn extra(&self) -> &Extra {
        &self.extra
    }
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialogs.last()
    }
    pub fn handing(&self) -> &Handing {
        &self.handing
    }
    pub fn setup(&self) -> Option<&Setup> {
        self.setup.as_deref()
    }
    pub fn copied(&self) -> bool {
        self.copied
    }
    /// The review on screen. While a new one is made, the one before.
    pub fn review(&self) -> Option<&ShareReview> {
        self.review.ready().or(self.shown.as_ref())
    }
    /// Why there is no list, in place of the list.
    pub fn list_failure(&self) -> Option<&Failure> {
        self.review.failure()
    }
    /// Whether the list isn't the answer to the present choices yet.
    pub fn is_looking(&self) -> bool {
        self.review.is_loading()
    }
    pub fn stays_behind(&self) -> Option<String> {
        let setup = self.setup.as_deref()?;
        let extra = self.review.ready().map_or(&[][..], |review| &review.extra);
        let carries = self.form.carries_files();
        carries.then(|| stays_behind(setup, extra))?
    }
    fn public_address(&self) -> Option<&str> {
        self.setup.as_ref()?.git.public.as_deref()
    }

    /// The link to what is on the list, or to what was published just now.
    pub fn link(&self) -> Option<&str> {
        let published = self.published.as_ref()?;
        let review = self.review.ready();
        let listed = review.is_some_and(|review| review.id == published.review);
        let just_now = self.handing == Handing::Done(Outcome::Published);
        (self.form == Form::Repository && (listed || just_now)).then_some(published.link.as_str())
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.handing,
            Handing::Checking | Handing::Starting | Handing::Running(_)
        )
    }

    pub fn can_stop(&self) -> bool {
        matches!(&self.handing, Handing::Running(job) if !job.id.is_empty())
    }

    pub fn foot(&self) -> Foot {
        match &self.handing {
            Handing::Checking => {
                return Foot::Busy {
                    text: "Checking the list once more".into(),
                    percent: None,
                };
            }
            Handing::Starting => {
                return Foot::Busy {
                    text: self.doing().into(),
                    percent: None,
                };
            }
            Handing::Running(job) => {
                let text = if self.gone {
                    "Waiting for Doma’s service to come back".into()
                } else if job.text.is_empty() {
                    self.doing().into()
                } else {
                    plain(&job.text)
                };
                return Foot::Busy {
                    text,
                    percent: job.percent,
                };
            }
            Handing::Failed(failure) => return Foot::Bad(plain(&failure.text)),
            Handing::Done(Outcome::Saved(path)) => {
                return Foot::Good(format!("Saved as {}", plain(words::place(path))));
            }
            Handing::Done(Outcome::Written(model)) => {
                return Foot::Good(format!(
                    "Written to {} and checked. You can unplug it.",
                    plain(model)
                ));
            }
            Handing::Done(Outcome::Published) | Handing::Nothing => {}
        }
        if self.link().is_some() {
            return Foot::Good("Published. The link opens exactly this version.".into());
        }
        if let Some(note) = &self.note {
            return Foot::Bad(note.clone());
        }
        if self.gone {
            return Foot::Quiet("Waiting for Doma’s service to come back".into());
        }
        if self.is_looking() && self.shown.is_some() {
            return Foot::Quiet("Checking the list".into());
        }
        if self.form.carries_extra() && self.extra.needs_passphrase() {
            return Foot::Bad("The other files need a passphrase.".into());
        }
        match (self.form, &self.setup) {
            (Form::Repository, Some(_)) => Foot::Quiet(match self.public_address() {
                Some(address) => format!("Goes to {}", words::address(address)),
                None => "Choose a public repository first. Your own one stays private.".into(),
            }),
            _ => Foot::Quiet(String::new()),
        }
    }

    /// What is going on, for the title of the last page.
    pub fn doing(&self) -> &'static str {
        match (self.form, &self.drive) {
            (Form::Repository, _) => "Publishing",
            (Form::Image, Some(_)) => "Building the image and writing it",
            (Form::Image, None) => "Building the image",
            _ => "Saving",
        }
    }

    pub fn main_button(&self) -> Main {
        let ready = self.can_hand_over();
        let main = |id, text, act, enabled| Main {
            id,
            text,
            act,
            enabled,
        };
        match self.form {
            Form::Repository if self.setup.is_some() && self.public_address().is_none() => main(
                "share.choose-repository",
                "Choose repository…",
                Act::ChooseRepository,
                true,
            ),
            Form::Repository if self.link().is_none() => {
                main("share.publish", "Publish", Act::Publish, ready)
            }
            // It is published, and the next page has the link.
            _ => main("share.next", "Next >", Act::Next, ready),
        }
    }

    fn can_hand_over(&self) -> bool {
        self.review.ready().is_some()
            && !self.is_busy()
            && !self.gone
            && !(self.form.carries_extra() && self.extra.needs_passphrase())
    }

    /// What the page **Where to save it** says.
    pub fn save_words(&self) -> &'static str {
        match self.form {
            Form::SingleFile => "The setup alone. It carries no files, not even the wallpaper.",
            Form::Image => "Write it to a USB drive later, or start a virtual machine from it.",
            _ if self.as_folder => "A folder with your setup and everything on the list.",
            _ => "One file with your setup and everything on the list.",
        }
    }

    /// What there is to know before an image is made.
    pub fn image_words(&self) -> String {
        let mut words = String::new();
        if let Some(facts) = self.review().and_then(|r| r.image.as_ref())
            && !self.is_looking()
        {
            words = format!("It has {}", size(facts.size));
            if let Some(kind) = platform(&facts.platform) {
                words += &format!(" and starts on {kind}");
            }
            words += ". ";
            if facts.download > 0 {
                words += &format!("{} have to be downloaded first. ", size(facts.download));
            }
        }
        words + "Building it takes a while, and you can go on working."
    }

    /// Whether the image fits on a drive, as far as anybody knows yet.
    pub fn fits(&self, drive: &Drive) -> bool {
        let facts = self.review().and_then(|r| r.image.as_ref());
        facts.is_none_or(|facts| facts.size <= drive.size)
    }

    // Asking

    pub fn take_asks(&mut self) -> Vec<Asked> {
        self.desk.take()
    }
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn request(&self) -> ShareRequest {
        let extra = self.form.carries_extra() && !self.extra.needs_passphrase();
        let form = match self.form {
            Form::Repository => "git",
            Form::Bundle if self.as_folder => "folder",
            Form::Bundle => "bundle",
            Form::Image => "image",
            Form::SingleFile => "single-file",
        };
        let extra = match extra {
            true => self.extra.paths.clone(),
            false => Vec::new(),
        };
        ShareRequest {
            form: form.into(),
            target: self.target.clone(),
            unencrypted: self.extra.unencrypted && !extra.is_empty(),
            extra,
            leave_out: match self.form.carries_files() {
                true => self.left.iter().cloned().collect(),
                false => Vec::new(),
            },
            mode: (self.form == Form::Image).then(|| self.mode.id().into()),
            drive: self.drive.as_ref().map(|d| d.id.clone()),
        }
    }

    /// Asks for a review of the present choices. Whatever was asked before doesn't count any more.
    fn look(&mut self) {
        if let Load::Ready(review) = std::mem::take(&mut self.review) {
            self.shown = Some(review);
        }
        let request = self.request();
        self.asked = Some(request.clone());
        let passphrase = match request.extra.is_empty() || request.unencrypted {
            true => None,
            false => self.extra.passphrase.clone(),
        };
        self.desk
            .ask_anew(Why::Review, Ask::Review(request, passphrase));
        self.list();
    }

    /// A choice changed: what was handed over before is another share now.
    fn choose(&mut self) {
        self.target = None;
        self.drive = None;
        self.handing = Handing::Nothing;
        self.note = None;
        self.copied = false;
        self.look();
    }

    fn list(&mut self) {
        let rows = match self.review() {
            Some(review) => rows(
                self.form,
                review,
                &self.cautions,
                &self.left,
                self.setup.as_deref(),
                &self.unfolded,
            ),
            None => Vec::new(),
        };
        self.rows = rows;
    }

    fn follow(&mut self, id: String) {
        self.desk
            .ask_anew(Why::Job(id.clone()), Ask::Job(id.clone()));
        self.handing = Handing::Running(Job {
            id,
            kind: "share".into(),
            state: JobState::Running,
            text: String::new(),
            percent: None,
            error: None,
            code: None,
            result: None,
        });
    }

    fn hand_over(&mut self) {
        self.dialogs.clear();
        self.note = None;
        match self.review.ready() {
            Some(review) if self.asked.as_ref() == Some(&self.request()) => {
                let id = review.id.clone();
                self.handed = Some(id.clone());
                self.desk.ask_anew(Why::Share, Ask::Share(id));
                self.handing = Handing::Starting;
            }
            _ => {
                self.look();
                self.handing = Handing::Checking;
            }
        }
    }

    // Acting

    pub fn act(&mut self, act: Act) {
        // While something is on its way out, only looking and stopping work. The choices would be about another share.
        let changes = !matches!(
            act,
            Act::Unfold(_)
                | Act::Stop
                | Act::CopyLink
                | Act::ShowResult
                | Act::ChooseRepository
                | Act::CloseDialog
        );
        if self.is_busy() && changes {
            return;
        }
        match act {
            Act::Back => match self.page() {
                Page::How => {}
                Page::What => self.listed = false,
                Page::Where => self.act(Act::CloseDialog),
                Page::Going => {
                    self.listed = true;
                    self.handing = Handing::Nothing;
                    self.note = None;
                }
            },
            Act::Next => self.go_on(),
            Act::Form(form) if form != self.form => {
                self.form = form;
                self.choose();
            }
            Act::Form(_) => {}
            Act::LeaveOut(path) => {
                if self.left.insert(path) {
                    self.mark();
                }
            }
            Act::PutBack(path) => {
                if self.left.remove(&path) {
                    self.mark();
                }
            }
            Act::Unfold(folder) => {
                if !self.unfolded.remove(&folder) {
                    self.unfolded.insert(folder);
                }
                self.list();
            }
            Act::Publish => {
                if self.form == Form::Repository && self.main_button().enabled {
                    self.hand_over();
                }
            }
            Act::CopyLink => {
                if let Some(link) = self.link() {
                    self.effects.push(Effect::Copy(link.into()));
                    self.copied = true;
                }
            }
            Act::ChooseRepository => self.show("settings", "doma:settings/git".into()),
            Act::Save => {
                if self.can_hand_over() && self.form != Form::Repository {
                    self.handing = Handing::Nothing;
                    self.note = None;
                    match self.form {
                        Form::Image => self.dialogs = vec![Dialog::Image],
                        _ => self.ask_where(),
                    }
                }
            }
            Act::TryAgain => {
                self.handing = Handing::Nothing;
                self.note = None;
                if self.setup.is_none() {
                    self.desk.ask_anew(Why::Setup, Ask::Setup);
                }
                self.look();
            }
            Act::Stop => {
                if let Handing::Running(job) = &self.handing {
                    self.desk.ask(Why::Aside, Ask::Cancel(job.id.clone()));
                }
            }
            Act::ShowResult => {
                if let Handing::Done(Outcome::Saved(path)) = &self.handing {
                    self.show("explorer", path.clone());
                }
            }
            Act::OtherFiles => {
                if self.form.carries_extra() {
                    let kept = self.extra.passphrase.clone();
                    let kept = kept.unwrap_or_else(|| Passphrase::new(""));
                    self.dialogs = vec![Dialog::OtherFiles(OtherFiles {
                        paths: self.extra.paths.clone(),
                        encrypt: !self.extra.unencrypted,
                        passphrase: kept.clone(),
                        repeat: kept,
                    })];
                    if self.extra.paths.is_empty() {
                        self.act(Act::AddFiles);
                    }
                }
            }
            Act::CloseDialog => {
                self.dialogs.pop();
                // Choosing files was the only reason for the dialog behind it.
                if let Some(Dialog::OtherFiles(files)) = self.dialogs.last()
                    && files.paths.is_empty()
                    && self.extra.paths.is_empty()
                {
                    self.dialogs.pop();
                }
            }
            act => self.act_in_dialog(act),
        }
    }

    fn go_on(&mut self) {
        match (self.page(), self.place()) {
            (Page::How, _) => {
                self.listed = true;
                self.ask_passphrase();
            }
            (Page::Where, Some(Dialog::Image)) => self.act(match self.on_drive {
                true => Act::ToDrive,
                false => Act::ToFile,
            }),
            (Page::Where, Some(Dialog::Drives { .. })) => self.act(Act::ChooseDrive),
            (Page::Where, _) => self.act(Act::SaveHere),
            (Page::What | Page::Going, _) if self.form != Form::Repository => self.act(Act::Save),
            (Page::What, _) if self.link().is_some() => {
                self.handing = Handing::Done(Outcome::Published);
            }
            _ => {}
        }
    }

    /// The passphrase is gone after a restart, and without one the other files can't go along.
    fn ask_passphrase(&mut self) {
        if self.form.carries_extra() && self.extra.needs_passphrase() {
            self.act(Act::OtherFiles);
        }
    }

    fn act_in_dialog(&mut self, act: Act) {
        let form = self.form;
        let Some(dialog) = self.dialogs.last_mut() else {
            return;
        };
        match (act, dialog) {
            (Act::AsFolder(folder), Dialog::Save(_)) => {
                if form == Form::Bundle && self.as_folder != folder {
                    self.as_folder = folder;
                    self.ask_where();
                }
            }
            (Act::SaveHere, Dialog::Save(place)) => {
                if let Some(name) = &place.name {
                    self.target = Some(format!("{}/{name}", place.folder));
                    self.hand_over();
                }
            }
            (Act::SaveElsewhere, Dialog::Save(place)) => {
                let name = place.name.clone().unwrap_or_default();
                let folder = place.folder.clone();
                let what = chooser::What::New;
                let chooser = Chooser::new("Save", "Save", what, &folder).named(&name);
                self.browse(chooser);
            }
            (Act::Mode(mode), Dialog::Image) => {
                if self.mode != mode {
                    self.mode = mode;
                    self.look();
                }
            }
            (Act::OnDrive(on_drive), Dialog::Image) => self.on_drive = on_drive,
            (Act::ToFile, Dialog::Image) => self.ask_where(),
            (Act::ToDrive, Dialog::Image) => {
                self.dialogs.push(Dialog::Drives {
                    list: Load::Loading,
                    chosen: None,
                });
                self.desk.ask_anew(Why::Drives, Ask::Drives);
            }
            (Act::LookForDrives, Dialog::Drives { list, .. }) => {
                *list = Load::Loading;
                self.desk.ask_anew(Why::Drives, Ask::Drives);
            }
            (Act::Drive(id), Dialog::Drives { chosen, .. }) => *chosen = Some(id),
            (Act::ChooseDrive, Dialog::Drives { .. }) => {
                if let Some(drive) = self.chosen_drive() {
                    self.dialogs.push(Dialog::Erase(drive));
                }
            }
            (Act::Erase, Dialog::Erase(drive)) => {
                self.drive = Some(drive.clone());
                self.hand_over();
            }
            (Act::AddFiles, Dialog::OtherFiles(_)) => {
                let what = chooser::What::There {
                    files: true,
                    folders: true,
                    many: true,
                };
                self.browse(Chooser::new("Other files", "Add", what, "~"));
            }
            (Act::RemoveFile(path), Dialog::OtherFiles(files)) => {
                files.paths.retain(|p| *p != path);
            }
            (Act::Encrypt(encrypt), Dialog::OtherFiles(files)) => files.encrypt = encrypt,
            (Act::Passphrase(text), Dialog::OtherFiles(files)) => files.passphrase = text,
            (Act::Repeat(text), Dialog::OtherFiles(files)) => files.repeat = text,
            (Act::ExtrasDone, Dialog::OtherFiles(files)) => {
                if files.trouble().is_none() {
                    let encrypted = files.encrypt && !files.paths.is_empty();
                    self.extra = Extra {
                        paths: files.paths.clone(),
                        unencrypted: !files.encrypt,
                        passphrase: encrypted.then(|| files.passphrase.clone()),
                    };
                    self.dialogs.clear();
                    self.choose();
                }
            }
            (Act::Chooser(act), Dialog::Choosing(chooser)) => match chooser.act(act) {
                Step::Stay => {}
                Step::Look => {
                    let folder = chooser.folder.clone();
                    self.desk.ask_anew(Why::Folder, Ask::Folder(folder));
                }
                Step::Cancelled => self.act(Act::CloseDialog),
                Step::Chosen(paths) => self.chosen(paths),
            },
            _ => {}
        }
    }

    pub fn chosen_drive(&self) -> Option<Drive> {
        let Some(Dialog::Drives { list, chosen }) = self.dialogs.last() else {
            return None;
        };
        let drives = list.ready()?;
        let drive = drives.iter().find(|d| Some(&d.id) == chosen.as_ref())?;
        self.fits(drive).then(|| drive.clone())
    }

    fn chosen(&mut self, paths: Vec<String>) {
        self.dialogs.pop();
        match self.dialogs.last_mut() {
            Some(Dialog::OtherFiles(files)) => {
                for path in paths {
                    let inside = |a: &str, b: &str| {
                        // `~/` and `/` have the slash already.
                        a.strip_prefix(b.trim_end_matches('/'))
                            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
                    };
                    // A folder brings everything in it along, so nothing in it has to be listed again.
                    if files.paths.iter().any(|p| inside(&path, p)) {
                        continue;
                    }
                    files.paths.retain(|p| !inside(p, &path));
                    files.paths.push(path);
                }
            }
            Some(Dialog::Save(_)) => {
                if let Some(path) = paths.into_iter().next() {
                    if let Some((folder, _)) = path.rsplit_once('/') {
                        self.folder = folder.into();
                    }
                    self.target = Some(path);
                    self.hand_over();
                }
            }
            _ => {}
        }
    }

    fn browse(&mut self, chooser: Chooser) {
        self.desk
            .ask_anew(Why::Folder, Ask::Folder(chooser.folder.clone()));
        self.dialogs.push(Dialog::Choosing(Box::new(chooser)));
    }

    /// Asks for a place to save, with a name that isn't taken.
    fn ask_where(&mut self) {
        let name = match self.form {
            Form::SingleFile => "doma.toml",
            Form::Image => "my-desktop.iso",
            _ if self.as_folder => "my-desktop",
            _ => "my-desktop.doma",
        };
        self.dialogs.retain(|d| matches!(d, Dialog::Image));
        self.dialogs.push(Dialog::Save(SaveAs {
            folder: self.folder.clone(),
            name: None,
        }));
        let ask = Ask::FreeName {
            folder: self.folder.clone(),
            name: name.into(),
        };
        self.desk.ask_anew(Why::Name, ask);
    }

    fn show(&mut self, app: &str, what: String) {
        let ask = Ask::Show {
            app: app.into(),
            what: vec![what],
        };
        self.desk.ask(Why::Aside, ask);
    }

    /// Something was left out or put back. The list shows it at once, and the review follows.
    fn mark(&mut self) {
        for caution in &mut self.cautions {
            let path = caution.path.as_ref();
            caution.left_out = path.is_some_and(|path| self.left.contains(path));
        }
        self.choose();
    }

    // Listening

    pub fn answer(&mut self, ticket: Ticket, reply: Reply) {
        let Some(why) = self.desk.answered(ticket) else {
            return;
        };
        // The news that the service has gone may come later than the answer that says so.
        match (why, reply) {
            (Why::Setup, Ok(Answer::Setup(setup))) => {
                self.setup = Some(setup);
                self.list();
            }
            (Why::Setup, _) => {}
            (Why::Review, Ok(Answer::Review(review))) => self.reviewed(*review),
            // What was left out may be gone from the profile by now, such as the wallpaper before this one. The list then
            // starts from everything again. Nothing leaves without another look at it.
            (Why::Review, Err(f)) if f.code == Code::Refused && !self.left.is_empty() => {
                self.left.clear();
                self.mark();
                self.note =
                    Some("What you left out isn’t the same any more. Check the list.".into());
            }
            (Why::Review, reply) => {
                self.review = Load::Failed(failure(reply));
                self.shown = None;
                if self.handing == Handing::Checking {
                    self.handing = Handing::Nothing;
                }
                self.list();
            }
            (Why::Share, Ok(Answer::Name(job))) => self.follow(job),
            (Why::Share, reply) => self.failed(failure(reply)),
            (Why::Job(id), Ok(Answer::Job(job))) => {
                if job.id == id {
                    self.moved(job);
                }
            }
            (Why::Job(_), Err(f)) if f.code == Code::NotFound => {
                let text = match self.form {
                    Form::Repository => {
                        "Doma’s service stopped in between. Publish again to be sure. It won’t be there twice."
                    }
                    _ => "Doma’s service stopped before it was done. Try it again.",
                };
                self.failed(Failure::new(Code::Failed, text));
            }
            // It is asked again when the service is back.
            (Why::Job(_), _) => {}
            (Why::Drives, reply) => {
                if let Some(Dialog::Drives { list, chosen }) = self
                    .dialogs
                    .iter_mut()
                    .find(|d| matches!(d, Dialog::Drives { .. }))
                {
                    match reply {
                        Ok(Answer::Drives(drives)) => {
                            // A single drive needs no choice, only the question whether to erase it.
                            if let [only] = drives.as_slice() {
                                *chosen = Some(only.id.clone());
                            } else if !drives.iter().any(|d| Some(&d.id) == chosen.as_ref()) {
                                *chosen = None;
                            }
                            *list = Load::Ready(drives);
                        }
                        reply => *list = Load::Failed(failure(reply)),
                    }
                }
            }
            (Why::Folder, reply) => {
                if let Some(Dialog::Choosing(chooser)) = self.dialogs.last_mut() {
                    chooser.seen(match reply {
                        Ok(Answer::Entries(entries)) => Ok(entries),
                        reply => Err(failure(reply)),
                    });
                }
            }
            (Why::Name, reply) => {
                if let Some(Dialog::Save(place)) = self.dialogs.last_mut() {
                    match reply {
                        Ok(Answer::Name(name)) => place.name = Some(name),
                        reply => {
                            self.dialogs.clear();
                            self.note = Some(failure(reply).text);
                        }
                    }
                }
            }
            (Why::Aside, Err(failure)) => self.note = Some(plain(&failure.text)),
            (Why::Aside, Ok(_)) => {}
        }
    }

    fn reviewed(&mut self, review: ShareReview) {
        let before = self.shown.take();
        let new = review.warnings.iter().map(|warning| {
            let path = warning.path.as_deref();
            let find = |files: &[SharedFile]| {
                let file = files.iter().find(|f| Some(f.path.as_str()) == path);
                file.map(|f| f.size)
            };
            let extra = find(&review.extra);
            Caution::new(warning, find(&review.files).or(extra), extra.is_some())
        });
        self.cautions = merge_cautions(&self.cautions, new.collect(), &self.left);
        let checking = std::mem::take(&mut self.handing);
        // Nothing leaves that nobody has seen.
        let same = before.as_ref().is_some_and(|b| same_content(b, &review));
        self.review = Load::Ready(review);
        self.list();
        match checking {
            Handing::Checking if same => self.hand_over(),
            Handing::Checking => {
                self.target = None;
                self.drive = None;
                self.asked = Some(self.request());
                self.note = Some(CHANGED.into());
            }
            other => self.handing = other,
        }
    }

    fn failed(&mut self, failure: Failure) {
        self.target = None;
        self.drive = None;
        if failure.code == Code::Changed {
            self.handing = Handing::Nothing;
            self.look();
            self.note = Some(CHANGED.into());
        } else {
            self.handing = Handing::Failed(failure);
            // The next one starts without the target of this one.
            self.look();
        }
    }

    /// Our job moved on.
    fn moved(&mut self, job: Job) {
        let Handing::Running(ours) = &self.handing else {
            return;
        };
        if ours.id != job.id {
            return;
        }
        match job.state {
            JobState::Running | JobState::Waiting => self.handing = Handing::Running(job),
            JobState::Done => self.finished(job),
            JobState::Cancelled => {
                self.handing = Handing::Nothing;
                self.target = None;
                self.drive = None;
                self.look();
            }
            JobState::Failed => {
                let code = match job.code.as_deref() {
                    Some("changed") => Code::Changed,
                    _ => Code::Failed,
                };
                let text = job.error.unwrap_or_else(|| "That didn’t work.".into());
                self.failed(Failure::new(code, text));
            }
        }
    }

    fn finished(&mut self, job: Job) {
        let result = |key: &str| {
            let result = job.result.as_ref()?.get(key)?.as_str()?;
            Some(result.to_string())
        };
        let drive = self.drive.take();
        let target = self.target.take();
        let outcome = match (result("link"), result("path"), drive) {
            (Some(link), ..) => {
                if let Some(review) = self.handed.take() {
                    self.published = Some(Published { review, link });
                }
                Outcome::Published
            }
            (None, _, Some(drive)) => Outcome::Written(drive.model),
            // The way the owner chose it, starting with `~/`.
            (None, Some(path), None) => Outcome::Saved(target.unwrap_or(path)),
            (None, None, None) => Outcome::Published,
        };
        self.handing = Handing::Done(outcome);
        if self.form != Form::Repository {
            // The review on screen was for one target only.
            self.look();
        }
    }

    pub fn news(&mut self, news: News) {
        match news {
            News::Job(job) => {
                // What the answer to an earlier question says is older than this.
                let id = job.id.clone();
                self.desk.forget(|why| *why == Why::Job(id.clone()));
                self.moved(job);
            }
            News::Changed => {
                self.desk.ask_anew(Why::Setup, Ask::Setup);
                if !self.is_busy() {
                    self.look();
                }
            }
            News::StatusChanged => {}
            News::Gone => self.service_gone(),
            News::Back => {
                self.gone = false;
                if matches!(&self.handing, Handing::Failed(f) if f.code == Code::Unavailable) {
                    self.handing = Handing::Nothing;
                }
                self.desk.ask_anew(Why::Setup, Ask::Setup);
                if let Handing::Running(job) = &self.handing {
                    let id = job.id.clone();
                    self.desk.ask_anew(Why::Job(id.clone()), Ask::Job(id));
                }
                // Reviews live only as long as the service.
                self.look();
            }
        }
    }

    fn service_gone(&mut self) {
        self.gone = true;
        for why in self.desk.give_up() {
            match why {
                Why::Share => self.handing = Handing::Failed(Failure::gone()),
                Why::Review if self.handing == Handing::Checking => {
                    self.handing = Handing::Failed(Failure::gone());
                }
                Why::Drives => {
                    for dialog in &mut self.dialogs {
                        if let Dialog::Drives { list, .. } = dialog {
                            *list = Load::Failed(Failure::gone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

const CHANGED: &str = "Something changed since you looked. Check the list again.";

/// What went wrong, whatever came back.
fn failure(reply: Reply) -> Failure {
    match reply {
        Err(failure) => failure,
        // Another kind of answer than the question has.
        Ok(_) => Failure::new(Code::Failed, "Doma’s service answered something else."),
    }
}

/// `x86_64-linux`, as people know it.
fn platform(platform: &str) -> Option<&'static str> {
    match platform {
        "x86_64-linux" => Some("PCs with an Intel or AMD processor"),
        "aarch64-linux" => Some("computers with an ARM processor"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
