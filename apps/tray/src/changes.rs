//! **Your changes** (docs/DESIGN.md, "The tray"), without anything that draws it.
//!
//! [`Changes`] is told what the owner does ([`Action`]) and what the services say ([`Heard`]), and answers with what it
//! wants done ([`Ask`]). [`Changes::shown`] says what stands in the window, word for word.

use crate::alert::{self, Alert, Choice};
use crate::diff;
use crate::service::{Ask, Call, Code, Failure, Heard, Reply, Service, Signal, needs_restart};
use crate::words::{and, count, on_day, plain, since, slug, title};
use doma_bus::types::{Answer, Incoming, Pending, PendingState, Status, Uncommitted, Version};
use doma_profile::Activation;
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// What the owner does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    GetChanges,
    /// Builds what isn't active yet. Also **Retry**.
    Build,
    Activate,
    /// Takes the change with this key out of the profile.
    Undo(String),
    /// Shows what a failed build said, or hides it again.
    Details(String),
    Restart,
    /// Ticks a change, or takes the tick away, by its ID.
    Tick(String),
    Message(String),
    ShowDiff,
    Commit,
    Push,
    Return,
    KeepVersion,
    /// Which side to keep: the question's ID, and `here`, `there` or `both`.
    Pick(String, String),
    /// Takes the changes, with the answers as they are.
    Take,
    Choose(Choice),
    /// Closes a window. Closing the main one ends the app, which is up to the app.
    Close(Window),
    /// Asks again after something couldn't be read.
    Again,
    /// The owner is looking at the window.
    Seen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Main,
    Diff,
    /// The questions of **Get changes**.
    Merge,
    Alert,
}

/// The text next to it, and how it is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Plain,
    /// Nothing to do here.
    Soft,
    Good,
    Bad,
}

/// A line of text with a button at its end.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub title: String,
    pub text: String,
    pub tone: Tone,
    pub button: String,
    pub enabled: bool,
}

/// Something that isn't active yet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Waiting {
    pub key: String,
    /// The app it is about.
    pub app: Option<String>,
    pub name: String,
    pub state: String,
    pub tone: Tone,
    /// 0 to 100. `None` without a bar.
    pub percent: Option<u8>,
    /// What went wrong.
    pub error: Option<String>,
    /// The last lines of the build, if the owner wants to see them.
    pub log: Option<String>,
    pub buttons: Vec<WaitingButton>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaitingButton {
    pub id: String,
    pub label: &'static str,
    pub action: Action,
    /// The next step, with a double border.
    pub main: bool,
}

/// Something that isn't committed.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// For [`Action::Tick`].
    pub id: String,
    /// `tray.change.app-blender`
    pub control: String,
    pub key: String,
    pub text: String,
    pub ticked: bool,
}

/// The version on a visit.
#[derive(Debug, Clone, PartialEq)]
pub struct VisitBar {
    pub title: String,
    pub enabled: bool,
}

/// Everything in the main window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub visit: Option<VisitBar>,
    /// Something the owner should know, above everything else, and whether asking again can help.
    pub notice: Option<(String, bool)>,
    pub new: Line,
    pub waiting: Vec<Waiting>,
    /// In place of an empty list.
    pub waiting_empty: String,
    pub changes: Vec<Row>,
    pub changes_empty: String,
    pub message: String,
    pub hint: &'static str,
    pub can_show_diff: bool,
    pub can_commit: bool,
    pub not_pushed: Line,
}

/// Everything in the window of **Get changes**.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MergeShown {
    /// `2 versions from thinkpad would change this on desktop:`
    pub text: String,
    pub changes: Vec<String>,
    pub questions: Vec<Asked>,
    pub note: String,
    pub tone: Tone,
    pub percent: Option<u8>,
    pub can_take: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub id: String,
    /// `Both computers changed night light`
    pub title: String,
    pub sides: Vec<Side>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    /// `merge.mine`, and `merge.mine.2` for the second question.
    pub control: String,
    pub keep: &'static str,
    pub text: String,
    /// The computer it comes from.
    pub from: String,
    pub picked: bool,
}

/// Everything in the window **Diff**.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffShown {
    pub files: Vec<diff::File>,
    /// In place of an empty list.
    pub empty: String,
    pub footer: String,
}

/// What survives a restart of the app.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub message: String,
    pub left_out: BTreeSet<String>,
    pub diff: bool,
    /// The answers so far, while **Get changes** is open.
    pub merge: Option<BTreeMap<String, String>>,
    pub checked: Option<String>,
}

#[derive(Debug, Default)]
struct Merge {
    incoming: Option<Incoming>,
    picks: BTreeMap<String, String>,
    trouble: Option<String>,
    /// The offer changed while it was being read.
    again: bool,
}

#[derive(Debug, Default)]
struct Diff {
    files: Option<Vec<diff::File>>,
    trouble: Option<String>,
    /// The last version, which the changes are compared with.
    base: Option<String>,
    again: bool,
}

#[derive(Debug, Default)]
pub struct Changes {
    service: Service,
    status: Option<Status>,
    /// Something changed while the status was being read.
    again: bool,
    /// The status on screen is from before the last thing that was done here.
    old: bool,
    trouble: Option<Failure>,
    /// The address of the owner's repository. The outer `None` means that nobody knows yet.
    address: Option<Option<String>>,
    /// Look for new versions as soon as the address is known. Once, when the window opens.
    look_first: bool,
    /// The owner clicked **Get changes**, so show them once some are found.
    show_when_found: bool,
    look_trouble: Option<String>,
    looked: Option<String>,
    pushed: Option<String>,
    /// Nothing has happened for a while, so times are said in a way that stays true.
    rest: bool,
    ticks: u32,
    left_out: BTreeSet<String>,
    message: String,
    details: BTreeSet<String>,
    /// The repository that strangers can't read, or that the owner pushes to anyway.
    checked: Option<String>,
    /// Go on with **Get changes** once the visit is over.
    get_after_visit: bool,
    diff: Option<Diff>,
    merge: Option<Merge>,
    alert: Option<Alert>,
}

