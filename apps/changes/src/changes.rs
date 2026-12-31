//! **Your changes** (docs/DESIGN.md, "Your changes"), without anything that draws it.
//!
//! [`Changes`] is told what the owner does ([`Action`]) and what the services say ([`Heard`]), and answers with what it
//! wants done ([`Ask`]). [`Changes::shown`] says what stands in the window, word for word.

use crate::alert::{self, Alert, Choice, Next};
use crate::diff;
use crate::service::{Ask, Call, Code, Failure, Heard, Reply, Service, Signal, needs_restart};
use crate::words::{and, count, plain, since, title};
use doma_bus::types::{Answer, Incoming, Pending, PendingState, Status, Uncommitted, Version};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

mod shown;

pub use shown::{
    Asked, Coming, DiffShown, Line, MergeShown, Row, Shown, Side, There, Tone, VisitBar, Waiting,
    WaitingButton,
};

/// What the owner does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    GetChanges,
    /// Builds what isn't active yet. Also **Retry**.
    Build,
    Activate,
    /// Takes the change with this key out of the profile.
    Undo(String),
    /// Asks whether to take the changes with these IDs out of the profile.
    Discard(Vec<String>),
    /// Shows what a failed build said, for the change with this key.
    Details(String),
    Restart,
    /// Ticks a change, or takes the tick away, by its ID.
    Tick(String),
    Message(String),
    ShowDiff,
    ProfileFolder(String),
    History,
    RecoveryKey,
    SaveAuthor(doma_bus::types::GitAuthor),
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
    Author,
    Main,
    Diff,
    /// The last lines of a failed build.
    Details,
    /// The questions of **Get changes**.
    Merge,
    Alert,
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
    text: Option<String>,
    trouble: Option<String>,
    /// The last version, which the changes are compared with.
    base: Option<String>,
    again: bool,
}

#[derive(Debug, Default)]
pub struct Changes {
    /// The exact selection and message that prompted the question.
    pub(crate) author: Option<(crate::author::Editor, Call)>,
    service: Service,
    status: Option<Status>,
    /// Something changed while the status was being read.
    again: bool,
    /// The status on screen is from before the last thing that was done here.
    old: bool,
    trouble: Option<Failure>,
    /// The address of the owner's repository. The outer `None` means that nobody knows yet.
    address: Option<Option<String>>,
    /// The profile has turned Doma Keys off.
    has_no_keys: bool,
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
    /// The key of the change whose failed build is shown in full.
    details: Option<String>,
    /// The repository that strangers can't read, or that the owner pushes to anyway.
    checked: Option<String>,
    /// Go on with **Get changes** once the visit is over.
    get_after_visit: bool,
    /// Confirmed while the list was being refreshed. Only these exact changes may go.
    confirmed: Option<Vec<Uncommitted>>,
    /// What else to discard after the one that is under way. The service takes them one by one.
    discarding: Vec<String>,
    /// The change that is being undone was discarded, and has no failed build.
    discards: bool,
    /// Build once it is discarded, such as when a service goes off again. Not if something else waits for a build: when that
    /// begins is up to the owner.
    build_next: bool,
    /// Somebody has asked for a build, which also gets the apps of the set that nobody works on. The job itself says nothing
    /// about the system: it can go on for long and only wait for an app.
    trying: Option<Trying>,
    diff: Option<Diff>,
    merge: Option<Merge>,
    alert: Option<Alert>,
    /// Asked as soon as it is known what a restart would erase.
    question: Option<Alert>,
}

/// The status can be from before the click, and then it says how things were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trying {
    /// The service hasn't answered yet.
    Asked,
    /// The next status knows about it.
    Answered,
}

const REST_AFTER: Duration = Duration::from_secs(60);

/// Minutes after which it is worth looking for new versions again.
const LOOK_AGAIN: i64 = 10;

/// The path of a file, if a change is about its content and not about the profile.
fn edited_file(change: &Uncommitted) -> Option<&str> {
    let path = change.difference.key.strip_prefix("files.")?;
    let content = change.files.iter().all(|file| !file.ends_with(".toml"));
    (content && !change.files.is_empty()).then_some(path)
}

