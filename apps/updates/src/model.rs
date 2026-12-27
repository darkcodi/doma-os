//! What Updates knows and decides. It draws nothing, waits for nothing and asks nobody directly.

use doma_bus::types::{Job, JobState, Update, Updates};
use doma_software::parts::shorten;
use doma_software::service::{Ask, Kind, Reply, State, Told, Trouble};
use doma_software::words::number;
use doma_software::work::{Going, News, Work, over};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};

/// The locked versions, as the list of differences calls them.
const LOCK: &str = "lock";

/// What the big button does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    Update,
    Build,
    Activate,
    /// The build failed.
    Retry,
}

/// Everything the window shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub title: String,
    pub under: String,
    /// Shows a bar in place of **Check now**. `Some(None)` while nobody knows how far it is.
    pub progress: Option<Option<u8>>,
    pub can_check: bool,
    pub rows: Vec<Line>,
    /// What stands in the list if there is nothing to list.
    pub nothing: Option<String>,
    /// About the selected line, or about what will change.
    pub note: Option<String>,
    /// Stands before the note.
    pub sign: Sign,
    /// Something didn't work.
    pub trouble: Option<String>,
    pub main: Main,
    pub can_main: bool,
    /// The failed update can be taken back.
    pub can_undo: bool,
}

/// How much the note matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Nothing,
    /// Something to know before **Update**.
    Info,
    /// It needs a restart.
    Restart,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub name: String,
    pub title: String,
    pub from: String,
    pub to: String,
    pub kind: &'static str,
    /// The button takes it. All that is tested goes in together.
    pub goes_in: bool,
}

/// What is kept while the app isn't running.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    selected: Option<String>,
    /// The new versions on their way into the system. The service lists only what is newer than those.
    taken: Vec<Update>,
    reason: Option<Reason>,
}

/// Why the new versions don't work together. Only the job of a look says it, so it is kept with the time of that look.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Reason {
    checked: Option<String>,
    text: String,
}

/// Said before somebody chooses that, whatever is selected.
const COMPILES: &str = "There are newer changes, but their finished programs aren't there yet. Update compiles Doma on \
    this computer, which takes long.";

/// More than a sentence or two is the output of a build, and nobody reads that in here.
const REASON: usize = 220;

#[derive(Default)]
pub struct Model {
    work: Work,
    updates: Option<Updates>,
    /// Why nobody can say what is new.
    unknown: Option<String>,
    /// The question what the last look found is under way.
    asking: bool,
    asking_again: bool,
    checking: bool,
    checked_now: bool,
    /// The new versions are being tried out: what is going on, and how far it is.
    trying: Option<(String, Option<u8>)>,
    /// What the last look said about versions that don't work together, until its list is there.
    heard: Option<String>,
    reason: Option<Reason>,
    /// The new versions are being written into the profile.
    taking: bool,
    taken: Vec<Update>,
    selected: Option<String>,
    /// Asks whether to keep the version on the visit first.
    keep_first: bool,
}

impl Model {
    pub fn start(saved: Option<serde_json::Value>) -> Model {
        let saved: Saved = saved
            .and_then(|saved| serde_json::from_value(saved).ok())
            .unwrap_or_default();
        Model {
            selected: saved.selected,
            taken: saved.taken,
            reason: saved.reason,
            ..Model::default()
        }
    }

    pub fn save(&self) -> serde_json::Value {
        let saved = Saved {
            selected: self.selected.clone(),
            taken: self.taken.clone(),
            reason: self.reason.clone(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }

    /// What has to be asked now. Ask after every call that changes something.
    pub fn asks(&mut self) -> Vec<Ask> {
        self.work.asks()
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
                self.checking = false;
                self.trying = None;
                self.taking = false;
                self.asking = false;
            }
            Some(News::State) => {
                if self.work.state().is_some() && self.work.going(LOCK).is_none() && !self.taking {
                    self.taken.clear();
                }
                // Another program can have looked for updates, or taken them.
                if self.work.is_there() {
                    self.ask_updates();
                }
            }
            Some(News::Kept) => self.take(),
            Some(News::Job(job)) => match job.kind.as_str() {
                "try-updates" if over(&job) => {
                    self.heard = reason(&job);
                    self.trying = None;
                    // Whoever waits for it hears it from the update.
                    if let Some(error) = job.error.filter(|_| !self.taking) {
                        self.work.complain(None, error);
                    }
                    self.ask_updates();
                }
                "try-updates" => self.trying = Some((job.text, job.percent)),
                "look-for-updates" if over(&job) => {
                    // Its end can be told twice, by itself and in the late answer.
                    if std::mem::take(&mut self.checking) {
                        self.checked_now = job.state == JobState::Done;
                        if let Some(error) = job.error {
                            self.work.complain(None, error);
                        }
                    }
                    self.ask_updates();
                }
                // One that began in another window counts too.
                "look-for-updates" => self.checking = true,
                "update" if over(&job) && std::mem::take(&mut self.taking) => match job.state {
                    JobState::Done => self.work.settle_and_build(),
                    _ => {
                        let text = job.error.unwrap_or_else(|| "Nothing was updated.".into());
                        self.work.refused(Trouble::new(Kind::Refused, text));
                    }
                },
                _ => {}
            },
            Some(News::Answer { ask, reply }) => self.answered(ask, reply),
            Some(News::Refused) | None => {}
        }
    }