const REST_AFTER: Duration = Duration::from_secs(60);

impl Changes {
    /// Opens the window. Nothing has to be there yet.
    pub fn start(saved: Saved) -> (Changes, Vec<Ask>) {
        let mut changes = Changes {
            message: saved.message,
            left_out: saved.left_out,
            checked: saved.checked,
            look_first: true,
            ..Changes::default()
        };
        let mut asks = Vec::new();
        changes.refresh(&mut asks);
        asks.push(changes.service.call(Call::Setup));
        if saved.diff {
            changes.diff = Some(Diff::default());
            changes.load_diff(&mut asks);
        }
        if let Some(picks) = saved.merge {
            changes.merge = Some(Merge {
                picks,
                ..Merge::default()
            });
            changes.load_merge(&mut asks);
        }
        (changes, asks)
    }

    pub fn saved(&self) -> Saved {
        Saved {
            message: self.message.clone(),
            left_out: self.left_out.clone(),
            diff: self.diff.is_some(),
            merge: self.merge.as_ref().map(|merge| merge.picks.clone()),
            checked: self.checked.clone(),
        }
    }

    /// The windows that are open now, the one in front last.
    pub fn windows(&self) -> Vec<Window> {
        let mut open = vec![Window::Main];
        open.extend(self.diff.is_some().then_some(Window::Diff));
        open.extend(self.merge.is_some().then_some(Window::Merge));
        open.extend(self.alert.is_some().then_some(Window::Alert));
        open
    }

    pub fn alert(&self) -> Option<&Alert> {
        self.alert.as_ref()
    }

    /// The owner does something.
    pub fn act(&mut self, action: Action, now: &ZonedDateTime) -> Vec<Ask> {
        let mut asks = Vec::new();
        self.rest = false;
        match action {
            Action::GetChanges => self.get_changes(&mut asks),
            Action::Build => {
                if !self.service.busy(|call| *call == Call::Build) {
                    asks.push(self.service.call(Call::Build));
                }
            }
            Action::Activate => {
                let built = self.built();
                if let Some(snapshot) = built.filter(|_| !self.activating()) {
                    asks.push(self.service.call(Call::Activate(snapshot)));
                }
            }
            Action::Undo(key) => {
                if !self.service.busy(|call| matches!(call, Call::Undo(_))) {
                    // The change is known by its ID while it isn't committed, and by its key afterwards.
                    let mut open = self.uncommitted().iter();
                    let change = open.find(|change| change.difference.key == key);
                    let id = change.map_or(key, |change| change.id.clone());
                    asks.push(self.service.call(Call::Undo(id)));
                }
            }
            Action::Details(key) => {
                if !self.details.remove(&key) {
                    self.details.insert(key);
                }
            }
            Action::Restart => alert::begin_restart(&mut self.service, &mut asks),
            Action::Tick(id) => {
                if !self.left_out.remove(&id) {
                    self.left_out.insert(id);
                }
                self.load_diff(&mut asks);
            }
            Action::Message(text) => self.message = text.replace(['\n', '\r'], " "),
            Action::ShowDiff => {
                self.diff.get_or_insert_default();
                self.load_diff(&mut asks);
            }
            Action::Commit => {
                if self.can_commit() {
                    let commit = Call::Commit {
                        message: self.message.trim().into(),
                        changes: self.picked(),
                    };
                    asks.push(self.service.call(commit));
                }
            }
            Action::Push => self.push(&mut asks),
            Action::Return => self.end_visit(&mut asks),
            Action::KeepVersion => {
                if self.visiting().is_some() && !self.travelling() {
                    asks.push(self.service.call(Call::KeepVersion));
                }
            }
            Action::Pick(question, keep) => {
                if let Some(merge) = &mut self.merge {
                    merge.picks.insert(question, keep);
                }
            }
            Action::Take => self.take(&mut asks),
            Action::Choose(choice) => self.choose(choice, &mut asks),
            Action::Close(window) => self.close(window, &mut asks),
            Action::Again => {
                self.trouble = None;
                self.refresh(&mut asks);
                asks.push(self.service.call(Call::Setup));
            }
            Action::Seen => {}
        }
        self.settle(now, &mut asks);
        asks
    }

    /// A service answered or said something.
    pub fn hear(&mut self, heard: Heard, now: &ZonedDateTime) -> Vec<Ask> {
        let mut asks = Vec::new();
        let signal = match &heard {
            Heard::Signal(signal) => Some(signal.clone()),
            Heard::Answer(..) => None,
        };
        for (call, result) in self.service.hear(heard, &mut asks) {
            self.done(call, result, now, &mut asks);
        }
        match signal {
            Some(Signal::Status) => {
                self.refresh(&mut asks);
                self.load_diff(&mut asks);
                self.load_merge(&mut asks);
            }
            Some(Signal::Setup) => asks.push(self.service.call(Call::Setup)),
            Some(Signal::Gone) => self.trouble = Some(Failure::unavailable()),
            Some(Signal::Here) => {
                self.trouble = None;
                self.refresh(&mut asks);
                self.load_diff(&mut asks);
                self.load_merge(&mut asks);
                asks.push(self.service.call(Call::Setup));
            }
            Some(Signal::Job(_)) | None => {}
        }
        self.settle(now, &mut asks);
        asks
    }

