//! What stands in the windows of Your changes, word for word.

use super::{Action, Changes, Merge};
use crate::service::Call;
use crate::words::{and, count, day_and_time, inside, on_day, plain, since, slug, title};
use doma_bus::types::{Incoming, JobState, Pending, PendingState, Question, Uncommitted};
use doma_profile::Activation;
use jiff::ZonedDateTime;
use std::collections::BTreeMap;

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

/// What another place has or doesn't have yet. It gets a box of its own with a button, or else only a few words in the
/// status bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    /// There is something in it, so it has a box.
    pub boxed: bool,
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
    /// What to know before the click, such as that it needs a restart.
    pub note: Option<String>,
    pub buttons: Vec<WaitingButton>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaitingButton {
    pub id: String,
    pub label: &'static str,
    pub action: Action,
}

/// Something that isn't committed.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// For [`Action::Tick`].
    pub id: String,
    /// `changes.change.app-blender`
    pub control: String,
    pub key: String,
    pub text: String,
    /// Only in a profile that holds several computers: `desktop`, or `every computer`
    pub place: String,
    /// `Today 13:31`
    pub time: String,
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
    pub needs_recovery_key: bool,
    /// What there is to say about Firefox, one sentence each, and never more than a few.
    pub firefox: Vec<String>,
    pub new: Line,
    pub waiting: Vec<Waiting>,
    /// How much of the setup is active, in a few words.
    pub active: String,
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
    pub changes: Vec<Coming>,
    pub questions: Vec<Asked>,
    pub note: String,
    pub tone: Tone,
    pub percent: Option<u8>,
    pub can_take: bool,
}

/// Something that **Get changes** brings.
#[derive(Debug, Clone, PartialEq)]
pub struct Coming {
    pub text: String,
    /// Whoever takes the changes has to have seen this. It comes first.
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub id: String,
    /// `Changed here and in your repository: night light`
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
    /// Without what nobody can read. See [`diff::readable`].
    pub diff: String,
    /// In place of an empty diff.
    pub empty: String,
    pub footer: String,
}

/// How much there is besides the list, for the height of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct There {
    /// Lines of what isn't active yet.
    pub waiting: usize,
    /// One of them couldn't be built.
    pub failed: bool,
    pub not_pushed: bool,
    pub new: bool,
    /// Strips above everything.
    pub strips: usize,
    /// More sentences than one in them.
    pub more_sentences: usize,
    /// More lines than one that the sentences in the strips and bad news can take in a narrow window.
    pub wrapped: usize,
}

impl Changes {
    pub fn there(&self) -> There {
        let status = self.status.as_ref();
        let trouble = self.look_trouble.is_some() && !self.looking();
        let tall = |pending: &Pending| match pending.state {
            PendingState::Failed => 3,
            PendingState::Built if status.is_some_and(|status| status.restart.is_some()) => 2,
            _ => 1,
        };
        let sentences = self.about_firefox().len();
        There {
            waiting: self.pending().iter().map(tall).sum(),
            failed: self
                .pending()
                .iter()
                .any(|pending| pending.state == PendingState::Failed),
            not_pushed: status.is_some_and(|status| !status.unpushed.is_empty()),
            new: self.incoming() > 0 || trouble,
            strips: usize::from(self.visiting().is_some())
                + usize::from(self.notice().is_some())
                + usize::from(sentences > 0),
            more_sentences: sentences.saturating_sub(1),
            // The title of a version is shortened to two lines. Nobody shortens what went wrong, and four are enough for it.
            wrapped: usize::from(self.visiting().is_some())
                + 3 * usize::from(self.notice().is_some())
                + 3 * sentences
                + 3 * usize::from(trouble && self.incoming() == 0),
        }
    }

