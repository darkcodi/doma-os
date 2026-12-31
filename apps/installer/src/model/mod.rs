//! Every rule of the installer. No drawing, no threads and no disk.
//!
//! [`Model::act`] takes what the owner did, [`Model::hear`] what came back. Both return work to hand out.

mod flow;
mod keyboard;
mod saved;

pub use flow::{Mark, Outline, Page};
pub use saved::Saved;

use crate::engine::*;
use crate::words;
use doma_platform::network::{Link, NetworkState, Online, Security, WifiNetwork, hold_still};
use std::collections::BTreeSet;

/// Names one request. An answer with an older ticket than the one a request holds is too late, and is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

/// Work for whoever holds the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// Run this beside the window, and answer with the ticket.
    Ask(Ticket, Ask),
    /// Nobody needs the answer any more. Stop the job.
    Stop(Ticket),
    /// Type with these keyboard layouts from now on, written as in a profile.
    Type(String),
    /// Put this on the clipboard.
    Copy(String),
    /// Close the window. Nothing is running any more.
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Hardware,
    Drive,
    GitKey,
    Versions {
        address: String,
        /// The 24 words, if the owner has them at hand.
        words: Option<Secret>,
    },
    /// What those words show of Doma Keys.
    Keys {
        words: Secret,
    },
    Offer {
        address: String,
        version: String,
    },
    Verify(Wanted),
    /// Without a passphrase if they need none.
    RecoveryKey {
        wanted: Wanted,
        key: Secret,
    },
    Disks,
    Plan {
        disk: Disk,
        encrypted: bool,
    },
    /// The only one that writes.
    Install(Box<Order>),
    /// Joins a Wi-Fi network by its ID. The state of the network arrives on its own.
    Join {
        network: String,
        password: Option<Secret>,
    },
    LookForNetworks,
    Restart,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// The live desktop didn't take other keyboard layouts.
    NotTyped,
    Zones(std::sync::Arc<doma_toolkit::zones::Zones>),
    Minute,
    Report(Ticket, Report),
    Answer(Ticket, Box<Answer>),
    /// Whoever worked on this is gone, without an answer.
    Lost(Ticket),
    /// The network changed.
    Network(Box<NetworkState>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Hardware(Result<Hardware, Trouble>),
    Drive(Result<Drive, Trouble>),
    GitKey(Result<String, Trouble>),
    Versions(Result<Vec<Version>, Trouble>),
    Keys(Result<Option<KeysThere>, Trouble>),
    Offer(Result<Offer, Trouble>),
    Verified(Result<(), Trouble>),
    RecoveryKey(Result<(), Trouble>),
    Disks(Result<Vec<Disk>, Trouble>),
    Plan(Result<Plan, Trouble>),
    Installed(Result<Installed, Trouble>),
    Joined(Result<(), Trouble>),
    Looked(Result<(), Trouble>),
    Restarting(Result<(), Trouble>),
}

/// What the owner did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Next,
    Back,
    Go(Page),
    Cancel,

    Source(Source),
    /// For passwords here, and for the new computer.
    Layout(doma_layouts::Layout),
    TimeZone(String),
    FindZone(String),
    ShowNetworks,
    /// By its ID.
    PickNetwork(String),
    NetworkPassword(Secret),
    Join,
    LookForNetworks,

    Address(String),
    /// The 24 words.
    Words(Secret),
    /// Whether the entries of Doma Keys come along.
    Keys(bool),
    CopyKey,
    Connect,
    PickVersion(String),

    /// The computer in the setup whose place this one takes.
    PickComputer(String),
    ComputerName(String),
    App {
        name: String,
        wanted: bool,
    },

    FullName(String),
    Login(String),
    Password(Secret),
    PasswordAgain(Secret),

    /// Read the drive again, after that didn't work.
    ReadDrive,
    CheckHardware,
    Verify,
    RecoveryKey(Secret),
    OpenSecrets,
    /// Add this computer to the owner's repository.
    Push(bool),

    PickDisk(String),
    LookForDisks,

    Encrypt(bool),
    Passphrase(Secret),
    PassphraseAgain(Secret),
    Install,

    Yes,
    No,

    ShowDetails(bool),
    CopyDetails,
    Retry,
    OtherDisk,
    Restart,
}