    /// The time asked for with [`Ask::Tick`] has passed.
    pub fn tick(&mut self) {
        self.ticks = self.ticks.saturating_sub(1);
        if self.ticks == 0 {
            self.rest = true;
        }
    }

    /// Asks for one tick if a text in the window won't stay true.
    fn settle(&mut self, now: &ZonedDateTime, asks: &mut Vec<Ask>) {
        let fresh = |time: &Option<String>| {
            time.as_deref()
                .is_some_and(|time| since(time, now, false) != since(time, now, true))
        };
        if !self.rest && self.ticks == 0 && (fresh(&self.looked()) || fresh(&self.pushed)) {
            self.ticks = 1;
            asks.push(Ask::Tick(REST_AFTER));
        }
    }

    // What is known.

    fn uncommitted(&self) -> &[Uncommitted] {
        self.status
            .as_ref()
            .map_or(&[], |status| &status.uncommitted)
    }

    fn pending(&self) -> &[Pending] {
        self.status.as_ref().map_or(&[], |status| &status.pending)
    }

    fn visiting(&self) -> Option<&Version> {
        self.status.as_ref()?.visiting.as_ref()
    }

    fn reachable(&self) -> bool {
        self.trouble.is_none() && self.status.is_some()
    }

    fn incoming(&self) -> usize {
        let found = self.status.iter().flat_map(|status| &status.incoming);
        found.map(|from| from.versions as usize).sum()
    }

    /// The computers that new versions come from: `thinkpad`.
    fn others(&self) -> String {
        let found = self.status.iter().flat_map(|status| &status.incoming);
        let names: Vec<String> = found.map(|from| plain(&from.computer)).collect();
        if names.len() > 3 || names.is_empty() {
            return "your other computers".into();
        }
        and(&names)
    }

    fn looked(&self) -> Option<String> {
        let told = self
            .status
            .as_ref()
            .and_then(|status| status.looked.clone());
        // Both are RFC 3339, but the offsets can differ.
        let time = |text: &Option<String>| text.as_ref()?.parse::<jiff::Timestamp>().ok();
        if time(&told) > time(&self.looked) {
            told
        } else {
            self.looked.clone()
        }
    }

    fn picked(&self) -> Vec<String> {
        let ticked = self.uncommitted().iter().map(|change| &change.id);
        ticked
            .filter(|id| !self.left_out.contains(*id))
            .cloned()
            .collect()
    }

    fn can_commit(&self) -> bool {
        self.reachable()
            && !self.old
            && self.visiting().is_none()
            && !self.message.trim().is_empty()
            && !self.picked().is_empty()
            && !self
                .service
                .busy(|call| matches!(call, Call::Commit { .. } | Call::Undo(_)))
    }

    /// The snapshot that is ready.
    fn built(&self) -> Option<String> {
        let built = self
            .pending()
            .iter()
            .filter(|p| p.state == PendingState::Built);
        built.filter_map(|pending| pending.snapshot.clone()).next()
    }

    fn activating(&self) -> bool {
        self.service.busy(|call| matches!(call, Call::Activate(_)))
            || self.service.under_way("activate").is_some()
    }

    fn travelling(&self) -> bool {
        self.service
            .busy(|call| matches!(call, Call::EndVisit | Call::KeepVersion))
            || self.service.under_way("visit").is_some()
    }

    fn pushing(&self) -> bool {
        self.service
            .busy(|call| matches!(call, Call::Push | Call::CheckRepository(_)))
            || self.service.under_way("push").is_some()
    }

    fn looking(&self) -> bool {
        self.service.busy(|call| *call == Call::Look) || self.service.under_way("look").is_some()
    }

    fn taking(&self) -> bool {
        self.service
            .busy(|call| matches!(call, Call::GetChanges(_)))
    }

    // What the owner sets in motion.

    fn refresh(&mut self, asks: &mut Vec<Ask>) {
        if self.service.busy(|call| *call == Call::Status) {
            self.again = true;
        } else {
            asks.push(self.service.call(Call::Status));
        }
    }

    fn load_diff(&mut self, asks: &mut Vec<Ask>) {
        // An empty list means everything. That is right for the diff with nothing ticked, but never for a commit.
        let mut picked = self.picked();
        if picked.len() == self.uncommitted().len() {
            picked.clear();
        }
        let Some(diff) = &mut self.diff else {
            return;
        };
        if self
            .service
            .busy(|call| matches!(call, Call::Diff(_) | Call::Versions))
        {
            diff.again = true;
            return;
        }
        asks.push(self.service.call(Call::Diff(picked)));
        asks.push(self.service.call(Call::Versions));
    }

    fn load_merge(&mut self, asks: &mut Vec<Ask>) {
        // While the changes are being taken, there is nothing left to ask.
        if self.taking() {
            return;
        }
        let Some(merge) = &mut self.merge else {
            return;
        };
        if self.service.busy(|call| *call == Call::Incoming) {
            merge.again = true;
        } else {
            asks.push(self.service.call(Call::Incoming));
        }
    }

    fn look(&mut self, asks: &mut Vec<Ask>) {
        if !self.looking() {
            asks.push(self.service.call(Call::Look));
        }
    }

    fn no_repository() -> Alert {
        Alert::new(
            "git",
            "Git",
            "There is no repository yet.",
            "Doma keeps your versions in a private Git repository of yours. Settings connects it.",
        )
        .button("Cancel", Choice::Nothing)
        .main("Open Settings", Choice::GitSettings)
    }

