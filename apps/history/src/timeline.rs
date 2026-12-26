//! **History** (docs/DESIGN.md), without anything that draws it.
//!
//! [`Timeline`] works like the model of Your changes: it is told what the owner does and what the services say, and
//! answers with what it wants done.

use crate::going::{going, older};
use doma_bus::types::{PendingState, Reach, Status, Version, Visit};
use doma_changes::alert::{self, Alert, Choice, Next};
use doma_changes::diff;
use doma_changes::service::{
    Ask, Call, Code, Failure, Heard, Reply, Service, Signal, needs_restart,
};
use doma_changes::words::{count, day, day_and_time, plain, title};
use doma_profile::{Difference, Setup};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the owner does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Picks the version at this place in the list. 0 is the newest.
    Select(usize),
    /// One version back in time.
    Back,
    Forward,
    /// Goes to the version that is picked.
    Go,
    /// Stops going there.
    Stop,
    Return,
    KeepVersion,
    ShowDiff,
    Choose(Choice),
    Close(Window),
    /// Asks again after something couldn't be read.
    Again,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Main,
    Diff,
    Alert,
}

/// One version in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// `history.version.0` is the newest.
    pub control: String,
    pub id: String,
    /// `Today`, `Monday`, `12 Dec`
    pub day: String,
    pub title: String,
    pub computer: String,
    /// `current`, `you are here`, `right away`, `restart` or `takes longer`
    pub reach: &'static str,
    /// The desktop is this version now.
    pub here: bool,
    /// Your repository has it.
    pub pushed: bool,
    pub picked: bool,
}

/// Everything in the window but the list, which can be long: see [`Timeline::row`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    /// The version on a visit, and whether **Return** and **Keep this version** work now.
    pub visit: Option<(String, bool)>,
    pub notice: Option<String>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// `Earlier versions stay on the disk for 7 days`, or `Going there`.
    pub status: String,
    pub going: bool,
    pub percent: Option<u8>,
    pub can_stop: bool,
    /// In place of an empty list.
    pub empty: String,
    /// The version that is picked.
    pub title: String,
    /// `Monday 18:40, from desktop, not pushed`
    pub when: String,
    /// What it changed, in plain words.
    pub changed: Vec<String>,
    /// How many more things it changed.
    pub more: usize,
    /// What going there does, or why there is no going there.
    pub sentence: String,
    /// The sentence only says that there is nothing to do.
    pub soft: bool,
    pub also: Vec<String>,
    /// `Firefox would become older, and may not open its newer data.`
    pub older: Option<String>,
    pub can_show_diff: bool,
    pub can_go: bool,
}

/// Everything in the window **Diff**.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffShown {
    pub diff: String,
    pub empty: String,
    pub footer: String,
}

/// What survives a restart of the app.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub picked: Option<String>,
    /// The version whose diff is open.
    pub diff: Option<String>,
}

/// What is known about a version besides its place in the list.
#[derive(Debug, Default)]
struct Facts {
    /// Never changes.
    changed: Option<Vec<Difference>>,
    /// From where the desktop is now.
    visit: Option<Result<Visit, Failure>>,
    /// The desktop has changed since. Shown until the new answer is there, so that nothing flickers.
    old: bool,
}

#[derive(Debug)]
struct Diff {
    version: String,
    text: Option<Result<String, String>>,
}

/// Somewhere to go.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    To(String),
    /// Where the visit began.
    Back,
}

#[derive(Debug, Default)]
pub struct Timeline {
    service: Service,
    status: Option<Status>,
    setup: Option<Setup>,
    versions: Option<Vec<Version>>,
    /// For each version, whether the repository has it.
    pushed: Vec<bool>,
    /// Something changed while it was being read.
    again: bool,
    trouble: Option<Failure>,
    /// The ID of the version that is picked. `None` follows the current one.
    picked: Option<String>,
    facts: BTreeMap<String, Facts>,
    /// Where the owner is going.
    to: Option<String>,
    /// This way needs a restart, and the owner is asked about that. Nothing has changed yet.
    planned: Option<Way>,
    /// The owner has agreed to a restart. It follows as soon as the version is in place.
    then_restart: bool,
    /// Where the desktop was before it went to a version that turned out to need a restart. Whoever doesn't want one now
    /// stays there.
    before: Option<Way>,
    diff: Option<Diff>,
    alert: Option<Alert>,
}