/// Something that has to be fetched, and how that is going.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Load<T> {
    /// Nobody has asked yet.
    #[default]
    Idle,
    Waiting(Ticket, Progress),
    Ready(T),
    Failed(Trouble),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            _ => None,
        }
    }
    pub fn trouble(&self) -> Option<&Trouble> {
        match self {
            Load::Failed(trouble) => Some(trouble),
            _ => None,
        }
    }
    pub fn progress(&self) -> Option<&Progress> {
        match self {
            Load::Waiting(_, progress) => Some(progress),
            _ => None,
        }
    }
    pub fn is_waiting(&self) -> bool {
        matches!(self, Load::Waiting(..))
    }
    fn is(&self, ticket: Ticket) -> bool {
        matches!(self, Load::Waiting(mine, _) if *mine == ticket)
    }
    /// Takes an answer, unless it is too late.
    fn take(&mut self, ticket: Ticket, answer: Result<T, Trouble>) -> bool {
        let mine = self.is(ticket);
        if mine {
            *self = match answer {
                Ok(value) => Load::Ready(value),
                Err(trouble) => Load::Failed(trouble),
            };
        }
        mine
    }
    fn report(&mut self, ticket: Ticket, new: &Progress) {
        if let Load::Waiting(mine, progress) = self
            && *mine == ticket
        {
            *progress = new.clone();
        }
    }
    fn lose(&mut self, ticket: Ticket) {
        if self.is(ticket) {
            *self = Load::Failed(lost());
        }
    }
}

fn lost() -> Trouble {
    Trouble::new(
        TroubleKind::Other,
        "A part of the installer stopped without an answer.",
        "Try again. If it happens again, restart from the drive.",
    )
}

/// Where the desktop comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    #[default]
    Drive,
    Repository,
}

/// Something that has to be answered before anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// The last one before the disk is erased. It names the disk and what is on it.
    Erase(Box<Disk>),
    /// Stop in the middle of steps 5 to 7.
    Stop,
}

/// Proof that the owner has answered **Erase and install**. This module makes one in a single place, and the engine's
/// process another one when the order arrives there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmed(());

impl Confirmed {
    pub(crate) fn in_the_window() -> Confirmed {
        Confirmed(())
    }
}

/// Something the owner should know, above the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    /// The page that says more.
    pub about: Option<Page>,
}

/// Steps 5 to 7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    ticket: Ticket,
    order: Box<Order>,
    pub step: Step,
    pub progress: Progress,
    /// The owner asked to stop, and the current part is being finished.
    pub stopping: bool,
    pub failed: Option<Trouble>,
}

impl Work {
    pub fn disk(&self) -> &Disk {
        &self.order.disk
    }
    pub fn is_running(&self) -> bool {
        self.failed.is_none()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    page: Page,
    /// Where the owner was before looking at a page whose turn it isn't yet. The way on and the way back lead there.
    came_from: Option<Page>,
    tickets: u64,

    pub hardware: Load<Hardware>,
    pub drive: Load<Drive>,
    /// `None` until somebody has looked.
    pub network: Option<NetworkState>,
    /// The Wi-Fi networks as the list has them. It holds still while the pointer or the keyboard is in it.
    networks: Vec<WifiNetwork>,
    pointer_in_networks: bool,
    keyboard_in_networks: bool,

    /// The keyboard layout that the owner has chosen.
    layout: Option<doma_layouts::Layout>,
    pub time_zone: Option<String>,
    pub zones: Option<std::sync::Arc<doma_toolkit::zones::Zones>>,
    pub zone_query: String,
    pub zone_rows: Vec<usize>,
    /// What the live desktop was told last.
    typed_with: Option<String>,

    pub source: Source,
    pub picked_network: Option<String>,
    pub network_password: Secret,
    pub joining: Load<()>,
    pub looking: Load<()>,

    pub address: String,
    pub words: Secret,
    /// What they show of Doma Keys. It is only fetched together with the versions.
    pub keys: Load<Option<KeysThere>>,
    /// What the owner has said about that.
    brings_them: Option<bool>,
    /// The recovery key is the words of the page before, and nobody has typed it for the secrets.
    is_guessed: bool,
    pub key: Load<String>,
    pub versions: Load<Vec<Version>>,
    pub version: Option<String>,
    offer: Load<Offer>,

    /// The computer in the owner's profile whose place this one takes. `None` if there is none in it.
    pub known: Option<String>,
    computer_name: Typed,
    without: BTreeSet<String>,

    pub full_name: String,
    login: Typed,
    pub password: Secret,
    pub password_again: Secret,

    /// What `verified` is about.
    wanted: Option<Wanted>,
    pub verified: Load<()>,
    pub recovery_key: Secret,
    pub secrets: Load<()>,
    not_pushed: bool,

    pub disks: Load<Vec<Disk>>,
    disk: Option<String>,
    pub plan: Load<Plan>,

    unencrypted: bool,
    pub passphrase: Secret,
    pub passphrase_again: Secret,

    question: Option<Question>,
    notice: Option<Notice>,
    pub work: Option<Work>,
    /// The model of the disk that isn't what it was any more.
    erased: Option<String>,
    pub installed: Option<Installed>,
    pub details: bool,
    pub restarting: Load<()>,
    /// The owner has closed the window. Nothing starts any more.
    closed: bool,
}

/// A field that is filled in for the owner until they type something themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Typed {
    text: String,
    by_owner: bool,
}