    fn get_changes(&mut self, asks: &mut Vec<Ask>) {
        if !self.reachable() || self.merge.is_some() || self.travelling() {
            return;
        }
        if self.incoming() == 0 {
            if self.address == Some(None) {
                self.alert = Some(Self::no_repository());
            } else {
                self.show_when_found = true;
                self.look(asks);
            }
            return;
        }
        if let Some(version) = self.visiting() {
            let text = format!(
                "You are looking at an earlier version, “{}”.",
                title(&version.message)
            );
            self.alert = Some(
                Alert::new(
                    "history",
                    "Get changes",
                    text,
                    "Return to where you were first, then get the changes.",
                )
                .button("Cancel", Choice::Nothing)
                .main("Return", Choice::Return),
            );
            return;
        }
        self.merge = Some(Merge::default());
        self.load_merge(asks);
    }

    fn take(&mut self, asks: &mut Vec<Ask>) {
        if self.taking() || !self.reachable() {
            return;
        }
        let Some(merge) = &mut self.merge else {
            return;
        };
        let Some(incoming) = &merge.incoming else {
            return;
        };
        merge.trouble = None;
        let answers = incoming.questions.iter().map(|question| Answer {
            question: question.id.clone(),
            keep: merge
                .picks
                .get(&question.id)
                .cloned()
                .unwrap_or_else(|| "here".into()),
        });
        let answers = answers.collect();
        asks.push(self.service.call(Call::GetChanges(answers)));
    }

    fn push(&mut self, asks: &mut Vec<Ask>) {
        if self.pushing() || !self.reachable() {
            return;
        }
        if self.incoming() > 0 {
            self.alert = Some(self.others_first());
            return;
        }
        match &self.address {
            Some(None) => self.alert = Some(Self::no_repository()),
            // Everything in the profile goes there, so find out first who else can read it.
            Some(Some(address)) if self.checked.as_ref() != Some(address) => {
                let check = Call::CheckRepository(address.clone());
                asks.push(self.service.call(check));
            }
            _ => asks.push(self.service.call(Call::Push)),
        }
    }

    fn others_first(&self) -> Alert {
        let versions = self.incoming();
        let text = match versions {
            0 => "Another computer pushed first.".into(),
            _ => format!(
                "{} pushed {} first.",
                self.others(),
                count(versions, "version")
            ),
        };
        let mut letters = text.chars();
        // A computer is called what it is called, but a sentence begins with a capital.
        let text = match letters.next() {
            Some(first) if text.starts_with("your ") => {
                first.to_uppercase().chain(letters).collect()
            }
            _ => text,
        };
        Alert::new(
            "computers",
            "Push",
            text,
            "Get them, then push yours on top.",
        )
        .button("Cancel", Choice::Nothing)
        .main("Get changes", Choice::GetChanges)
    }

    fn end_visit(&mut self, asks: &mut Vec<Ask>) {
        if self.visiting().is_some() && !self.travelling() {
            asks.push(self.service.call(Call::EndVisit));
        }
    }

    fn choose(&mut self, choice: Choice, asks: &mut Vec<Ask>) {
        self.alert = None;
        match choice {
            Choice::Nothing => {}
            Choice::GetChanges => self.get_changes(asks),
            Choice::PushAnyway => {
                self.checked = self.address.clone().flatten();
                if !self.pushing() {
                    asks.push(self.service.call(Call::Push));
                }
            }
            Choice::Return => {
                self.get_after_visit = true;
                self.end_visit(asks);
            }
            Choice::Restart => alert::begin_restart(&mut self.service, asks),
            Choice::RestartKnowing => asks.push(self.service.call(Call::Restart { anyway: false })),
            Choice::RestartAnyway => asks.push(self.service.call(Call::Restart { anyway: true })),
            Choice::ShowInFiles => asks.push(self.service.call(Call::OpenApp("files", Vec::new()))),
            Choice::GitSettings => {
                asks.push(
                    self.service
                        .call(Call::OpenApp("settings", vec!["doma:settings/git".into()])),
                );
            }
        }
    }

    fn close(&mut self, window: Window, asks: &mut Vec<Ask>) {
        match window {
            Window::Main => {}
            Window::Diff => self.diff = None,
            Window::Alert => self.alert = None,
            Window::Merge => {
                // If it is too late to stop it, the changes arrive all the same.
                let job = self
                    .service
                    .id_of(|call| matches!(call, Call::GetChanges(_)));
                if let Some(id) = job.map(str::to_owned) {
                    asks.push(self.service.call(Call::Cancel(id)));
                }
                self.merge = None;
            }
        }
    }

    // What came of it.