    fn answered(&mut self, ask: Ask, reply: Result<Reply, Trouble>) {
        match (ask, reply) {
            (Ask::Updates, reply) => {
                self.asking = false;
                match reply {
                    Ok(Reply::Updates(updates)) => {
                        // If something happened since it was asked, this can still be the list from before the look.
                        if let Some(text) = self.heard.take_if(|_| !self.asking_again) {
                            let checked = updates.checked.clone();
                            self.reason = Some(Reason { checked, text });
                        }
                        self.updates = Some(updates);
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
            (Ask::LookForUpdates | Ask::Update, Ok(Reply::Job(job))) => {
                self.told(Told::JobChanged(job));
            }
            (Ask::LookForUpdates, Err(trouble)) => {
                self.checking = false;
                self.work.complain(None, trouble.text);
            }
            (Ask::Update, Err(trouble)) => {
                self.taking = false;
                self.work.refused(trouble);
            }
            (Ask::Open(_), Err(trouble)) => self.work.complain(None, trouble.text),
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
}

// Doing something.

impl Model {
    /// **Check now**.
    pub fn check(&mut self) {
        if self.work.is_there() && !self.checking && self.work.going(LOCK).is_none() {
            self.work.forget_trouble();
            self.checking = true;
            self.checked_now = false;
            self.work.ask(Ask::LookForUpdates);
        }
    }

    /// The big button, whatever it says.
    pub fn main(&mut self) {
        let (main, can) = self.button();
        if !can {
            return;
        }
        match main {
            Main::Update if self.work.visiting().is_some() => self.keep_first = true,
            Main::Update => self.take(),
            Main::Build | Main::Retry => self.work.build(),
            Main::Activate => self.work.activate(LOCK),
        }
    }

    fn take(&mut self) {
        self.taking = true;
        if let Some(updates) = &self.updates {
            self.taken = updates
                .list
                .iter()
                .filter(|update| update.tested || updates.compiles || self.trying.is_some())
                .cloned()
                .collect();
        }
        self.work
            .begin(LOCK, "Building and testing", Ask::Update, false);
    }

    /// Takes a failed update back out of the profile. Once it is committed, the way back leads through History.
    pub fn undo(&mut self) {
        if !matches!(self.work.going(LOCK), Some(Going::Failed { .. })) {
            return;
        }
        if self.work.is_uncommitted(LOCK) {
            self.work.undo(LOCK, Ask::State);
        } else {
            self.open_history();
        }
    }

    pub fn open_history(&mut self) {
        self.work.ask(Ask::Open("history".into()));
    }

    pub fn open_about(&mut self) {
        self.work.ask(Ask::Open("about".into()));
    }

    pub fn try_service_again(&mut self) {
        self.work.try_service_again();
    }

    pub fn select(&mut self, row: usize) {
        self.selected = self.shown().get(row).map(|update| update.name.clone());
    }

    pub fn selected(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.shown()
            .iter()
            .position(|update| update.name == *selected)
    }

    /// Where an update is in the list. For tests, which look for rows that are out of sight.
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
}

// What there is to see.

impl Model {
    pub fn service_trouble(&self) -> Option<&str> {
        self.work.service_trouble()
    }

    /// On their way into the system, or waiting to be taken.
    fn shown(&self) -> &[Update] {
        if self.work.going(LOCK).is_some() && !self.taken.is_empty() {
            return &self.taken;
        }
        self.updates.as_ref().map_or(&[], |updates| &updates.list)
    }

    /// The finished programs of the new Doma aren't there yet.
    fn compiles(&self) -> bool {
        let updates = self.updates.as_ref();
        updates.is_some_and(|updates| updates.compiles && !updates.list.is_empty())
    }

    fn button(&self) -> (Main, bool) {
        let free = self.work.is_free();
        match self.work.going(LOCK) {
            None => {
                let tested = self.shown().iter().any(|update| update.tested);
                (
                    Main::Update,
                    free && (tested || self.compiles() || self.trying.is_some()) && !self.checking,
                )
            }
            Some(Going::Working { text, .. }) if text == "Activating" => (Main::Activate, false),
            Some(Going::Working { .. }) => (Main::Update, false),
            Some(Going::Waiting) => (Main::Build, free),
            Some(Going::Built { .. }) => (Main::Activate, free),
            Some(Going::Failed { .. }) => (Main::Retry, free),
            Some(Going::Note(_)) => (Main::Activate, false),
        }
    }

    pub fn window(&self, now: &ZonedDateTime) -> Window {
        let going = self.work.going(LOCK);
        let list = self.shown();
        let (main, can_main) = self.button();
        let progress = match &going {
            Some(Going::Working { percent, .. }) => Some(*percent),
            None => self.trying.as_ref().map(|(_, percent)| *percent),
            _ => None,
        };
        let title = match &going {
            Some(Going::Working { text, .. }) if text == "Building" => {
                "Building and testing".into()
            }
            Some(Going::Working { text, .. }) => text.clone(),
            Some(Going::Waiting) => "Not built yet".into(),
            Some(Going::Built { .. }) => "Ready to activate".into(),
            Some(Going::Failed { .. }) => "The update didn't work".into(),
            Some(Going::Note(_)) => "Almost done".into(),
            None => self.found(),
        };
        // Whoever is about to activate it, or has done so, has to know that first, whatever is selected.
        let first = match &going {
            Some(Going::Note(text)) => Some(text.clone()),
            Some(Going::Built { restart, .. }) => restart.clone(),
            _ => None,
        };
        let note = match &going {
            Some(Going::Built { changes, .. }) => also(changes),
            _ => None,
        };
        let taken = going.is_some() && !self.taken.is_empty();
        let some_tested = list.iter().any(|update| update.tested);
        let untested = going.is_none() && !list.is_empty() && !some_tested && !self.checking;
        let untested = (untested && self.trying.is_none()).then(|| match self.reason() {
            Some(why) => {
                format!("These don't work together yet. {why} Doma offers them once they do.")
            }
            None => {
                "These didn't pass their test on this computer yet. Doma offers them once they do."
                    .into()
            }
        });
        let compiles = going.is_none() && self.compiles() && !self.checking;
        let compiles = compiles.then(|| COMPILES.to_owned());
        let selected = self.selected().map(|row| &list[row]);
        let versions = selected.map(|update| {
            let line = line(update, some_tested, false);
            format!(
                "{} {} comes in place of {}.",
                line.title, line.to, line.from
            )
        });
        let selected = selected.and_then(|update| update.text.clone());
        let sign = if matches!(going, Some(Going::Built { .. })) && first.is_some() {
            Sign::Restart
        } else if first.is_some()
            || compiles.is_some()
            || (selected.is_none() && untested.is_some())
        {
            Sign::Info
        } else {
            Sign::Nothing
        };
        let mut trouble = self.work.trouble(LOCK).map(String::from);
        if let Some(Going::Failed { text, .. }) = &going {
            trouble = Some(text.clone());
        }
        Window {
            title,
            under: self.under(now),
            progress,
            can_check: self.work.is_there() && !self.checking && going.is_none(),
            nothing: list.is_empty().then(|| match (&self.updates, &going) {
                (_, Some(_)) => "New versions of Doma and what comes with it".into(),
                // It stands across the window already.
                (None, None) if self.work.service_trouble().is_some() => String::new(),
                (None, None) => self
                    .unknown
                    .clone()
                    .unwrap_or_else(|| "Asking what is new".into()),
                (Some(updates), None) if updates.checked.is_none() => {
                    "New versions are listed here.".into()
                }
                (Some(_), None) => "Nothing new".into(),
            }),
            rows: list
                .iter()
                .map(|update| line(update, some_tested, taken || self.compiles()))
                .collect(),
            sign,
            note: match (
                first,
                compiles.or(selected).or(note).or(untested).or(versions),
            ) {
                (Some(first), Some(note)) => Some(format!("{first} {note}")),
                (first, note) => first.or(note),
            },
            trouble,
            main,
            can_main,
            can_undo: main == Main::Retry && can_main,
        }
    }

    /// Why what is listed now isn't offered, if this window was there when somebody looked.
    fn reason(&self) -> Option<&str> {
        let checked = &self.updates.as_ref()?.checked;
        let reason = self.reason.as_ref()?;
        (reason.checked == *checked).then_some(&reason.text)
    }

    /// `2 security fixes and 8 new versions`.
    fn found(&self) -> String {
        let Some(updates) = &self.updates else {
            return "Updates".into();
        };
        if updates.checked.is_none() && updates.list.is_empty() {
            return "Not checked yet".into();
        }
        let fixes = updates.list.iter().filter(|update| update.security).count();
        let versions = updates.list.len() - fixes;
        let count = |n: usize, one: &str| match n {
            1 => format!("1 {one}"),
            n => format!(
                "{} {one}{}",
                number(n),
                if one.ends_with('x') { "es" } else { "s" }
            ),
        };
        match (fixes, versions) {
            (0, 0) => "Everything is up to date".into(),
            (fixes, 0) => count(fixes, "security fix"),
            (0, versions) => count(versions, "new version"),
            (fixes, versions) => {
                format!(
                    "{} and {}",
                    count(fixes, "security fix"),
                    count(versions, "new version")
                )
            }
        }
    }

    fn under(&self, now: &ZonedDateTime) -> String {
        if self.checking {
            return "Checking".into();
        }
        if let Some((doing, _)) = &self.trying {
            return format!("Doma tries them out on this computer: {doing}");
        }
        let checked = self
            .updates
            .as_ref()
            .and_then(|updates| updates.checked.as_deref());
        let mut text = match checked {
            _ if self.checked_now => "Checked just now.".into(),
            Some(checked) => match when(checked, now) {
                Some(when) => format!("Checked {when}."),
                None => String::new(),
            },
            None if self.updates.is_some() => {
                return "Check now looks for security fixes and new versions.".into();
            }
            None => return String::new(),
        };
        if self.work.computers().len() > 1 {
            text.push_str(" All your computers get them.");
        }
        text.trim_start().into()
    }
}

/// What the job of a trial says about new versions that don't work together, as one or two sentences.
fn reason(job: &Job) -> Option<String> {
    let text = job.result.as_ref()?.get("trouble")?.as_str()?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut text = shorten(&words.join(" "), REASON);
    if !text.ends_with(['.', '!', '?', '\u{2026}']) {
        text.push('.');
    }
    (!words.is_empty()).then_some(text)
}

/// Other changes that were built together with the update take effect with it.
fn also(changes: &[String]) -> Option<String> {
    let others: Vec<&str> = changes
        .iter()
        .map(String::as_str)
        .filter(|change| *change != "System update")
        .collect();
    (!others.is_empty()).then(|| format!("Takes effect with it: {}.", others.join(", ")))
}

/// `some_tested`: the new versions were tried out together, so one that wasn't tested isn't on this computer.
fn line(update: &Update, some_tested: bool, compiles: bool) -> Line {
    Line {
        name: update.name.clone(),
        title: if update.title.is_empty() {
            update.name.clone()
        } else {
            update.title.clone()
        },
        from: update.from.clone(),
        to: update.to.clone(),
        kind: if update.security {
            "Security fix"
        } else if update.tested {
            "Tested"
        } else if some_tested {
            "On the others"
        } else {
            "Not ready yet"
        },
        goes_in: update.tested || compiles,
    }
}

/// `today 13:30`, `yesterday 13:30`, `on Monday 13:30` or `on 12 December`, seen from now.
pub fn when(time: &str, now: &ZonedDateTime) -> Option<String> {
    let time: jiff::Timestamp = time.parse().ok()?;
    let time = time.to_zoned_datetime(now.time_zone().clone());
    let days = now.date().since(time.date()).ok()?.get_days();
    Some(match days {
        // A clock that was wrong for a while says "tomorrow".
        ..=0 => format!("today {}", time.strftime("%H:%M")),
        1 => format!("yesterday {}", time.strftime("%H:%M")),
        2..=6 => format!("on {}", time.strftime("%A %H:%M")),
        _ if time.year() == now.year() => format!("on {}", time.strftime("%-d %B")),
        _ => format!("on {}", time.strftime("%-d %B %Y")),
    })
}

/// The state, for tests.
impl Model {
    #[doc(hidden)]
    pub fn state(&self) -> Option<&State> {
        self.work.state()
    }
}