impl Typed {
    fn suggest(&mut self, text: impl FnOnce() -> String) {
        if !self.by_owner {
            self.text = text();
        }
    }
    fn type_in(&mut self, text: String) {
        // An emptied field takes suggestions again.
        self.by_owner = !text.is_empty();
        self.text = text;
    }
}

impl Model {
    /// Opens at once. Everything that has to be read is asked for and arrives later.
    pub fn start(saved: Option<&serde_json::Value>) -> (Model, Vec<Do>) {
        let mut model = Model::default();
        if let Some(saved) = saved {
            model.restore(Saved::read(saved));
        }
        let mut out = Vec::new();
        model.check_hardware(&mut out);
        model.read_drive(&mut out);
        model.look_for_disks(&mut out);
        if model.source == Source::Repository {
            model.fetch_key(&mut out);
            if model.page == Page::Repository {
                model.connect(&mut out);
            }
        }
        (model, out)
    }

    /// The owner did something. What doesn't fit the moment, such as a late click, does nothing.
    pub fn act(&mut self, act: Act) -> Vec<Do> {
        let mut out = Vec::new();
        if self.closed {
            return out;
        }
        if self.question.is_some() {
            // Nothing behind an open question can be used.
            match act {
                Act::Yes => self.yes(&mut out),
                Act::No | Act::Cancel => self.question = None,
                _ => {}
            }
        } else if self.work.is_some() {
            self.act_at_work(act, &mut out);
        } else if self.installed.is_some() {
            match act {
                _ if self.restarting.is_waiting() => {}
                Act::Restart => {
                    let ticket = self.ask(&mut out, Ask::Restart);
                    self.restarting = Load::Waiting(ticket, Progress::default());
                }
                // The live desktop goes on, and can be restarted at any time.
                Act::Cancel => self.close(&mut out),
                _ => {}
            }
        } else {
            self.act_before(act, &mut out);
            if !self.closed && self.work.is_none() {
                self.keep_up(&mut out);
            }
        }
        out
    }