    fn done(
        &mut self,
        call: Call,
        result: Result<Reply, Failure>,
        now: &ZonedDateTime,
        asks: &mut Vec<Ask>,
    ) {
        if let Err(failure) = &result
            && failure.code == Code::Unavailable
        {
            self.trouble = Some(failure.clone());
        }
        if let Some(alert) = alert::go_on_restarting(&mut self.service, asks, &call, &result) {
            self.alert = Some(alert);
            return;
        }
        match (call, result) {
            (Call::Status, result) => self.has_status(result, asks),
            (Call::Setup, Ok(Reply::Setup(setup))) => {
                let address = setup
                    .git
                    .private
                    .filter(|address| !address.trim().is_empty());
                let look = std::mem::take(&mut self.look_first) && address.is_some();
                self.address = Some(address);
                if look {
                    self.look(asks);
                }
            }
            (Call::Diff(_), result) => {
                if let Some(diff) = &mut self.diff {
                    match result {
                        Ok(Reply::Text(text)) => {
                            diff.files = Some(diff::files(&text));
                            diff.trouble = None;
                        }
                        Ok(_) => {}
                        Err(failure) => diff.trouble = Some(failure.text),
                    }
                }
                self.diff_again(asks);
            }
            (Call::Versions, result) => {
                if let (Some(diff), Ok(Reply::Versions(versions))) = (&mut self.diff, result) {
                    let last = versions.iter().find(|version| !version.local);
                    diff.base = last.map(|version| title(&version.message));
                }
                self.diff_again(asks);
            }
            (Call::Look, result) => self.has_looked(result, now, asks),
            (Call::Incoming, result) => self.has_incoming(result, asks),
            (Call::GetChanges(_), result) => self.has_taken(result, asks),
            (Call::Commit { message, .. }, result) => match result {
                Ok(_) => {
                    // Unless the owner is already writing the next one.
                    if self.message.trim() == message {
                        self.message.clear();
                    }
                    self.pushed = None;
                    self.changed_here(asks);
                }
                Err(failure) => self.failed("Commit", &failure, asks),
            },
            (Call::Undo(_), result) => match result {
                Ok(_) => self.changed_here(asks),
                Err(failure) => self.failed("Undo", &failure, asks),
            },
            (Call::Build, Err(failure)) => {
                // What went wrong with a build stands next to it.
                if failure.code != Code::BuildFailed {
                    self.failed("Build", &failure, asks);
                }
                self.refresh(asks);
            }
            (Call::Activate(_), result) => match result {
                Ok(Reply::Finished(result)) => {
                    if needs_restart(result.as_ref()) {
                        self.alert = Some(Alert::restart("This starts after a restart."));
                    }
                    self.changed_here(asks);
                }
                Ok(_) => self.changed_here(asks),
                Err(failure) => self.failed("Activate", &failure, asks),
            },
            (Call::CheckRepository(address), result) => self.has_checked(address, result, asks),
            (Call::Push, result) => match result {
                Ok(_) => {
                    self.pushed = Some(now.timestamp().to_string());
                    self.changed_here(asks);
                }
                Err(failure) if failure.code == Code::NeedsChanges => {
                    self.refresh(asks);
                    self.alert = Some(self.others_first());
                }
                Err(failure) => self.failed("Push", &failure, asks),
            },
            (Call::EndVisit, result) => {
                let get = std::mem::take(&mut self.get_after_visit);
                match result {
                    Ok(reply) => {
                        if matches!(&reply, Reply::Finished(result) if needs_restart(result.as_ref()))
                        {
                            self.alert = Some(Alert::restart("You are back after a restart."));
                        } else if get {
                            self.merge = Some(Merge::default());
                            self.load_merge(asks);
                        }
                        self.changed_here(asks);
                    }
                    Err(failure) => self.failed("Return", &failure, asks),
                }
            }
            (Call::KeepVersion, result) => match result {
                Ok(_) => self.changed_here(asks),
                Err(failure) => self.failed("Keep this version", &failure, asks),
            },
            (Call::OpenApp(app, _), Err(failure)) => {
                let title = if app == "files" { "Files" } else { "Settings" };
                self.failed(title, &failure, asks);
            }
            _ => {}
        }
    }

    /// Something the owner asked for didn't work.
    fn failed(&mut self, title: &str, failure: &Failure, asks: &mut Vec<Ask>) {
        match failure.code {
            // The owner stopped it.
            Code::Cancelled => {}
            // The strip above says it already.
            Code::Unavailable => {}
            _ => self.alert = Some(Alert::failed(title, failure)),
        }
        if failure.code != Code::Unavailable {
            // Maybe the window showed something old.
            self.refresh(asks);
        }
    }

    /// What is on screen is out of date from now on.
    fn changed_here(&mut self, asks: &mut Vec<Ask>) {
        self.old = true;
        self.refresh(asks);
        self.load_diff(asks);
    }

    fn has_status(&mut self, result: Result<Reply, Failure>, asks: &mut Vec<Ask>) {
        match result {
            Ok(Reply::Status(status)) => {
                self.trouble = None;
                self.old = self.again;
                let there: BTreeSet<&String> = status.uncommitted.iter().map(|c| &c.id).collect();
                self.left_out.retain(|id| there.contains(id));
                let failed: BTreeSet<&String> = status
                    .pending
                    .iter()
                    .filter(|pending| pending.state == PendingState::Failed)
                    .map(|pending| &pending.difference.key)
                    .collect();
                self.details.retain(|key| failed.contains(key));
                if !status.incoming.is_empty() {
                    self.look_trouble = None;
                }
                self.status = Some(*status);
            }
            Ok(_) => {}
            Err(failure) => self.trouble = Some(failure),
        }
        if std::mem::take(&mut self.again) && self.trouble.is_none() {
            self.refresh(asks);
        }
    }

    fn diff_again(&mut self, asks: &mut Vec<Ask>) {
        if self
            .service
            .busy(|call| matches!(call, Call::Diff(_) | Call::Versions))
            || self.trouble.is_some()
        {
            return;
        }
        if let Some(diff) = &mut self.diff
            && std::mem::take(&mut diff.again)
        {
            self.load_diff(asks);
        }
    }

    fn has_looked(
        &mut self,
        result: Result<Reply, Failure>,
        now: &ZonedDateTime,
        asks: &mut Vec<Ask>,
    ) {
        let show = std::mem::take(&mut self.show_when_found);
        match result {
            Ok(reply) => {
                self.looked = Some(now.timestamp().to_string());
                self.look_trouble = None;
                let found = match &reply {
                    Reply::Finished(Some(result)) => {
                        result.get("versions").and_then(|v| v.as_u64()).unwrap_or(0)
                    }
                    _ => 0,
                };
                self.refresh(asks);
                if show && found > 0 && self.merge.is_none() && self.visiting().is_none() {
                    self.merge = Some(Merge::default());
                    self.load_merge(asks);
                }
            }
            Err(failure) => {
                self.look_trouble = match failure.code {
                    Code::Cancelled | Code::Unavailable => None,
                    _ => Some(plain(failure.text.lines().next().unwrap_or_default())),
                };
            }
        }
    }