/// How many things a version changed are named.
const NAMED: usize = 4;

impl Timeline {
    pub fn start(saved: Saved) -> (Timeline, Vec<Ask>) {
        let mut timeline = Timeline {
            picked: saved.picked,
            ..Timeline::default()
        };
        let mut asks = Vec::new();
        timeline.refresh(&mut asks);
        asks.push(timeline.service.call(Call::Setup));
        if let Some(version) = saved.diff {
            timeline.open_diff(version, &mut asks);
        }
        (timeline, asks)
    }

    pub fn saved(&self) -> Saved {
        Saved {
            picked: self.picked.clone(),
            diff: self.diff.as_ref().map(|diff| diff.version.clone()),
        }
    }

    /// The windows that are open now, the one in front last.
    pub fn windows(&self) -> Vec<Window> {
        let mut open = vec![Window::Main];
        open.extend(self.diff.is_some().then_some(Window::Diff));
        open.extend(self.alert.is_some().then_some(Window::Alert));
        open
    }

    pub fn alert(&self) -> Option<&Alert> {
        self.alert.as_ref()
    }

    pub fn act(&mut self, action: Action) -> Vec<Ask> {
        let mut asks = Vec::new();
        match action {
            Action::Select(at) => {
                if let Some(version) = self.versions().get(at) {
                    self.picked = Some(version.id.clone());
                    self.load_facts(&mut asks);
                }
            }
            Action::Back => {
                if let Some(at) = self.here() {
                    self.go(at + 1, &mut asks);
                }
            }
            Action::Forward => {
                if let Some(at) = self.here().and_then(|at| at.checked_sub(1)) {
                    self.go(at, &mut asks);
                }
            }
            Action::Go => {
                if let Some(at) = self.picked_at().filter(|_| self.can_go()) {
                    self.go(at, &mut asks);
                }
            }
            Action::Stop => {
                let id = self
                    .service
                    .id_of(|call| matches!(call, Call::Visit(_) | Call::EndVisit));
                if let Some(id) = id.map(str::to_owned) {
                    asks.push(self.service.call(Call::Cancel(id)));
                }
            }
            Action::Return => self.end_visit(&mut asks),
            Action::KeepVersion => {
                if self.visiting().is_some() && !self.travelling() && self.reachable() {
                    asks.push(self.service.call(Call::KeepVersion));
                }
            }
            Action::ShowDiff => {
                if let Some(at) = self.picked_at().filter(|at| self.can_show_diff(*at)) {
                    let version = self.versions()[at].id.clone();
                    self.open_diff(version, &mut asks);
                }
            }
            Action::Choose(choice) => self.choose(choice, &mut asks),
            Action::Close(Window::Main) => {}
            Action::Close(Window::Diff) => self.diff = None,
            Action::Close(Window::Alert) => {
                self.alert = None;
                self.stay(&mut asks);
            }
            Action::Again => {
                self.trouble = None;
                self.refresh(&mut asks);
                asks.push(self.service.call(Call::Setup));
            }
        }
        asks
    }

    pub fn hear(&mut self, heard: Heard) -> Vec<Ask> {
        let mut asks = Vec::new();
        let signal = match &heard {
            Heard::Signal(signal) => Some(signal.clone()),
            Heard::Answer(..) => None,
        };
        for (call, result) in self.service.hear(heard, &mut asks) {
            self.done(call, result, &mut asks);
        }
        match signal {
            Some(Signal::Status) => self.moved(&mut asks),
            Some(Signal::Setup) => {
                asks.push(self.service.call(Call::Setup));
                self.moved(&mut asks);
            }
            Some(Signal::Gone) => self.trouble = Some(Failure::unavailable()),
            Some(Signal::Here) => {
                self.trouble = None;
                asks.push(self.service.call(Call::Setup));
                self.moved(&mut asks);
            }
            Some(Signal::Job(_)) | None => {}
        }
        asks
    }