    /// Steps 1 to 4, when no disk has changed.
    fn act_before(&mut self, act: Act, out: &mut Vec<Do>) {
        match act {
            Act::Next => self.next(),
            Act::Back => self.back(),
            Act::Go(page) if self.reachable(page) => self.go(page),
            Act::Cancel => {
                self.stop_everything(out);
                self.close(out);
            }

            Act::Source(source) if source != self.source => {
                self.source = source;
                self.other_desktop();
                if source == Source::Repository {
                    self.fetch_key(out);
                }
            }
            Act::Layout(layout) => self.choose_layout(layout, out),
            Act::TimeZone(zone)
                if self.page == Page::TimeZone && jiff::tz::TimeZone::get(&zone).is_ok() =>
            {
                self.time_zone = Some(zone)
            }
            Act::FindZone(query) if self.page == Page::TimeZone => {
                self.time_zone = None;
                self.find_zones(query);
            }
            Act::ShowNetworks if self.needs_network() => self.turn_to(Page::Network),
            Act::PickNetwork(id) if self.wifi_network(&id).is_some() => {
                if self.picked_network.as_ref() != Some(&id) {
                    self.network_password = Secret::default();
                    self.drop_load(out, |m| &mut m.joining);
                }
                self.picked_network = Some(id);
            }
            Act::NetworkPassword(password) => {
                self.network_password = password;
                forget_failure(&mut self.joining);
            }
            Act::Join => self.join(out),
            Act::LookForNetworks if !self.looking.is_waiting() => {
                let ticket = self.ask(out, Ask::LookForNetworks);
                self.looking = Load::Waiting(ticket, Progress::default());
            }

            Act::Address(address) if address != self.address => {
                self.address = address;
                self.drop_load(out, |m| &mut m.keys);
                self.drop_load(out, |m| &mut m.versions);
                self.drop_load(out, |m| &mut m.offer);
                self.version = None;
                self.other_desktop();
            }
            Act::Words(words) => {
                self.words = words;
                self.brings_them = None;
                self.drop_load(out, |m| &mut m.keys);
                if self.is_guessed {
                    // Whatever they were, nobody has typed them for the secrets.
                    self.recovery_key = Default::default();
                    self.drop_load(out, |m| &mut m.secrets);
                }
            }
            Act::Keys(bring) => self.brings_them = Some(bring),
            Act::CopyKey => out.extend(self.key.ready().cloned().map(Do::Copy)),
            Act::Connect => self.connect(out),
            Act::PickVersion(id) => self.pick_version(id, out),

            Act::PickComputer(name) => {
                let new = name.is_empty() && self.offer().is_some_and(|offer| offer.independent);
                if new || self.computer(&name).is_some() {
                    let computer = (!new).then_some(name);
                    if self.known != computer {
                        self.time_zone = None;
                        // There is one paper for everything.
                        self.recovery_key = self.words.clone();
                        self.is_guessed = true;
                        self.drop_load(out, |m| &mut m.secrets);
                    }
                    self.known = computer;
                }
            }
            Act::ComputerName(name) => self.computer_name.type_in(name),
            Act::App { name, wanted: true } => {
                self.without.remove(&name);
            }
            Act::App {
                name,
                wanted: false,
            } if self.offered_apps().iter().any(|app| app.name == name) => {
                self.without.insert(name);
            }

            Act::FullName(name) => {
                self.full_name = name;
                let login = words::suggested_login(&self.full_name);
                self.login.suggest(|| login);
            }
            Act::Login(login) => self.login.type_in(login),
            Act::Password(password) => self.password = password,
            Act::PasswordAgain(password) => self.password_again = password,

            Act::ReadDrive if matches!(self.drive, Load::Failed(_)) => {
                self.read_drive(out);
                // Whatever was in the way there was often in the way here, too.
                if matches!(self.hardware, Load::Failed(_)) {
                    self.check_hardware(out);
                }
                if matches!(self.disks, Load::Failed(_)) {
                    self.look_for_disks(out);
                }
            }
            Act::CheckHardware if !self.hardware.is_waiting() => self.check_hardware(out),
            Act::Verify if self.verified.trouble().is_some() => self.verified = Load::Idle,
            Act::Push(push) => self.not_pushed = !push,
            Act::RecoveryKey(key) => {
                self.recovery_key = key;
                self.is_guessed = false;
                self.drop_load(out, |m| &mut m.secrets);
            }
            Act::OpenSecrets => self.open_secrets(out),

            Act::PickDisk(id) => self.pick_disk(id, out),
            Act::LookForDisks if !self.disks.is_waiting() => self.look_for_disks(out),

            Act::Encrypt(encrypted) if self.unencrypted == encrypted => {
                self.unencrypted = !encrypted;
                self.make_plan(out);
            }
            Act::Passphrase(passphrase) => self.passphrase = passphrase,
            Act::PassphraseAgain(passphrase) => self.passphrase_again = passphrase,
            Act::Install => {
                if self.page == Page::Confirm
                    && self.obstacle().is_none()
                    && let Some(disk) = self.disk()
                {
                    self.question = Some(Question::Erase(Box::new(disk.clone())));
                }
            }
            _ => {}
        }
    }

    /// Steps 5 to 7, while they run and after they failed.
    fn act_at_work(&mut self, act: Act, out: &mut Vec<Do>) {
        let Some(work) = &mut self.work else { return };
        match act {
            Act::ShowDetails(show) => self.details = show,
            Act::CopyDetails => {
                if let Some(trouble) = &work.failed {
                    let parts = [&trouble.message, &trouble.fix, &trouble.details];
                    let parts: Vec<&str> = parts
                        .iter()
                        .map(|p| p.as_str())
                        .filter(|p| !p.is_empty())
                        .collect();
                    out.push(Do::Copy(parts.join("\n\n")));
                }
            }
            Act::Cancel if work.failed.is_some() => self.close(out),
            Act::Cancel if !work.stopping => self.question = Some(Question::Stop),
            // The owner has confirmed this very disk, and it is still the one in the order.
            Act::Retry if work.failed.is_some() => {
                let order = work.order.clone();
                self.begin(order, out);
            }
            Act::OtherDisk if work.failed.is_some() => {
                self.work = None;
                self.disk = None;
                self.plan = Load::Idle;
                self.details = false;
                self.look_for_disks(out);
                self.turn_to(Page::Disk);
            }
            _ => {}
        }
    }