    fn has_incoming(&mut self, result: Result<Reply, Failure>, asks: &mut Vec<Ask>) {
        let Some(merge) = &mut self.merge else {
            return;
        };
        let again = std::mem::take(&mut merge.again);
        match result {
            Ok(Reply::Incoming(incoming)) => {
                if incoming.versions.is_empty() {
                    // Somebody else got them in the meantime, such as `doma` in a terminal.
                    self.merge = None;
                    self.refresh(asks);
                    return;
                }
                let asked: BTreeSet<&String> = incoming.questions.iter().map(|q| &q.id).collect();
                merge.picks.retain(|question, _| asked.contains(question));
                merge.incoming = Some(*incoming);
            }
            Ok(_) => {}
            Err(failure) => merge.trouble = Some(failure.text),
        }
        if again && self.trouble.is_none() {
            self.load_merge(asks);
        }
    }

    fn has_taken(&mut self, result: Result<Reply, Failure>, asks: &mut Vec<Ask>) {
        let failure = match result {
            Ok(_) => {
                self.merge = None;
                self.changed_here(asks);
                return;
            }
            Err(failure) => failure,
        };
        self.refresh(asks);
        let Some(merge) = &mut self.merge else {
            return;
        };
        match failure.code {
            Code::Cancelled | Code::Unavailable => {}
            Code::NeedsAnswer | Code::Changed | Code::NeedsChanges => {
                merge.trouble =
                    Some("Something changed in the meantime. Please look again.".into());
                self.load_merge(asks);
            }
            _ => merge.trouble = Some(failure.text),
        }
    }

    fn has_checked(
        &mut self,
        address: String,
        result: Result<Reply, Failure>,
        asks: &mut Vec<Ask>,
    ) {
        match result {
            Ok(Reply::Repository(repository)) if repository.open_to_strangers => {
                self.alert = Some(
                    Alert::new(
                        "git",
                        "Push",
                        "Strangers can read this repository.",
                        "Your whole setup, its history and the files you included would be public. What you encrypted \
                         stays secret. To keep the rest private too, change that at your Git host first.",
                    )
                    .button("Push anyway", Choice::PushAnyway)
                    .main("Cancel", Choice::Nothing),
                );
            }
            Ok(Reply::Repository(repository)) => {
                if repository.reachable {
                    self.checked = Some(address);
                }
                // If it can't be reached, the push says why in better words.
                asks.push(self.service.call(Call::Push));
            }
            Ok(_) => {}
            Err(failure) => self.failed("Push", &failure, asks),
        }
    }

    // What stands in the windows.

    pub fn shown(&self, now: &ZonedDateTime) -> Shown {
        let ready = self.reachable();
        let visiting = self.visiting();
        Shown {
            visit: visiting.map(|version| VisitBar {
                title: title(&version.message),
                enabled: ready && !self.travelling(),
            }),
            notice: self.notice(),
            new: self.new_from(now),
            waiting: self.waiting(),
            waiting_empty: if self.status.is_some() {
                "Everything is active".into()
            } else {
                String::new()
            },
            changes: self.rows(),
            changes_empty: match &self.status {
                Some(_) => "Nothing. Your profile is as you last committed it".into(),
                None if self.trouble.is_some() => String::new(),
                None => "Reading your profile".into(),
            },
            message: self.message.clone(),
            hint: if self.uncommitted().is_empty() {
                ""
            } else {
                "What did you change?"
            },
            can_show_diff: ready,
            can_commit: self.can_commit(),
            not_pushed: self.not_pushed(now),
        }
    }

    fn rows(&self) -> Vec<Row> {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        let row = |change: &Uncommitted| {
            let name = control_name(&change.difference.key);
            // Two computers can have the same setting changed, each in its own way.
            let nth = names
                .entry(name.clone())
                .and_modify(|nth| *nth += 1)
                .or_insert(1);
            Row {
                id: change.id.clone(),
                control: match nth {
                    1 => format!("tray.change.{name}"),
                    nth => format!("tray.change.{name}.{nth}"),
                },
                key: change.difference.key.clone(),
                text: change.difference.text.clone(),
                ticked: !self.left_out.contains(&change.id),
            }
        };
        self.uncommitted().iter().map(row).collect()
    }

    fn notice(&self) -> Option<(String, bool)> {
        if let Some(trouble) = &self.trouble {
            return Some((trouble.text.clone(), true));
        }
        let notice = self.status.as_ref()?.notice.clone()?;
        Some((notice, false))
    }

    fn new_from(&self, now: &ZonedDateTime) -> Line {
        let versions = self.incoming();
        let (text, tone) = if versions > 0 {
            let newest = self
                .status
                .as_ref()
                .and_then(|status| status.newest.as_deref());
            let pushed = newest.map(|time| format!(", pushed {}", on_day(time, now)));
            (
                format!(
                    "{}{}",
                    count(versions, "version"),
                    pushed.unwrap_or_default()
                ),
                Tone::Plain,
            )
        } else if self.status.is_none() {
            (String::new(), Tone::Soft)
        } else if self.looking() {
            ("Looking".into(), Tone::Soft)
        } else if let Some(trouble) = &self.look_trouble {
            (trouble.clone(), Tone::Bad)
        } else if self.address == Some(None) {
            ("Nothing. There is no repository yet".into(), Tone::Soft)
        } else if let Some(looked) = self.looked() {
            (
                format!("Nothing. Checked {}", since(&looked, now, self.rest)),
                Tone::Soft,
            )
        } else {
            ("Nothing".into(), Tone::Soft)
        };
        let busy = self.show_when_found || self.merge.is_some() || self.travelling();
        Line {
            title: format!("New from {}", self.others()),
            text,
            tone,
            button: "Get changes".into(),
            enabled: self.reachable() && !busy,
        }
    }