fn is_new_file(change: &Uncommitted) -> bool {
    let how = edited_file(change).and_then(|path| change.difference.text.strip_prefix(path));
    how.is_some_and(|how| how.starts_with(" added"))
}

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
        // Whoever closes the window right after a click on Commit doesn't wait for the answer, and needs these words no more.
        let is_sent = |call: &Call| matches!(call, Call::Commit { message, .. } if message == self.message.trim());
        let message = match self.service.busy(is_sent) {
            true => String::new(),
            false => self.message.clone(),
        };
        Saved {
            message,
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
        open.extend(self.details.is_some().then_some(Window::Details));
        open.extend(self.merge.is_some().then_some(Window::Merge));
        open.extend(self.author.is_some().then_some(Window::Author));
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
                // An app of the set can fail while a build goes on that has nothing to do with it, and the other way round.
                let mut pending = self.pending().iter();
                let one_rests = pending.any(|p| shown::rests(p.state));
                if one_rests && self.trying.is_none()
                    || !self.service.busy(|call| *call == Call::Build)
                {
                    self.build(&mut asks);
                }
            }
            Action::Activate if self.leaves_keys() => {
                let text = "This turns Doma Keys off.";
                self.alert = Some(Alert::without_keys(text, "Activate anyway"));
            }
            Action::Activate => self.activate(&mut asks),
            Action::Undo(key) => {
                if !self.service.busy(|call| matches!(call, Call::Undo(_))) {
                    // The change is known by its ID while it isn't committed, and by its key afterwards.
                    let mut open = self.uncommitted().iter();
                    let change = open.find(|change| change.difference.key == key);
                    let id = change.map_or(key, |change| change.id.clone());
                    asks.push(self.service.call(Call::Undo(id)));
                }
            }
            Action::Discard(ids) => self.ask_to_discard(ids, &mut asks),
            Action::Details(key) => self.details = Some(key),
            Action::Restart => {
                self.question = None;
                alert::begin_restart(&mut self.service, &mut asks);
            }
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
            Action::SaveAuthor(author) => asks.push(self.service.call(Call::SetAuthor(author))),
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
            Action::History => asks.push(self.service.call(Call::OpenApp("history", Vec::new()))),
            Action::ProfileFolder(folder) => {
                asks.push(self.service.call(Call::OpenApp("explorer", vec![folder])))
            }
            Action::RecoveryKey => asks.push(self.service.call(Call::OpenApp(
                "settings",
                vec!["doma:settings/users/recovery-key".into()],
            ))),
            Action::Close(window) => self.close(window, &mut asks),
            Action::Again => {
                self.trouble = None;
                self.refresh(&mut asks);
                asks.push(self.service.call(Call::Setup));
            }
            Action::Seen => {
                // Opening the window looks for new versions. Coming back to one that was left open is the same thing.
                if self.address.as_ref().is_some_and(Option::is_some) && self.looked_long_ago(now) {
                    self.look(&mut asks);
                }
            }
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
        if self.trying == Some(Trying::Asked) && !self.service.asking(|call| *call == Call::Build) {
            self.trying = Some(Trying::Answered);
            self.refresh(&mut asks);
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

    /// A profile can still hold several computers, and then their names say more than the repository.
    pub fn several(&self) -> bool {
        let status = self.status.as_ref();
        status.is_some_and(|status| status.computers.len() > 1)
    }

    /// Where new versions come from: `your repository`, or `thinkpad` if the profile holds several computers.
    fn others(&self) -> String {
        let found = self.status.iter().flat_map(|status| &status.incoming);
        let names: Vec<String> = found.map(|from| plain(&from.computer)).collect();
        if !self.several() || names.len() > 3 || names.is_empty() {
            return "your repository".into();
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

    fn looked_long_ago(&self, now: &ZonedDateTime) -> bool {
        let looked = self
            .looked()
            .and_then(|time| time.parse::<jiff::Timestamp>().ok());
        let minutes = looked.map(|looked| now.timestamp().duration_since(looked).as_mins());
        minutes.is_none_or(|minutes| minutes.abs() >= LOOK_AGAIN)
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
            && self.confirmed.is_none()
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
            "info",
            "Git",
            "There is no repository yet.",
            "Doma keeps your versions in a private Git repository of yours. Control Panel connects it.",
        )
        .main("Open Control Panel", Choice::GitSettings)
        .button("Cancel", Choice::Nothing)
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
                    "question",
                    "Get changes",
                    text,
                    "Return to where you were first, then get the changes.",
                )
                .main("Return", Choice::Return)
                .button("Cancel", Choice::Nothing),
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
        let others = self.others();
        let text = match versions {
            0 => "Your repository has versions that this computer doesn't have.".into(),
            _ if others == "your repository" => format!(
                "{others} has {} that this computer doesn't have.",
                count(versions, "version")
            ),
            _ => format!("{others} pushed {} first.", count(versions, "version")),
        };
        let mut letters = text.chars();
        // A computer is called what it is called, but a sentence begins with a capital.
        let text = match letters.next() {
            Some(first) if text.starts_with("your ") => {
                first.to_uppercase().chain(letters).collect()
            }
            _ => text,
        };
        Alert::new("info", "Push", text, "Get them, then push yours on top.")
            .main("Get changes", Choice::GetChanges)
            .button("Cancel", Choice::Nothing)
    }

    fn end_visit(&mut self, asks: &mut Vec<Ask>) {
        if self.visiting().is_some() && !self.travelling() {
            asks.push(self.service.call(Call::EndVisit));
        }
    }

    fn ask_restart(&mut self, question: Alert, asks: &mut Vec<Ask>) {
        self.question = Some(question);
        alert::begin_restart(&mut self.service, asks);
    }

    fn activate(&mut self, asks: &mut Vec<Ask>) {
        let built = self.built();
        if let Some(snapshot) = built.filter(|_| !self.activating()) {
            asks.push(self.service.call(Call::Activate(snapshot)));
        }
    }

    /// The next activation turns Doma Keys off.
    fn leaves_keys(&self) -> bool {
        let mut pending = self.pending().iter();
        self.has_no_keys && pending.any(|pending| pending.difference.key == "security.doma-keys")
    }

    fn choose(&mut self, choice: Choice, asks: &mut Vec<Ask>) {
        self.alert = None;
        match choice {
            Choice::Nothing => {}
            Choice::PutKeysBack => asks.push(self.service.call(alert::put_keys_back())),
            Choice::WithoutKeys => self.activate(asks),
            Choice::GetChanges => self.get_changes(asks),
            Choice::PushAnyway => {
                self.checked = self.address.clone().flatten();
                if !self.pushing() {
                    asks.push(self.service.call(Call::Push));
                }
            }
            Choice::Discard(chosen) => {
                if self.service.asking(|call| *call == Call::Status) {
                    self.confirmed = Some(chosen);
                } else {
                    self.discard_confirmed(chosen, asks);
                }
            }
            Choice::Return => {
                self.get_after_visit = true;
                self.end_visit(asks);
            }
            Choice::Restart => asks.push(self.service.call(Call::Restart { anyway: false })),
            Choice::RestartAnyway => asks.push(self.service.call(Call::Restart { anyway: true })),
            Choice::ShowInFiles => {
                asks.push(self.service.call(Call::OpenApp("explorer", Vec::new())))
            }
            Choice::ShowStorage => asks.push(self.service.call(Call::OpenApp(
                "settings",
                vec!["doma:settings/storage".into()],
            ))),
            Choice::GitSettings => {
                asks.push(
                    self.service
                        .call(Call::OpenApp("settings", vec!["doma:settings/git".into()])),
                );
            }
        }
    }

    /// Whether something can be discarded now.
    pub fn can_discard(&self) -> bool {
        self.reachable()
            && !self.old
            && self.confirmed.is_none()
            && self.visiting().is_none()
            && !self.uncommitted().is_empty()
            && !self
                .service
                .busy(|call| matches!(call, Call::Commit { .. } | Call::Undo(_)))
    }

    /// What isn't committed, in the order of the list: the ID, and whether it goes into the next version.
    pub fn picks(&self) -> Vec<(&str, bool)> {
        let all = self.uncommitted().iter().map(|change| change.id.as_str());
        all.map(|id| (id, !self.left_out.contains(id))).collect()
    }

    fn ask_to_discard(&mut self, ids: Vec<String>, asks: &mut Vec<Ask>) {
        let all = self.uncommitted().iter();
        let chosen: Vec<_> = all
            .filter(|change| ids.contains(&change.id))
            .cloned()
            .collect();
        if !self.can_discard() || chosen.is_empty() {
            return;
        }

        // There is nothing to ask about a new file: the service only says how to leave it out.
        if chosen.iter().all(is_new_file) {
            let ids = chosen.into_iter().map(|change| change.id).collect();
            return self.discard(ids, asks);
        }
        let (text, more) = match chosen.as_slice() {
            [change] => match edited_file(change) {
                Some(path) => (
                    format!("Discard what you changed in {path}?"),
                    "The file goes back to how it was in your last version.",
                ),
                // Nothing in Firefox goes back, because there is no version with anything else in it.
                None if change.difference.key.starts_with("in-firefox.first-") => (
                    format!("Discard “{}”?", change.difference.text),
                    "Firefox keeps it, and Doma no longer takes it into your profile.",
                ),
                None => (
                    format!("Discard “{}”?", change.difference.text),
                    "Your profile goes back to how it was before this change.",
                ),
            },
            _ => (
                format!("Discard {}?", count(chosen.len(), "change")),
                "All of it goes back to how it was in your last version.",
            ),
        };
        let more = format!("{more} History keeps how it is now, so nothing is lost.");
        self.alert = Some(
            Alert::new("warning", "Discard changes", text, more)
                .main("Discard", Choice::Discard(chosen))
                .button("Cancel", Choice::Nothing),
        );
    }

    fn discard_confirmed(&mut self, chosen: Vec<Uncommitted>, asks: &mut Vec<Ask>) {
        // An edit of the same setting can reuse the ID from the question.
        if chosen
            .iter()
            .all(|change| self.uncommitted().contains(change))
        {
            self.discard(chosen.into_iter().map(|change| change.id).collect(), asks);
        }
    }

    fn discard(&mut self, mut ids: Vec<String>, asks: &mut Vec<Ask>) {
        if !self.can_discard() {
            return;
        }
        // From the first to the last.
        ids.reverse();
        if let Some(first) = ids.pop() {
            self.discarding = ids;
            self.discards = true;
            self.build_next = !self.pending().iter().any(waits_for_build);
            asks.push(self.service.call(Call::Undo(first)));
        }
    }

    fn close(&mut self, window: Window, asks: &mut Vec<Ask>) {
        match window {
            Window::Main => {}
            Window::Author => self.author = None,
            Window::Diff => self.diff = None,
            Window::Details => self.details = None,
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
        match alert::go_on_restarting(&call, &result, &mut self.question) {
            Some(Next::Ask(alert)) => {
                self.alert = Some(alert);
                return;
            }
            Some(Next::Restart) => {
                asks.push(self.service.call(Call::Restart { anyway: false }));
                return;
            }
            None => {}
        }
        match (call, result) {
            (Call::Status, result) => self.has_status(result, asks),
            (Call::Setup, Ok(Reply::Setup(setup))) => {
                self.has_no_keys = !setup.security.doma_keys;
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
                            diff.text = Some(diff::readable(&text));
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
            (commit @ Call::Commit { .. }, Ok(Reply::MissingAuthor(author))) => {
                self.author = Some((crate::author::Editor::new(author), commit));
            }
            (Call::SetAuthor(_), result) => match result {
                Ok(_) => {
                    if let Some((_, commit)) = self.author.take() {
                        asks.push(self.service.call(commit));
                    }
                }
                Err(failure) => {
                    if let Some((editor, _)) = &mut self.author {
                        editor.failed(failure.text);
                    }
                }
            },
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
                Ok(_) => match self.discarding.pop() {
                    Some(next) => asks.push(self.service.call(Call::Undo(next))),
                    None => {
                        self.discards = false;
                        self.changed_here(asks);
                    }
                },
                Err(failure) => {
                    self.discarding.clear();
                    self.build_next = false;
                    let title = if std::mem::take(&mut self.discards) {
                        "Discard changes"
                    } else {
                        "Undo"
                    };
                    self.failed(title, &failure, asks);
                }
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
                        self.ask_restart(Alert::restart("This starts after a restart."), asks);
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
                            self.ask_restart(Alert::back_after_restart(), asks);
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
                let title = match app {
                    "explorer" => "Doma Explorer",
                    "history" => "History",
                    _ => "Control Panel",
                };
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

    fn build(&mut self, asks: &mut Vec<Ask>) {
        self.trying = Some(Trying::Asked);
        asks.push(self.service.call(Call::Build));
    }

    fn has_status(&mut self, result: Result<Reply, Failure>, asks: &mut Vec<Ask>) {
        match result {
            Ok(Reply::Status(status)) => {
                self.trouble = None;
                self.old = self.again;
                let there: BTreeSet<&String> = status.uncommitted.iter().map(|c| &c.id).collect();
                self.left_out.retain(|id| there.contains(id));
                // Once it is built again, its old failure is no news any more.
                let failed = |key: &String| {
                    let mut pending = status.pending.iter();
                    pending.any(|p| p.state == PendingState::Failed && p.difference.key == *key)
                };
                self.details = self.details.take().filter(failed);
                if !status.incoming.is_empty() {
                    self.look_trouble = None;
                }
                let build = status.pending.iter().any(waits_for_build);
                self.status = Some(*status);
                if !self.again && self.trying == Some(Trying::Answered) {
                    self.trying = None;
                }
                if !self.old && std::mem::take(&mut self.build_next) && build {
                    self.build(asks);
                }
                if !self.old
                    && let Some(chosen) = self.confirmed.take()
                {
                    self.discard_confirmed(chosen, asks);
                }
            }
            Ok(_) => {}
            Err(failure) => {
                self.confirmed = None;
                self.trouble = Some(failure);
            }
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
                if merge.incoming.is_none() {
                    // It couldn't be read before, and now it can.
                    merge.trouble = None;
                }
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
            Ok(reply) => {
                self.merge = None;
                self.alert = notes(&reply).map(|notes| {
                    Alert::new("info", "Get changes", "You have the changes.", notes)
                        .main("OK", Choice::Nothing)
                });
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
                        "warning",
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
}

/// The service gets an app of the set by itself, or has a reason not to.
fn waits_for_build(pending: &Pending) -> bool {
    pending.state == PendingState::Waiting && pending.app_of_the_set().is_none()
}

/// What the owner should know about changes that have just come: what another computer stopped keeping, what the next restart
/// clears away, and files that can't be written here yet.
fn notes(reply: &Reply) -> Option<String> {
    let Reply::Finished(Some(result)) = reply else {
        return None;
    };
    let notes = result.get("notes")?.as_array()?.iter();
    let notes: Vec<&str> = notes.filter_map(|note| note.as_str()).collect();
    (!notes.is_empty()).then(|| notes.join("\n"))
}

#[cfg(any(test, feature = "fake"))]
impl crate::fake::Model for Changes {
    fn hear(&mut self, heard: Heard, now: &ZonedDateTime) -> Vec<Ask> {
        Changes::hear(self, heard, now)
    }
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    #[test]
    fn what_came_along_with_changes_is_said() {
        let result =
            |notes| Reply::Finished(Some(serde_json::json!({"version": "1", "notes": notes})));
        let none: [&str; 0] = [];
        assert_eq!(notes(&result(none.to_vec())), None);
        assert_eq!(notes(&Reply::Nothing), None);
        assert_eq!(notes(&result(vec!["A.", "B."])).as_deref(), Some("A.\nB."));
    }
}

#[cfg(test)]
mod tests;