    fn close(&mut self, out: &mut Vec<Do>) {
        self.closed = true;
        out.push(Do::Close);
    }

    fn yes(&mut self, out: &mut Vec<Do>) {
        match self.question.take() {
            Some(Question::Erase(disk)) => {
                // The list can have changed while the question was open.
                if self.disk() != Some(&*disk) || self.obstacle().is_some() {
                    return;
                }
                if let Some(order) = self.order(*disk, Confirmed(())) {
                    self.begin(Box::new(order), out);
                }
            }
            Some(Question::Stop) => {
                if let Some(work) = &mut self.work
                    && work.is_running()
                {
                    work.stopping = true;
                    out.push(Do::Stop(work.ticket));
                }
            }
            None => {}
        }
    }

    fn order(&self, disk: Disk, confirmed: Confirmed) -> Option<Order> {
        Some(Order {
            wanted: self.wanted()?,
            account: Account {
                full_name: self.full_name().trim().into(),
                login: self.login().into(),
                password: self.password.clone(),
            },
            disk,
            passphrase: self.encrypted().then(|| self.passphrase.clone()),
            recovery_key: self.secrets.ready().map(|()| self.recovery_key.clone()),
            push: self.pushed_version().is_some(),
            keys: self.brings_keys().then(|| self.words.clone()),
            confirmed,
        })
    }

    /// Hands out the one request that writes.
    fn begin(&mut self, order: Box<Order>, out: &mut Vec<Do>) {
        self.stop_everything(out);
        self.notice = None;
        self.details = false;
        let ticket = self.ask(out, Ask::Install(order.clone()));
        self.work = Some(Work {
            ticket,
            order,
            step: Step::Partition,
            progress: Progress::default(),
            stopping: false,
            failed: None,
        });
    }

    /// Something came back.
    pub fn hear(&mut self, news: News) -> Vec<Do> {
        let mut out = Vec::new();
        match news {
            News::Report(ticket, report) => self.hear_report(ticket, report),
            News::Answer(ticket, answer) => self.hear_answer(ticket, *answer, &mut out),
            News::Lost(ticket) => self.hear_lost(ticket),
            News::Network(network) => self.hear_network(*network),
            News::NotTyped => self.typing_failed(),
            News::Minute => {}
            News::Zones(zones) => {
                self.zone_rows = zones.find(&self.zone_query);
                self.zones = Some(zones);
            }
        }
        if self.work.is_none() && self.installed.is_none() && !self.closed {
            self.keep_up(&mut out);
        }
        out
    }

    fn hear_report(&mut self, ticket: Ticket, report: Report) {
        if let Some(work) = &mut self.work
            && work.ticket == ticket
            && work.is_running()
        {
            match report {
                Report::Step(step, progress) if step >= work.step => {
                    (work.step, work.progress) = (step, progress);
                }
                Report::Progress(progress) => work.progress = progress,
                Report::DiskChanged => self.erased = Some(work.order.disk.model.clone()),
                Report::Step(..) => {}
            }
        } else if let Report::Progress(progress) = report {
            self.hardware.report(ticket, &progress);
            self.drive.report(ticket, &progress);
            self.versions.report(ticket, &progress);
            self.keys.report(ticket, &progress);
            self.offer.report(ticket, &progress);
            self.verified.report(ticket, &progress);
            self.disks.report(ticket, &progress);
        }
    }