    // What is known.

    fn versions(&self) -> &[Version] {
        self.versions.as_deref().unwrap_or_default()
    }

    /// How many versions there are.
    pub fn len(&self) -> usize {
        self.versions().len()
    }

    pub fn is_empty(&self) -> bool {
        self.versions().is_empty()
    }

    fn place(&self, id: &str) -> Option<usize> {
        self.versions().iter().position(|version| version.id == id)
    }

    /// The newest version with this title.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.versions()
            .iter()
            .position(|version| title(&version.message) == name)
    }

    /// Where the desktop is.
    fn here(&self) -> Option<usize> {
        self.versions().iter().position(|version| version.current)
    }

    /// The version that is picked, or else the current one.
    pub fn picked_at(&self) -> Option<usize> {
        let picked = self.picked.as_deref().and_then(|id| self.place(id));
        picked
            .or_else(|| self.here())
            .or_else(|| (!self.is_empty()).then_some(0))
    }

    fn visiting(&self) -> Option<&Version> {
        self.status.as_ref()?.visiting.as_ref()
    }

    fn reachable(&self) -> bool {
        self.trouble.is_none() && self.versions.is_some()
    }

    fn travelling(&self) -> bool {
        let mine =
            |call: &Call| matches!(call, Call::Visit(_) | Call::EndVisit | Call::KeepVersion);
        self.service.busy(mine) || self.service.under_way("visit").is_some()
    }

    /// Only once the window says what going there would change.
    fn can_go(&self) -> bool {
        let picked = self.picked_at();
        let known = picked
            .and_then(|at| self.facts.get(&self.versions()[at].id))
            .and_then(|facts| facts.visit.as_ref());
        let possible = known.is_some_and(|visit| {
            !visit.as_ref().is_err_and(|failure| {
                matches!(
                    failure.code,
                    Code::InvalidProfile | Code::NewerSchema | Code::NotFound
                )
            })
        });
        self.reachable() && !self.travelling() && possible && picked != self.here()
    }

    /// How far away a version is, as far as anybody knows.
    fn reach_of(&self, version: &Version) -> Reach {
        let facts = self.facts.get(&version.id).filter(|facts| !facts.old);
        match facts.and_then(|facts| facts.visit.as_ref()) {
            Some(Ok(visit)) => visit.version.reach,
            _ => version.reach,
        }
    }

    /// The oldest version has none before it to compare with.
    fn can_show_diff(&self, at: usize) -> bool {
        self.reachable() && at + 1 < self.len()
    }

    // What the owner sets in motion.

    fn refresh(&mut self, asks: &mut Vec<Ask>) {
        if self
            .service
            .busy(|call| matches!(call, Call::Versions | Call::Status))
        {
            self.again = true;
        } else {
            asks.push(self.service.call(Call::Versions));
            asks.push(self.service.call(Call::Status));
        }
    }

    /// The profile or the system is not what it was.
    fn moved(&mut self, asks: &mut Vec<Ask>) {
        for facts in self.facts.values_mut() {
            facts.old = true;
        }
        self.refresh(asks);
    }

    /// Finds out about the version that is picked. One question at a time: whoever holds an arrow key down passes
    /// hundreds of versions, and only wants to know about the last one.
    fn load_facts(&mut self, asks: &mut Vec<Ask>) {
        let Some(at) = self.picked_at() else {
            return;
        };
        let version = &self.versions()[at];
        let (id, current) = (version.id.clone(), version.current);
        let facts = self.facts.get(&id);
        let changed = facts.is_none_or(|facts| facts.changed.is_none());
        let visit = !current && facts.is_none_or(|facts| facts.visit.is_none() || facts.old);
        if changed && !self.service.busy(|call| matches!(call, Call::ChangesIn(_))) {
            asks.push(self.service.call(Call::ChangesIn(id.clone())));
        }
        if visit && !self.service.busy(|call| matches!(call, Call::Compare(_))) {
            asks.push(self.service.call(Call::Compare(id)));
        }
    }

    fn go(&mut self, at: usize, asks: &mut Vec<Ask>) {
        if self.travelling() || !self.reachable() {
            return;
        }
        let Some(version) = self.versions().get(at) else {
            return;
        };
        let way = Way::To(version.id.clone());
        match self.reach_of(version) {
            Reach::Restart => self.plan(way),
            _ => self.leave(way, asks),
        }
    }

    fn end_visit(&mut self, asks: &mut Vec<Ask>) {
        if self.visiting().is_none() || self.travelling() || !self.reachable() {
            return;
        }
        // A visit begins at the newest version. What wasn't committed is one, too.
        match self.versions().first().map(|newest| self.reach_of(newest)) {
            Some(Reach::Restart) => self.plan(Way::Back),
            _ => self.leave(Way::Back, asks),
        }
    }

    /// Asks before anything changes, because no version is ever half there.
    fn plan(&mut self, way: Way) {
        let text = match &way {
            Way::To(id) => format!("“{}” starts after a restart.", self.title_of(id)),
            Way::Back => "You are back after a restart.".into(),
        };
        self.alert = Some(Alert::restart(text));
        self.planned = Some(way);
    }

    fn leave(&mut self, way: Way, asks: &mut Vec<Ask>) {
        self.planned = None;
        let from = self.visiting().map(|version| version.id.clone());
        self.before = Some(from.map_or(Way::Back, Way::To));
        let call = match way {
            // The list goes along from the start. Whoever picks another version on the way keeps that one.
            Way::To(id) => {
                self.to = Some(id.clone());
                self.picked = Some(id.clone());
                Call::Visit(id)
            }
            Way::Back => {
                self.to = None;
                self.picked = None;
                Call::EndVisit
            }
        };
        asks.push(self.service.call(call));
    }

    /// The owner doesn't want to restart now. Then everything is as it was.
    fn stay(&mut self, asks: &mut Vec<Ask>) {
        self.planned = None;
        self.then_restart = false;
        let Some(before) = self.before.take() else {
            return;
        };
        // Somebody else can have ended the visit, such as a click in Your changes.
        let asking = self.again || self.service.busy(|call| *call == Call::Status);
        if (self.visiting().is_some() || asking) && !self.travelling() {
            self.leave(before, asks);
        }
    }

    /// Nothing is in the way of a restart. What it is for comes first.
    fn restart(&mut self, asks: &mut Vec<Ask>) {
        match self.planned.take() {
            Some(way) => {
                self.then_restart = true;
                self.leave(way, asks);
            }
            None => asks.push(self.service.call(Call::Restart { anyway: false })),
        }
    }

    fn open_diff(&mut self, version: String, asks: &mut Vec<Ask>) {
        self.diff = Some(Diff {
            version: version.clone(),
            text: None,
        });
        asks.push(self.service.call(Call::DiffOf(version)));
    }

    fn choose(&mut self, choice: Choice, asks: &mut Vec<Ask>) {
        self.alert = None;
        match choice {
            Choice::Restart => alert::begin_restart(&mut self.service, asks),
            Choice::RestartKnowing => self.restart(asks),
            Choice::RestartAnyway => asks.push(self.service.call(Call::Restart { anyway: true })),
            Choice::ShowInFiles => {
                asks.push(self.service.call(Call::OpenApp("explorer", Vec::new())));
                self.stay(asks);
            }
            Choice::Nothing => self.stay(asks),
            Choice::GetChanges | Choice::PushAnyway | Choice::Return | Choice::GitSettings => {}
        }
    }

    // What came of it.

    fn done(&mut self, call: Call, result: Result<Reply, Failure>, asks: &mut Vec<Ask>) {
        if let Err(failure) = &result
            && failure.code == Code::Unavailable
        {
            self.trouble = Some(failure.clone());
        }
        match alert::go_on_restarting(&call, &result) {
            Some(Next::Ask(alert)) => {
                self.alert = Some(alert);
                return;
            }
            Some(Next::Restart) => {
                self.restart(asks);
                return;
            }
            None => {}
        }
        match (call, result) {
            (Call::Versions, result) => {
                match result {
                    Ok(Reply::Versions(versions)) => {
                        self.trouble = None;
                        self.versions = Some(versions);
                        self.know_whats_pushed();
                        self.forget_old_facts();
                    }
                    Ok(_) => {}
                    Err(failure) => self.trouble = Some(failure),
                }
                self.refresh_again(asks);
                self.load_facts(asks);
            }
            (Call::Status, result) => {
                if let Ok(Reply::Status(status)) = result {
                    self.status = Some(*status);
                    self.know_whats_pushed();
                }
                self.refresh_again(asks);
            }
            (Call::Setup, Ok(Reply::Setup(setup))) => self.setup = Some(*setup),
            (Call::ChangesIn(id), result) => {
                let changed = match result {
                    Ok(Reply::Differences(changed)) => changed,
                    Err(failure) if failure.code == Code::Unavailable => return,
                    // What it changed is nice to know, and its own message says it too.
                    _ => Vec::new(),
                };
                self.facts.entry(id).or_default().changed = Some(changed);
                self.load_facts(asks);
            }
            (Call::Compare(id), result) => {
                let visit = match result {
                    Ok(Reply::Visit(visit)) => Ok(*visit),
                    Ok(_) => return,
                    Err(failure) if failure.code == Code::Unavailable => return,
                    Err(failure) => Err(failure),
                };
                let facts = self.facts.entry(id).or_default();
                (facts.visit, facts.old) = (Some(visit), false);
                self.load_facts(asks);
            }
            (Call::DiffOf(id), result) => {
                if let Some(diff) = self.diff.as_mut().filter(|diff| diff.version == id) {
                    diff.text = match result {
                        Ok(Reply::Text(text)) => Some(Ok(diff::readable(&text))),
                        Ok(_) => None,
                        Err(failure) => Some(Err(failure.text)),
                    };
                }
            }
            (Call::Visit(id), result) => {
                self.has_arrived(Some(id), result, "Go to this version", asks)
            }
            (Call::EndVisit, result) => self.has_arrived(None, result, "Return", asks),
            (Call::KeepVersion, result) => match result {
                Ok(reply) => {
                    self.picked = match reply {
                        Reply::Text(id) => Some(id),
                        _ => None,
                    };
                    self.moved(asks);
                }
                Err(failure) => self.failed("Keep this version", &failure, asks),
            },
            (Call::Restart { .. }, Ok(_)) => self.before = None,
            (Call::OpenApp(..), Err(failure)) => self.failed("Explorer", &failure, asks),
            _ => {}
        }
    }

    fn refresh_again(&mut self, asks: &mut Vec<Ask>) {
        let busy = self
            .service
            .busy(|call| matches!(call, Call::Versions | Call::Status));
        if !busy && std::mem::take(&mut self.again) && self.trouble.is_none() {
            self.refresh(asks);
        }
    }

    /// The desktop went to a version, or back to where it was.
    fn has_arrived(
        &mut self,
        id: Option<String>,
        result: Result<Reply, Failure>,
        title: &str,
        asks: &mut Vec<Ask>,
    ) {
        self.to = None;
        let restarts = std::mem::take(&mut self.then_restart);
        match result {
            Ok(reply) => {
                let needs =
                    matches!(&reply, Reply::Finished(result) if needs_restart(result.as_ref()));
                if !needs || id.is_none() {
                    self.before = None;
                }
                if needs && restarts {
                    asks.push(self.service.call(Call::Restart { anyway: false }));
                } else if needs {
                    // Only the build could tell. By now, the profile has moved.
                    self.alert = Some(match &id {
                        Some(id) => Alert::restart_with(
                            format!("“{}” starts after a restart.", self.title_of(id)),
                            "Only its settings are here already. If you don't restart now, you go back to where you were.",
                        ),
                        None => Alert::back_after_restart(),
                    });
                }
                self.moved(asks);
            }
            Err(failure) => {
                self.before = None;
                self.failed(title, &failure, asks);
            }
        }
    }

    fn failed(&mut self, title: &str, failure: &Failure, asks: &mut Vec<Ask>) {
        match failure.code {
            // The owner stopped it, or the strip above says it already.
            Code::Cancelled | Code::Unavailable => {}
            _ => self.alert = Some(Alert::failed(title, failure)),
        }
        if failure.code != Code::Unavailable {
            self.moved(asks);
        }
    }

    fn title_of(&self, id: &str) -> String {
        let version = self.place(id).map(|at| &self.versions()[at]);
        version.map_or_else(|| "This version".into(), |version| title(&version.message))
    }

    /// The status names what isn't pushed by its messages, the newest first, in the order of the list.
    fn know_whats_pushed(&mut self) {
        let mut waiting = self
            .status
            .iter()
            .flat_map(|status| &status.unpushed)
            .peekable();
        let versions = self.versions.iter().flatten();
        self.pushed = versions
            .map(|version| {
                let not = version.local
                    || waiting
                        .next_if(|message| **message == version.message)
                        .is_some();
                !not
            })
            .collect();
    }

    fn forget_old_facts(&mut self) {
        let versions = self.versions.iter().flatten();
        let there: std::collections::BTreeSet<&str> =
            versions.map(|version| version.id.as_str()).collect();
        self.facts.retain(|id, _| there.contains(id.as_str()));
    }

    // What stands in the window.

    /// A version in the list. The list asks only for the ones in sight.
    pub fn row(&self, at: usize, now: &ZonedDateTime) -> Option<Row> {
        let version = self.versions().get(at)?;
        Some(Row {
            control: format!("history.version.{at}"),
            id: version.id.clone(),
            day: day(&version.time, now),
            title: title(&version.message),
            computer: plain(&version.computer),
            reach: match version.reach {
                _ if version.current && self.visiting().is_some() => "you are here",
                _ if version.current => "current",
                Reach::RightAway => "right away",
                Reach::Restart => "restart",
                Reach::Build => "takes longer",
            },
            here: version.current,
            pushed: self.pushed.get(at).copied().unwrap_or(true),
            picked: self.picked_at() == Some(at),
        })
    }

    pub fn shown(&self, now: &ZonedDateTime) -> Shown {
        let ready = self.reachable();
        let travelling = self.travelling();
        let here = self.here();
        let to = self.to.as_deref().and_then(|id| self.place(id));
        let mut shown = Shown {
            visit: self
                .visiting()
                .map(|version| (title(&version.message), ready && !travelling)),
            notice: self.trouble.as_ref().map(|trouble| trouble.text.clone()),
            can_go_back: ready && !travelling && here.is_some_and(|at| at + 1 < self.len()),
            can_go_forward: ready && !travelling && here.is_some_and(|at| at > 0),
            going: travelling,
            // What is on the disk is there in a moment. The rest can take long.
            can_stop: self
                .service
                .job_of(|call| matches!(call, Call::Visit(_)))
                .is_some()
                && to.is_some_and(|at| self.versions()[at].reach == Reach::Build),
            empty: match &self.versions {
                Some(_) => "There is no version yet. Your first commit makes one.".into(),
                None if self.trouble.is_some() => String::new(),
                None => "Reading your versions".into(),
            },
            can_go: self.can_go(),
            ..Shown::default()
        };
        if travelling {
            let job = self.service.under_way("visit");
            shown.percent = job.and_then(|job| job.percent);
            let waits = job.filter(|job| job.state == doma_bus::types::JobState::Waiting);
            shown.status = waits.map_or_else(|| "Going there".into(), |job| plain(&job.text));
        } else if let Some(setup) = &self.setup {
            let days = count(setup.storage.versions_days as usize, "day");
            shown.status = format!("Earlier versions stay on the disk for {days}");
        }
        if let Some(at) = self.picked_at() {
            self.show_version(at, now, &mut shown);
        }
        shown
    }

    fn show_version(&self, at: usize, now: &ZonedDateTime, shown: &mut Shown) {
        let version = &self.versions()[at];
        shown.title = title(&version.message);
        shown.when = format!(
            "{}, from {}",
            day_and_time(&version.time, now),
            plain(&version.computer)
        );
        if version.local {
            shown.when += ", only on this computer";
        } else if !self.pushed.get(at).copied().unwrap_or(true) {
            shown.when += ", not pushed";
        }
        shown.can_show_diff = self.can_show_diff(at);
        let facts = self.facts.get(&version.id);
        if let Some(changed) = facts.and_then(|facts| facts.changed.as_ref()) {
            shown.changed = changed.iter().take(NAMED).map(|d| d.text.clone()).collect();
            shown.more = changed.len().saturating_sub(NAMED);
            if at + 1 == self.len() {
                // Nobody chose any of it.
                (shown.changed, shown.more) = (vec!["The desktop as Doma set it up".into()], 0);
            }
        }
        if version.current {
            shown.sentence = match self.waits_for_restart() {
                true => "This version starts after a restart.".into(),
                false => "This is the version you are using.".into(),
            };
            shown.soft = true;
            return;
        }
        match facts.and_then(|facts| facts.visit.as_ref()) {
            Some(Ok(visit)) => {
                let shortcuts = self
                    .setup
                    .as_ref()
                    .map_or(&[][..], |setup| &setup.shortcuts);
                let there = going(&visit.differences, shortcuts);
                shown.sentence = there.sentence;
                shown.also = there.also;
                shown.older = older(&visit.older_apps);
                let takes = match visit.version.reach {
                    Reach::RightAway => "",
                    Reach::Restart => visit.restart.as_deref().unwrap_or("It needs a restart."),
                    Reach::Build => {
                        "It takes longer, because Doma has to download or build it again."
                    }
                };
                if !takes.is_empty() {
                    shown.sentence = format!("{} {takes}", shown.sentence).trim().into();
                }
            }
            Some(Err(failure)) => {
                shown.sentence = failure
                    .text
                    .lines()
                    .map(plain)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            None if self.reachable() => {
                shown.sentence = "Looking at what would change".into();
                shown.soft = true;
            }
            None => {}
        }
    }

    /// A part of the version on a visit isn't running yet.
    fn waits_for_restart(&self) -> bool {
        self.visiting().is_some()
            && self.status.as_ref().is_some_and(|status| {
                let mut pending = status.pending.iter();
                pending.any(|pending| {
                    pending.state == PendingState::NeedsRestart && !pending.shows_at_next_start()
                })
            })
    }

    pub fn diff_shown(&self, now: &ZonedDateTime) -> Option<DiffShown> {
        let diff = self.diff.as_ref()?;
        let version = self.place(&diff.version).map(|at| &self.versions()[at]);
        let footer = version.map(|version| {
            format!(
                "“{}”, {}",
                title(&version.message),
                day_and_time(&version.time, now)
            )
        });
        let (text, empty) = match &diff.text {
            None => (String::new(), String::new()),
            Some(Ok(text)) => (
                text.clone(),
                "This version changed nothing in your profile.".into(),
            ),
            Some(Err(trouble)) => (String::new(), trouble.clone()),
        };
        Some(DiffShown {
            diff: text,
            empty,
            footer: footer.unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests;