    fn not_pushed(&self, now: &ZonedDateTime) -> Line {
        let unpushed = self
            .status
            .as_ref()
            .map_or(&[][..], |status| &status.unpushed);
        let (text, tone) = match (unpushed, &self.pushed) {
            _ if self.status.is_none() => (String::new(), Tone::Soft),
            ([], Some(pushed)) => (
                format!("Nothing. Pushed {}", since(pushed, now, self.rest)),
                Tone::Soft,
            ),
            ([], None) => ("Nothing".into(), Tone::Soft),
            ([one], _) => (title(one), Tone::Plain),
            (more, _) => (count(more.len(), "version"), Tone::Plain),
        };
        let pushing = self.pushing();
        Line {
            title: "Not pushed".into(),
            text,
            tone,
            button: if pushing { "Pushing" } else { "Push" }.into(),
            enabled: self.reachable() && !unpushed.is_empty() && !pushing && !self.old,
        }
    }

    fn waiting(&self) -> Vec<Waiting> {
        let pending = self.pending();
        let ready = self.reachable();
        let activating = self.activating();
        let asked = self.service.busy(|call| *call == Call::Build);
        let building = asked || pending.iter().any(|p| p.state == PendingState::Building);
        let build = self.service.under_way("build");
        // One click activates all that is built and builds all that waits. So the button is there once, at the last one.
        let last = |state: PendingState| pending.iter().rposition(|p| p.state == state);
        let (last_built, last_waiting) = (last(PendingState::Built), last(PendingState::Waiting));
        let (last_restart, last_failed) =
            (last(PendingState::NeedsRestart), last(PendingState::Failed));

        let row = |(at, pending): (usize, &Pending)| {
            let key = pending.difference.key.clone();
            let app = key.strip_prefix("software.apps.").map(str::to_owned);
            let mut row = Waiting {
                name: match (&app, pending.difference.text.split_once(" installed")) {
                    (Some(_), Some((name, _))) => name.into(),
                    _ => pending.difference.text.clone(),
                },
                app,
                key,
                tone: Tone::Soft,
                ..Waiting::default()
            };
            let here = |last: Option<usize>| ready && last == Some(at);
            let button = |id: &str, label, action, main| WaitingButton {
                id: id.into(),
                label,
                action,
                main,
            };
            match pending.state {
                PendingState::Failed if building => row.state = "Waiting".into(),
                PendingState::Waiting | PendingState::Building if building => {
                    row.state = "Building".into();
                    row.percent = build.and_then(|job| job.percent);
                    if pending.state == PendingState::Waiting && !asked {
                        row.state = "Waiting".into();
                        row.percent = None;
                    }
                }
                PendingState::Waiting | PendingState::Building => {
                    row.state = "Not built yet".into();
                    if here(last_waiting) {
                        row.buttons
                            .push(button("tray.build", "Build", Action::Build, true));
                    }
                }
                PendingState::Built if activating => {
                    row.state = "Activating".into();
                    let job = self.service.under_way("activate");
                    row.percent = job.and_then(|job| job.percent);
                }
                PendingState::Built => {
                    row.state = "Built.".into();
                    row.tone = Tone::Good;
                    if here(last_built) {
                        row.buttons.push(button(
                            "tray.activate",
                            "Activate",
                            Action::Activate,
                            true,
                        ));
                    }
                }
                PendingState::Failed => {
                    let error = pending
                        .error
                        .as_deref()
                        .map(str::trim)
                        .filter(|e| !e.is_empty());
                    row.error = Some(error.unwrap_or("The build failed.").into());
                    row.tone = Tone::Bad;
                    let log = pending
                        .log
                        .as_deref()
                        .map(str::trim_end)
                        .filter(|log| !log.is_empty());
                    let open = self.details.contains(&row.key);
                    if let Some(log) = log {
                        row.log = open.then(|| log.to_owned());
                        let label = if open { "Hide details" } else { "Show details" };
                        let id = format!("tray.details.{}", slug(&row.key));
                        row.buttons.push(button(
                            &id,
                            label,
                            Action::Details(row.key.clone()),
                            false,
                        ));
                    }
                    if ready && !self.old {
                        let id = format!("tray.undo.{}", slug(&row.key));
                        row.buttons
                            .push(button(&id, "Undo", Action::Undo(row.key.clone()), false));
                    }
                    if here(last_failed) {
                        row.buttons
                            .push(button("tray.retry", "Retry", Action::Build, true));
                    }
                }
                PendingState::NeedsRestart => {
                    row.state = "Starts after a restart".into();
                    if here(last_restart) {
                        row.buttons.push(button(
                            "tray.restart",
                            "Restart…",
                            Action::Restart,
                            false,
                        ));
                    }
                }
                PendingState::NeedsSignIn => row.state = "Starts when you sign in again".into(),
            }
            row
        };
        pending.iter().enumerate().map(row).collect()
    }