    fn hear_answer(&mut self, ticket: Ticket, answer: Answer, out: &mut Vec<Do>) {
        match answer {
            Answer::Hardware(answer) => {
                if self.hardware.take(ticket, answer) {
                    self.suggest_names();
                }
            }
            Answer::Drive(answer) => {
                if self.drive.take(ticket, answer) {
                    self.offer_arrived();
                }
            }
            Answer::GitKey(answer) => {
                self.key.take(ticket, answer);
            }
            Answer::Versions(answer) => {
                if self.versions.take(ticket, answer) {
                    if self.versions.ready().is_some() && !self.words.is_empty() {
                        let words = self.words.clone();
                        self.recovery_key = words.clone();
                        self.is_guessed = true;
                        let ticket = self.ask(out, Ask::Keys { words });
                        self.keys = Load::Waiting(ticket, Progress::default());
                    }
                    let versions = self.versions.ready().map_or(&[][..], Vec::as_slice);
                    // After a restart, the version from before is still picked if it is there.
                    let before = self
                        .version
                        .take()
                        .filter(|id| versions.iter().any(|v| v.id == *id));
                    if let Some(id) = before.or_else(|| versions.first().map(|v| v.id.clone())) {
                        self.pick_version(id, out);
                    }
                }
            }
            Answer::Offer(answer) => {
                if self.offer.take(ticket, answer) {
                    // The layout that was chosen before was for typing the address.
                    self.layout = None;
                    self.offer_arrived();
                }
            }
            Answer::Keys(answer) => {
                self.keys.take(ticket, answer);
            }
            Answer::Verified(answer) => {
                self.verified.take(ticket, answer);
            }
            Answer::RecoveryKey(answer) => {
                if self.secrets.take(ticket, answer)
                    && self.secrets.trouble().is_some()
                    && self.is_guessed
                {
                    // The profile has another paper.
                    self.recovery_key = Default::default();
                    self.secrets = Load::Idle;
                }
            }
            Answer::Disks(answer) => {
                if self.disks.take(ticket, answer) {
                    self.disks_changed(out);
                }
            }
            Answer::Plan(answer) => {
                self.plan.take(ticket, answer);
            }
            Answer::Installed(answer) => self.hear_installed(ticket, answer, out),
            Answer::Joined(answer) => {
                if self.joining.take(ticket, answer) && self.joining.ready().is_some() {
                    self.network_password = Secret::default();
                }
            }
            Answer::Looked(answer) => {
                self.looking.take(ticket, answer);
            }
            Answer::Restarting(answer) => {
                self.restarting.take(ticket, answer);
            }
        }
    }

    fn hear_installed(
        &mut self,
        ticket: Ticket,
        answer: Result<Installed, Trouble>,
        out: &mut Vec<Do>,
    ) {
        let Some(work) = &mut self.work else { return };
        if work.ticket != ticket || !work.is_running() {
            return;
        }
        self.question = None;
        match answer {
            Ok(installed) => {
                self.installed = Some(installed);
                self.work = None;
                self.forget_secrets();
            }
            Err(trouble) if trouble.kind == TroubleKind::Cancelled && self.erased.is_none() => {
                // Stopped in time.
                self.work = None;
                self.look_for_disks(out);
                self.turn_to(Page::Confirm);
                self.notice = Some(Notice {
                    text: format!("The installation was stopped. {}", words::UNTOUCHED),
                    about: None,
                });
            }
            Err(mut trouble) => {
                if trouble.kind == TroubleKind::Cancelled {
                    trouble.message = "You stopped the installation.".into();
                    trouble.fix.clear();
                }
                work.stopping = false;
                work.failed = Some(trouble);
            }
        }
    }

    fn hear_lost(&mut self, ticket: Ticket) {
        if let Some(work) = &mut self.work
            && work.ticket == ticket
            && work.is_running()
        {
            self.question = None;
            work.stopping = false;
            work.failed = Some(lost());
            // Nobody can say how far it got, so assume the worst.
            self.erased = Some(work.order.disk.model.clone());
            return;
        }
        self.hardware.lose(ticket);
        self.drive.lose(ticket);
        self.key.lose(ticket);
        self.versions.lose(ticket);
        self.keys.lose(ticket);
        self.offer.lose(ticket);
        self.verified.lose(ticket);
        self.secrets.lose(ticket);
        self.disks.lose(ticket);
        self.plan.lose(ticket);
        self.joining.lose(ticket);
        self.looking.lose(ticket);
        self.restarting.lose(ticket);
    }

    pub fn pointer_in_networks(&mut self, there: bool) {
        self.pointer_in_networks = there;
        self.arrange_networks();
    }

    pub fn keyboard_in_networks(&mut self, there: bool) {
        self.keyboard_in_networks = there;
        self.arrange_networks();
    }

    fn arrange_networks(&mut self) {
        let wifi = self
            .network
            .as_ref()
            .and_then(|network| network.wifi.as_ref());
        let now = wifi.map_or(&[][..], |wifi| &wifi.networks);
        self.networks = if self.pointer_in_networks || self.keyboard_in_networks {
            let gone = |network: &mut WifiNetwork| {
                network.waves = None;
                network.link = Link::Off;
            };
            let (still, new) = hold_still(&self.networks, now, |network| network.id.as_str(), gone);
            [still, new].concat()
        } else {
            now.to_vec()
        };
    }