    pub fn shown(&self, now: &ZonedDateTime) -> Shown {
        let ready = self.reachable();
        let visiting = self.visiting();
        Shown {
            visit: visiting.map(|version| VisitBar {
                title: title(&version.message),
                enabled: ready && !self.travelling(),
            }),
            notice: self.notice(),
            needs_recovery_key: self.trouble.is_none()
                && self
                    .status
                    .as_ref()
                    .is_some_and(|status| status.needs_recovery_key),
            firefox: self.about_firefox(),
            new: self.new_from(now),
            waiting: self.waiting(),
            active: match self.pending().len() {
                _ if self.status.is_none() => String::new(),
                0 => "Everything is active.".into(),
                1 => "1 change is not active yet.".into(),
                more => format!("{more} changes are not active yet."),
            },
            changes: self.rows(now),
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

    fn rows(&self, now: &ZonedDateTime) -> Vec<Row> {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        let row = |change: &Uncommitted| {
            let name = control_name(&change.difference.key);
            let computers = &change.difference.computers;
            let place = and(&computers.iter().map(|name| plain(name)).collect::<Vec<_>>());
            let text = change.difference.text.as_str();
            // Two computers can have the same setting changed, each in its own way.
            let nth = names
                .entry(name.clone())
                .and_modify(|nth| *nth += 1)
                .or_insert(1);
            Row {
                id: change.id.clone(),
                control: match nth {
                    1 => format!("changes.change.{name}"),
                    nth => format!("changes.change.{name}.{nth}"),
                },
                key: change.difference.key.clone(),
                // The computer has a column of its own.
                text: text
                    .strip_suffix(&format!(" on {place}"))
                    .unwrap_or(text)
                    .into(),
                place: match (self.several(), computers.is_empty()) {
                    (false, _) => String::new(),
                    (true, true) => "every computer".into(),
                    (true, false) => place,
                },
                time: change
                    .when
                    .as_deref()
                    .map_or_else(String::new, |time| day_and_time(time, now)),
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

    /// The first few of all sentences. Somebody can have written a file with hundreds of lines that don't count.
    fn about_firefox(&self) -> Vec<String> {
        const MOST: usize = 3;
        let all = self
            .status
            .as_ref()
            .map_or(&[][..], |status| &status.firefox);
        let mut shown: Vec<String> = all.iter().take(MOST).cloned().collect();
        match all.len() - shown.len() {
            0 => {}
            1 => shown.push("There is 1 more thing like this.".into()),
            more => shown.push(format!("There are {more} more things like this.")),
        }
        shown
    }

    fn new_from(&self, now: &ZonedDateTime) -> Line {
        let versions = self.incoming();
        let mut boxed = versions > 0;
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
            boxed = true;
            (trouble.clone(), Tone::Bad)
        } else if self.address == Some(None) {
            ("There is no repository yet".into(), Tone::Soft)
        } else if let Some(looked) = self.looked() {
            (
                format!("Checked {}", since(&looked, now, self.rest)),
                Tone::Soft,
            )
        } else {
            (String::new(), Tone::Soft)
        };
        let busy = self.show_when_found || self.merge.is_some() || self.travelling();
        Line {
            boxed,
            title: format!("New from {}", self.others()),
            text,
            tone,
            button: if tone == Tone::Bad {
                "Try again"
            } else {
                "Get changes"
            }
            .into(),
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
                format!("Pushed {}.", since(pushed, now, self.rest)),
                Tone::Soft,
            ),
            ([], None) => ("Nothing to push.".into(), Tone::Soft),
            ([one], _) => (title(one), Tone::Plain),
            (more, _) => (count(more.len(), "version"), Tone::Plain),
        };
        let pushing = self.pushing();
        Line {
            boxed: !unpushed.is_empty(),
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
        let asked = self.trying.is_some();
        // Only what needs the system is built together. Each app of the set is on its way by itself.
        let of_the_system = |p: &Pending| p.app_of_the_set().is_none();
        let mut together = pending.iter().filter(|p| of_the_system(p));
        let building = asked || together.any(|p| p.state == PendingState::Building);
        let build = self.service.under_way("build");
        // One click activates all that is built and builds all that waits. So the button is there once, at the first one that
        // it does something for.
        let first = |state: PendingState| {
            let is_busy = |p: &Pending| building && rests(state) && of_the_system(p);
            let is_one = |p: &Pending| p.state == state && !is_busy(p) && !p.comes_with_activate();
            pending.iter().position(is_one)
        };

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
            let here = |state: PendingState| ready && first(state) == Some(at);
            let button = |id: &str, label, action| WaitingButton {
                id: id.into(),
                label,
                action,
            };
            if let Some(app) = pending.app_of_the_set() {
                let is_asked = asked && rests(pending.state);
                if is_asked || pending.state == PendingState::Building {
                    row.state = "Downloading".into();
                    if let Some((name, _)) = pending.difference.text.split_once(" removed") {
                        (row.name, row.state) = (name.into(), "Being removed".into());
                    }
                    let job = self.service.about_app(app);
                    row.percent = job.and_then(|job| job.percent);
                    return row;
                }
            }
            match pending.state {
                PendingState::Waiting if pending.app_of_the_set().is_some() => {
                    row.state = "Waiting".into();
                    if here(PendingState::Waiting) {
                        row.buttons
                            .push(button("changes.build", "Build", Action::Build));
                    }
                }
                PendingState::Failed if building && of_the_system(pending) => {
                    row.state = "Waiting".into();
                }
                PendingState::Waiting | PendingState::Building if building => {
                    // While the status is older than the click, the job may be about something else.
                    row.state = "Building".into();
                    if pending.state == PendingState::Building {
                        row.percent = build.and_then(|job| job.percent);
                    } else if !asked {
                        row.state = "Waiting".into();
                    }
                }
                PendingState::Waiting | PendingState::Building => {
                    row.state = "Not built yet".into();
                    if here(PendingState::Waiting) {
                        row.buttons
                            .push(button("changes.build", "Build", Action::Build));
                    }
                }
                PendingState::Built if activating => {
                    let job = self.service.under_way("activate");
                    // It can wait for the owner, such as for a program to close.
                    let waits = job.filter(|job| job.state == JobState::Waiting);
                    row.state = waits.map_or_else(|| "Activating".into(), |job| plain(&job.text));
                    row.percent = job.and_then(|job| job.percent).filter(|_| waits.is_none());
                }
                PendingState::Built => {
                    row.state = "Built".into();
                    row.tone = Tone::Good;
                    if here(PendingState::Built) {
                        row.note = self.status.as_ref().and_then(|s| s.restart.clone());
                        row.buttons
                            .push(button("changes.activate", "Activate", Action::Activate));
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
                    if log.is_some() {
                        let id = format!("changes.details.{}", slug(&row.key));
                        let details = Action::Details(row.key.clone());
                        row.buttons.push(button(&id, "Show details", details));
                    }
                    if ready && !self.old {
                        let id = format!("changes.undo.{}", slug(&row.key));
                        row.buttons
                            .push(button(&id, "Undo", Action::Undo(row.key.clone())));
                    }
                    if here(PendingState::Failed) {
                        row.buttons
                            .push(button("changes.retry", "Retry", Action::Build));
                    }
                }
                PendingState::NeedsRestart => {
                    row.state = "Starts after a restart".into();
                    if here(PendingState::NeedsRestart) {
                        row.buttons
                            .push(button("changes.restart", "Restart…", Action::Restart));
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
        let several = self.several();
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
            // With one computer, they are the owner's own, made on the page of the Git host or before a new installation.
            let from = match several {
                true => and(&from),
                false => REPOSITORY.into(),
            };
            let versions = format!("{} from {from}", count(incoming.versions.len(), "version"));
            let one = incoming.versions.len() == 1;
            let change = if one { "changes" } else { "change" };
            shown.text = match (&incoming.differences[..], &incoming.questions[..]) {
                ([], []) => format!("{versions} {change} nothing on {here}."),
                // Whatever the answers are, it isn't nothing.
                ([], _) => format!("{versions} {change} only what {here} has changed, too."),
                _ => format!("{versions} would change this on {here}:"),
            };
            // Many blanks in a name that somebody else has chosen could make a second line of its end.
            let coming = incoming.differences.iter().map(|difference| Coming {
                text: plain(&difference.text),
                sensitive: difference.sensitive,
            });
            shown.changes = coming.collect();
            // Those of an older Doma can come in another order.
            shown.changes.sort_by_key(|one| !one.sensitive);
            let questions = incoming.questions.iter().enumerate();
            shown.questions = questions
                .map(|(at, question)| asked(merge, at, question, &here, several))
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

    /// What it is about, and what the build said last.
    pub fn details_shown(&self) -> Option<(String, String)> {
        let key = self.details.as_ref()?;
        let pending = self
            .pending()
            .iter()
            .find(|pending| pending.difference.key == *key)?;
        Some((
            pending.difference.text.clone(),
            pending.log.clone()?.trim_end().into(),
        ))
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
        let empty = match (&diff.trouble, &diff.text) {
            (Some(trouble), _) => trouble.clone(),
            (None, Some(_)) => "Nothing to show. Everything is committed.".into(),
            (None, None) => String::new(),
        };
        let text = match &diff.trouble {
            Some(_) => String::new(),
            None => diff.text.clone().unwrap_or_default(),
        };
        Some(DiffShown {
            diff: text,
            empty,
            footer,
        })
    }
}

/// Nobody works on it, and a click can change that.
pub(super) fn rests(state: PendingState) -> bool {
    matches!(state, PendingState::Waiting | PendingState::Failed)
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

/// Where new versions come from, as long as one setup is for one computer.
const REPOSITORY: &str = "your repository";

fn asked(merge: &Merge, at: usize, question: &Question, here: &str, several: bool) -> Asked {
    let picked = merge.picks.get(&question.id).map_or("here", String::as_str);
    let there = match several {
        true => plain(&question.from),
        false => REPOSITORY.into(),
    };
    let side = |name: &str, keep: &'static str, text: &str, from: &str| Side {
        control: match at {
            0 => format!("merge.{name}"),
            _ => format!("merge.{name}.{}", at + 1),
        },
        keep,
        text: plain(text),
        // `The one from thinkpad` says it already.
        from: match text.starts_with("The one ") || text.starts_with("The settings ") {
            true => String::new(),
            false => from.into(),
        },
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
        false => named(&about),
    };
    Asked {
        id: question.id.clone(),
        title: format!("Changed here and in your repository: {about}"),
        sides,
    }
}

/// The name of a setting in a sentence: `the time zone`, `night light`, `Super + B`.
fn named(setting: &str) -> String {
    // The name of an app stays as it is.
    if setting.starts_with("Firefox") {
        return setting.into();
    }
    const THINGS: &[&str] = &[
        "Account name",
        "Beginning of ",
        "Display ",
        "DNS servers",
        "Doma build",
        "End of ",
        "Kernel",
        "Keyboard layout",
        "Language",
        "Name of ",
        "Package cache ",
        "Private repository",
        "Proxy",
        "Time zone",
        "Wallpaper",
        "Warmth of ",
    ];
    let name = inside(setting);
    match THINGS.iter().any(|thing| setting.starts_with(thing)) {
        true => format!("the {name}"),
        false => name,
    }
}

/// `Your own changes stay. Steam waits in Your changes until you activate it.` Most apps are there by themselves.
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

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::{Difference, activation_of};

    #[test]
    fn only_what_needs_the_system_waits_after_get_changes() {
        let note = |apps: &[&str]| {
            let differences = apps.iter().map(|app| {
                let key = format!("software.apps.{app}");
                Difference {
                    text: format!("{} installed", doma_profile::app_title(app)),
                    activation: activation_of(&key).unwrap(),
                    key,
                    sensitive: false,
                    computers: Vec::new(),
                }
            });
            your_own_stay(&Incoming {
                versions: Vec::new(),
                differences: differences.collect(),
                questions: Vec::new(),
            })
        };
        assert_eq!(note(&["thunderbird"]), "Your own changes stay.");
        assert_eq!(
            note(&["thunderbird", "steam"]),
            "Your own changes stay. Steam waits in Your changes until you activate it."
        );
    }
}