    pub fn merge_shown(&self) -> Option<MergeShown> {
        let merge = self.merge.as_ref()?;
        let here = self
            .status
            .as_ref()
            .and_then(|status| status.computer.as_deref());
        let here = here.map_or("this computer".into(), plain);
        let taking = self.taking();
        let mut shown = MergeShown {
            can_take: self.reachable() && !taking && merge.incoming.is_some(),
            ..MergeShown::default()
        };
        if let Some(incoming) = &merge.incoming {
            let mut from: Vec<String> = incoming
                .versions
                .iter()
                .map(|v| plain(&v.computer))
                .collect();
            from.sort();
            from.dedup();
            let versions = format!(
                "{} from {}",
                count(incoming.versions.len(), "version"),
                and(&from)
            );
            let one = incoming.versions.len() == 1;
            shown.text = match incoming.differences.is_empty() {
                true => format!(
                    "{versions} {} nothing on {here}.",
                    if one { "changes" } else { "change" }
                ),
                false => format!("{versions} would change this on {here}:"),
            };
            shown.changes = incoming
                .differences
                .iter()
                .map(|d| d.text.clone())
                .collect();
            let questions = incoming.questions.iter().enumerate();
            shown.questions = questions
                .map(|(at, question)| asked(merge, at, question, &here))
                .collect();
            shown.note = your_own_stay(incoming);
        } else if merge.trouble.is_none() {
            shown.text = "Looking at what would change".into();
        }
        if let Some(trouble) = &merge.trouble {
            shown.note = trouble.clone();
            shown.tone = Tone::Bad;
        } else {
            shown.tone = Tone::Soft;
        }
        if taking {
            let job = self
                .service
                .job_of(|call| matches!(call, Call::GetChanges(_)));
            let doing = job
                .map(|job| job.text.trim())
                .filter(|text| !text.is_empty());
            shown.note = doing.unwrap_or("Getting the changes").into();
            shown.tone = Tone::Soft;
            shown.percent = job.and_then(|job| job.percent);
        }
        Some(shown)
    }

    pub fn diff_shown(&self) -> Option<DiffShown> {
        let diff = self.diff.as_ref()?;
        let (all, picked) = (self.uncommitted().len(), self.picked().len());
        let base = match self.visiting() {
            Some(version) => Some(title(&version.message)),
            None => diff.base.clone(),
        };
        let since = base.map(|base| format!("“{base}”"));
        let footer = match (all, since) {
            (0, Some(since)) => format!("Same as {since}"),
            (0, None) => String::new(),
            (all, since) => {
                let changes = match picked {
                    picked if picked == all || picked == 0 => count(all, "change"),
                    picked => format!("{picked} of {}", count(all, "change")),
                };
                since.map_or(changes.clone(), |since| format!("{changes} since {since}"))
            }
        };
        let empty = match (&diff.trouble, &diff.files) {
            (Some(trouble), _) => trouble.clone(),
            (None, Some(_)) => "Nothing to show. Everything is committed.".into(),
            (None, None) => String::new(),
        };
        let files = match &diff.trouble {
            Some(_) => Vec::new(),
            None => diff.files.clone().unwrap_or_default(),
        };
        Some(DiffShown {
            files,
            empty,
            footer,
        })
    }
}

/// The end of a change's control ID. The design calls them `app-blender` and `cut-Super-B`.
fn control_name(key: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("software.apps.", "app-"),
        ("shortcut.", "cut-"),
        ("services.", "svc-"),
        ("keep.folders.", "keep-"),
        ("files.", "file-"),
        ("appearance.", ""),
        ("night-light.on", "nightlight"),
        ("night-light.", "nightlight-"),
    ];
    let named = NAMES.iter().find_map(|(long, short)| {
        let rest = key.strip_prefix(long)?;
        Some(format!("{short}{}", slug(rest)))
    });
    named.unwrap_or_else(|| slug(key))
}

fn asked(merge: &Merge, at: usize, question: &doma_bus::types::Question, here: &str) -> Asked {
    let picked = merge.picks.get(&question.id).map_or("here", String::as_str);
    let there = plain(&question.from);
    let side = |name: &str, keep: &'static str, text: &str, from: &str| Side {
        control: match at {
            0 => format!("merge.{name}"),
            _ => format!("merge.{name}.{}", at + 1),
        },
        keep,
        text: plain(text),
        from: from.into(),
        picked: picked == keep,
    };
    let mut sides = vec![
        side("mine", "here", &question.here, here),
        side("theirs", "there", &question.there, &there),
    ];
    // Two files fit next to each other. Two values of one setting don't.
    let file = question.about.starts_with("~/")
        && ![&question.here, &question.there].contains(&&"Removed".to_owned());
    if file {
        sides.push(side(
            "both",
            "both",
            "Both",
            "the other one gets a name of its own",
        ));
    }
    let about = plain(&question.about);
    let about = match file || question.about.starts_with("~/") {
        true => about,
        false => crate::words::inside(&about),
    };
    Asked {
        id: question.id.clone(),
        title: format!("Both computers changed {about}"),
        sides,
    }
}

/// `Your own changes stay. Thunderbird waits in Your changes until you activate it.`
fn your_own_stay(incoming: &Incoming) -> String {
    let build: Vec<String> = incoming
        .differences
        .iter()
        .filter(|difference| difference.activation >= Activation::Rebuild)
        .map(
            |difference| match difference.text.split_once(" installed") {
                Some((name, _)) if difference.key.starts_with("software.apps.") => name.into(),
                _ => String::new(),
            },
        )
        .collect();
    let stay = "Your own changes stay.";
    match &build[..] {
        [] => stay.into(),
        [app] if !app.is_empty() => {
            format!("{stay} {app} waits in Your changes until you activate it.")
        }
        [a, b] if !a.is_empty() && !b.is_empty() => {
            format!("{stay} {a} and {b} wait in Your changes until you activate them.")
        }
        _ => format!("{stay} What has to be built waits in Your changes until you activate it."),
    }
}

#[cfg(any(test, feature = "fake"))]
impl crate::fake::Model for Changes {
    fn hear(&mut self, heard: Heard, now: &ZonedDateTime) -> Vec<Ask> {
        Changes::hear(self, heard, now)
    }
}

#[cfg(test)]
mod tests;