    fn hear_network(&mut self, network: NetworkState) {
        let was_online = self.is_online();
        self.network = Some(network);
        self.arrange_networks();
        if self
            .picked_network
            .as_deref()
            .is_some_and(|id| self.wifi_network(id).is_none())
        {
            self.picked_network = None;
            self.network_password = Secret::default();
        }
        if self.picked_network.is_none() {
            let connected = self
                .wifi_networks()
                .iter()
                .find(|network| network.link == Link::On);
            self.picked_network = connected.map(|network| network.id.clone());
        }
        // A download that broke off goes on by itself.
        if !was_online
            && self.is_online()
            && self
                .verified
                .trouble()
                .is_some_and(|t| t.kind == TroubleKind::Network)
        {
            self.verified = Load::Idle;
        }
    }

    fn ask(&mut self, out: &mut Vec<Do>, ask: Ask) -> Ticket {
        self.tickets += 1;
        let ticket = Ticket(self.tickets);
        out.push(Do::Ask(ticket, ask));
        ticket
    }

    /// Forgets something that was fetched, and stops fetching it.
    fn drop_load<T>(&mut self, out: &mut Vec<Do>, slot: impl FnOnce(&mut Model) -> &mut Load<T>) {
        if let Load::Waiting(ticket, _) = std::mem::take(slot(self)) {
            out.push(Do::Stop(ticket));
        }
    }

    fn stop_everything(&mut self, out: &mut Vec<Do>) {
        fn stop<T>(load: &mut Load<T>, out: &mut Vec<Do>) {
            if let Load::Waiting(ticket, _) = load {
                out.push(Do::Stop(*ticket));
                *load = Load::Idle;
            }
        }
        stop(&mut self.hardware, out);
        stop(&mut self.drive, out);
        stop(&mut self.key, out);
        stop(&mut self.versions, out);
        stop(&mut self.keys, out);
        stop(&mut self.offer, out);
        stop(&mut self.verified, out);
        stop(&mut self.secrets, out);
        stop(&mut self.disks, out);
        stop(&mut self.plan, out);
        stop(&mut self.joining, out);
        stop(&mut self.looking, out);
    }

    fn read_drive(&mut self, out: &mut Vec<Do>) {
        let ticket = self.ask(out, Ask::Drive);
        self.drive = Load::Waiting(ticket, Progress::default());
    }

    fn check_hardware(&mut self, out: &mut Vec<Do>) {
        let ticket = self.ask(out, Ask::Hardware);
        self.hardware = Load::Waiting(ticket, Progress::default());
    }

    fn look_for_disks(&mut self, out: &mut Vec<Do>) {
        self.drop_load(out, |m| &mut m.disks);
        let ticket = self.ask(out, Ask::Disks);
        self.disks = Load::Waiting(ticket, Progress::default());
    }

    fn fetch_key(&mut self, out: &mut Vec<Do>) {
        if matches!(self.key, Load::Idle | Load::Failed(_)) {
            let ticket = self.ask(out, Ask::GitKey);
            self.key = Load::Waiting(ticket, Progress::default());
        }
    }

    fn join(&mut self, out: &mut Vec<Do>) {
        if !self.can_join() {
            return;
        }
        let Some(network) = self.picked_network.clone() else {
            return;
        };
        let password = (!self.network_password.is_empty()).then(|| self.network_password.clone());
        let ticket = self.ask(out, Ask::Join { network, password });
        self.joining = Load::Waiting(ticket, Progress::default());
    }

    fn connect(&mut self, out: &mut Vec<Do>) {
        let address = self.address.trim().to_string();
        if address.is_empty() || self.versions.is_waiting() {
            return;
        }
        self.fetch_key(out);
        self.drop_load(out, |m| &mut m.offer);
        // The engine fetches the repository anew, and nothing that it verified before counts any more.
        self.drop_load(out, |m| &mut m.verified);
        self.drop_load(out, |m| &mut m.keys);
        self.wanted = None;
        let words = (!self.words.is_empty()).then(|| self.words.clone());
        let ticket = self.ask(out, Ask::Versions { address, words });
        self.versions = Load::Waiting(ticket, Progress::default());
    }

    fn pick_version(&mut self, id: String, out: &mut Vec<Do>) {
        let known = self
            .versions
            .ready()
            .is_some_and(|versions| versions.iter().any(|v| v.id == id));
        let again = self.version.as_ref() == Some(&id) && self.offer.trouble().is_none();
        if !known || (again && !matches!(self.offer, Load::Idle)) {
            return;
        }
        self.drop_load(out, |m| &mut m.offer);
        let ask = Ask::Offer {
            address: self.address.trim().into(),
            version: id.clone(),
        };
        let ticket = self.ask(out, ask);
        self.offer = Load::Waiting(ticket, Progress::default());
        if self.version.as_ref() != Some(&id) {
            self.time_zone = None;
        }
        self.version = Some(id);
    }

    fn open_secrets(&mut self, out: &mut Vec<Do>) {
        if self.locked_secrets()
            && !self.recovery_key.is_empty()
            && matches!(self.secrets, Load::Idle | Load::Failed(_))
            && let Some(wanted) = self.wanted()
        {
            let ticket = self.ask(
                out,
                Ask::RecoveryKey {
                    wanted,
                    key: self.recovery_key.clone(),
                },
            );
            self.secrets = Load::Waiting(ticket, Progress::default());
        }
    }

    fn pick_disk(&mut self, id: String, out: &mut Vec<Do>) {
        let fine = |disk: &Disk| disk.id == id && disk.refused.is_none();
        if self.disk.as_ref() != Some(&id)
            && self
                .disks
                .ready()
                .is_some_and(|disks| disks.iter().any(fine))
        {
            self.disk = Some(id);
            self.make_plan(out);
        }
    }

    fn make_plan(&mut self, out: &mut Vec<Do>) {
        self.drop_load(out, |m| &mut m.plan);
        if let Some(disk) = self.disk().cloned() {
            let ticket = self.ask(
                out,
                Ask::Plan {
                    disk,
                    encrypted: self.encrypted(),
                },
            );
            self.plan = Load::Waiting(ticket, Progress::default());
        }
    }

    /// The list was read again. A disk that is gone or different isn't the one that was chosen.
    fn disks_changed(&mut self, out: &mut Vec<Do>) {
        let Some(id) = self.disk.clone() else { return };
        if self.disk().is_some() {
            if self.question.is_none() {
                self.make_plan(out);
            }
            return;
        }
        let was_in_use = matches!(self.page, Page::Confirm) || self.question.is_some();
        self.disk = None;
        self.drop_load(out, |m| &mut m.plan);
        self.question = None;
        if was_in_use {
            self.turn_to(Page::Disk);
            self.notice = Some(Notice {
                text: format!("The disk you chose isn't there any more ({id}). Choose again."),
                about: None,
            });
        }
    }

    /// Another desktop was chosen: nothing that followed from the old one counts any more.
    fn other_desktop(&mut self) {
        self.time_zone = None;
        self.known = None;
        self.without.clear();
        self.suggest_names();
    }

    /// The desktop to install has been read.
    fn offer_arrived(&mut self) {
        let known = self
            .known
            .take()
            .filter(|name| self.computer(name).is_some());
        // Replacement is an explicit choice. Older root profiles offered replacement only.
        let first = || {
            Some(
                self.offer()
                    .filter(|o| !o.independent)?
                    .computers
                    .first()?
                    .name
                    .clone(),
            )
        };
        self.known = known.or_else(first);
        self.suggest_names();
    }

    fn suggest_names(&mut self) {
        let model = self
            .hardware
            .ready()
            .map_or("", |hardware| hardware.model.as_str());
        let taken: Vec<&str> = self
            .offer()
            .iter()
            .flat_map(|o| &o.computers)
            .map(|c| c.name.as_str())
            .collect();
        let name = words::suggested_computer_name(model, &taken);
        self.computer_name.suggest(|| name);
    }

    /// Starts and stops what follows from the state: the check of the drive runs while the owner fills in the rest.
    fn keep_up(&mut self, out: &mut Vec<Do>) {
        self.follow_the_keyboard(out);
        if self.page > Page::TimeZone && self.came_from.is_none() {
            let wanted = self.wanted();
            if wanted != self.wanted {
                self.drop_load(out, |m| &mut m.verified);
                self.drop_load(out, |m| &mut m.secrets);
                self.wanted = wanted;
            }
            if matches!(self.verified, Load::Idle)
                && let Some(wanted) = self.wanted.clone()
            {
                let ticket = self.ask(out, Ask::Verify(wanted));
                self.verified = Load::Waiting(ticket, Progress::default());
                // The words of the page before may open these as well.
                if self.is_guessed {
                    self.open_secrets(out);
                }
            }
        }
    }

    /// Passwords stay in memory only as long as something needs them.
    fn forget_secrets(&mut self) {
        for secret in [
            &mut self.password,
            &mut self.password_again,
            &mut self.passphrase,
            &mut self.passphrase_again,
            &mut self.recovery_key,
            &mut self.words,
            &mut self.network_password,
        ] {
            *secret = Secret::default();
        }
    }
}

/// Typing again puts the message about the last attempt away.
fn forget_failure<T>(load: &mut Load<T>) {
    if matches!(load, Load::Failed(_)) {
        *load = Load::Idle;
    }
}
