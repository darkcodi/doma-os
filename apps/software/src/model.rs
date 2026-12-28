//! What Software knows and decides. It draws nothing, waits for nothing and asks nobody directly.

use crate::service::{Ask, Reply, Told, Trouble};
use crate::shelf::{App, Shelf};
use crate::words::{about, and, keys, number, size};
pub use crate::work::Going;
use crate::work::{News, Work, over};
use doma_bus::types::{Job, JobState, PendingState};
use doma_profile::{Change, Computers, needs_system};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Something the model wants done beside the interface.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Answered with [`Model::told`].
    Ask(Ask),
    /// Read the catalog. Answered with [`Model::shelf`].
    ReadShelf,
    /// Search the catalog. Answered with [`Model::found`]. There is never more than one search at a time.
    Search { words: String },
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    /// The name of its icon, which the look may not have.
    pub icon: String,
    /// Its icon as a file, for that case.
    pub icon_file: Option<PathBuf>,
    pub title: String,
    pub summary: String,
    /// "Installed", "Downloading" and the like. Empty for most.
    pub label: String,
}

/// A button that is there. Whether it can be used is another question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    pub enabled: bool,
    /// `Return` presses it.
    pub default: bool,
}

/// The selected app.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub app: App,
    pub summary: String,
    pub try_it: Button,
    pub install: Option<Button>,
    pub remove: Option<Button>,
    pub open: Option<Button>,
    /// "Version" and "5.1", in the order to show them.
    pub facts: Vec<(&'static str, String)>,
    /// What is going on with it.
    pub going: Option<Going>,
    pub trial: Option<TrialView>,
    /// Something didn't work.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrialView {
    pub text: String,
    pub percent: Option<u8>,
    /// It hasn't started yet, so there is no window to close.
    pub can_cancel: bool,
}

/// A window with a question, in front of the main one.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogView {
    pub title: String,
    /// The name of the icon it shows.
    pub icon: String,
    pub heading: String,
    pub computers: Vec<Tick>,
    /// Said more quietly, below.
    pub more: Vec<String>,
    pub confirm: &'static str,
    pub can_confirm: bool,
}

/// One computer in the question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Tick {
    pub computer: String,
    pub on: bool,
    /// It has the app already, so there is nothing to decide.
    #[serde(default)]
    pub fixed: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "ask")]
enum Dialog {
    Install {
        app: String,
        ticks: Vec<Tick>,
    },
    Remove {
        app: String,
        ticks: Vec<Tick>,
    },
    /// The owner is looking at an earlier version. Changing something means keeping it.
    Keep {
        version: String,
        then: Intent,
    },
}

/// What the owner has decided, for these computers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Intent {
    app: String,
    install: bool,
    /// Empty if there is only one.
    computers: Vec<String>,
}

/// What is kept while the app isn't running. Every field can be missing, and unknown ones are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    query: String,
    only_installed: bool,
    selected: Option<String>,
    /// Apps on trial and their jobs, which go on without this window.
    trials: BTreeMap<String, String>,
    dialog: Option<serde_json::Value>,
}

/// Where an app is between the profile and the running system.
#[derive(Debug, Clone, PartialEq)]
enum Standing {
    Absent,
    /// On these other computers only.
    Elsewhere(Vec<String>),
    Installed,
    /// On its way in, or out.
    Going {
        removing: bool,
        state: PendingState,
        /// It is only a link, and nobody has to activate it.
        of_the_set: bool,
    },
}

enum Rows {
    Places(Vec<u32>),
    /// Apps by name, because the profile can name one that the catalog hasn't.
    Names(Vec<String>),
}

struct Trial {
    /// Until the service has given it one, there is none.
    job: Option<Job>,
}

pub struct Model {
    shelf: Option<Arc<dyn Shelf>>,
    shelf_trouble: Option<String>,
    query: String,
    only_installed: bool,
    rows: Rows,
    /// The words that `rows` are the result of.
    rows_for: String,
    /// The words that a search is running for.
    searching: Option<String>,
    selected: Option<String>,
    /// Where the selected one is in `rows`.
    at: Option<usize>,
    /// To be shown once the catalog is there.
    wanted: Option<String>,

    work: Work,
    trials: BTreeMap<String, Trial>,
    dialog: Option<Dialog>,
    /// To do once the version on the visit is kept.
    keeping: Option<Intent>,
    out: Vec<Effect>,
}

impl Model {
    /// Starts with what was saved, and with the app that somebody wants to see.
    pub fn start(saved: Option<serde_json::Value>, wanted: Option<String>) -> Model {
        let saved: Saved = saved
            .and_then(|saved| serde_json::from_value(saved).ok())
            .unwrap_or_default();
        let trials = saved.trials.into_iter().map(|(app, id)| {
            let job = Job {
                id,
                kind: "try-app".into(),
                about: None,
                state: JobState::Waiting,
                text: String::new(),
                percent: None,
                error: None,
                code: None,
                result: None,
            };
            (app, Trial { job: Some(job) })
        });
        Model {
            shelf: None,
            shelf_trouble: None,
            query: saved.query,
            only_installed: saved.only_installed,
            rows: Rows::Places(Vec::new()),
            rows_for: String::new(),
            searching: None,
            selected: saved.selected,
            at: None,
            wanted,
            work: Work::default(),
            trials: trials.collect(),
            dialog: saved.dialog.and_then(|d| serde_json::from_value(d).ok()),
            keeping: None,
            out: vec![Effect::ReadShelf],
        }
    }

    pub fn save(&self) -> serde_json::Value {
        let trials = self.trials.iter();
        let trials =
            trials.filter_map(|(app, trial)| Some((app.clone(), trial.job.as_ref()?.id.clone())));
        let saved = Saved {
            query: self.query.clone(),
            only_installed: self.only_installed,
            selected: self.selected.clone(),
            trials: trials.collect(),
            dialog: self
                .dialog
                .as_ref()
                .and_then(|d| serde_json::to_value(d).ok()),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }

    /// What has to be done now. Ask after every call that changes something.
    pub fn effects(&mut self) -> Vec<Effect> {
        self.out
            .extend(self.work.asks().into_iter().map(Effect::Ask));
        std::mem::take(&mut self.out)
    }
}

// Finding apps.

impl Model {
    /// The catalog is there, or can't be read.
    pub fn shelf(&mut self, shelf: Result<Arc<dyn Shelf>, String>) {
        match shelf {
            Ok(shelf) => {
                self.shelf = Some(shelf);
                self.shelf_trouble = None;
                self.fill();
                if let Some(app) = self.wanted.take() {
                    self.show(&app);
                }
            }
            Err(text) => self.shelf_trouble = Some(text),
        }
    }

    pub fn read_shelf_again(&mut self) {
        self.shelf_trouble = None;
        self.out.push(Effect::ReadShelf);
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn find(&mut self, words: &str) {
        self.query = words.into();
        self.fill();
    }

    pub fn only_installed(&self) -> bool {
        self.only_installed
    }

    pub fn show_only_installed(&mut self, only: bool) {
        self.only_installed = only;
        self.fill();
    }

    /// Shows an app that another program asked for, by its name or as `doma:software/blender`.
    pub fn show(&mut self, app: &str) {
        let app = app.strip_prefix("doma:software").unwrap_or(app);
        let app = app.trim_matches('/');
        if app.is_empty() {
            return;
        }
        let Some(shelf) = self.shelf.clone() else {
            self.wanted = Some(app.into());
            return;
        };
        let place = shelf.place(app);
        self.selected = Some(app.into());
        self.only_installed = false;
        self.query = match place {
            Some(place) if shelf.well_known().contains(&place) => String::new(),
            Some(place) => shelf.app(place).title,
            // A misspelled name still finds something.
            None => app.into(),
        };
        self.fill();
    }

    /// The result of a search.
    pub fn found(&mut self, words: &str, places: Vec<u32>) {
        if self.searching.as_deref() == Some(words) {
            self.searching = None;
        }
        // Every result that is newer than the one on screen is better than waiting for the last letter.
        if !self.only_installed && !self.words().is_empty() {
            self.rows = Rows::Places(places);
            self.rows_for = words.into();
            self.locate();
        }
        self.search();
    }

    fn words(&self) -> String {
        self.query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    /// Puts the right apps into the list, at once where that is possible.
    fn fill(&mut self) {
        let words = self.words();
        if self.only_installed {
            self.rows = Rows::Names(self.installed(&words));
            self.rows_for = words;
        } else if words.is_empty() {
            let known = self.shelf.as_ref().map(|shelf| shelf.well_known());
            self.rows = Rows::Places(known.unwrap_or_default());
            self.rows_for = words;
        } else {
            // Until the first result is there, the installed apps would be the wrong list.
            if matches!(self.rows, Rows::Names(_)) {
                self.rows = Rows::Places(Vec::new());
                self.rows_for.clear();
            }
            self.search();
        }
        self.locate();
    }

    fn search(&mut self) {
        let words = self.words();
        let wanted = !self.only_installed && !words.is_empty() && words != self.rows_for;
        if wanted && self.searching.is_none() && self.shelf.is_some() {
            self.searching = Some(words.clone());
            self.out.push(Effect::Search { words });
        }
    }

    /// The apps in the profile that fit these words, by title.
    fn installed(&self, words: &str) -> Vec<String> {
        let Some(state) = self.work.state() else {
            return Vec::new();
        };
        let names = state.apps.keys().chain(&state.setup.software.apps);
        let mut apps: BTreeMap<(String, String), ()> = BTreeMap::new();
        for name in names {
            let app = self.app(name);
            let text = format!("{} {} {name}", app.title, app.summary).to_lowercase();
            if words.split(' ').all(|word| text.contains(word)) {
                apps.insert((app.title.to_lowercase(), name.clone()), ());
            }
        }
        apps.into_keys().map(|(_, name)| name).collect()
    }

    /// Finds the selected app in a new list. If it isn't there, the first one is selected instead.
    fn locate(&mut self) {
        let place = match (&self.selected, &self.rows, &self.shelf) {
            (Some(name), Rows::Places(places), Some(shelf)) => shelf
                .place(name)
                .and_then(|place| places.iter().position(|p| *p == place)),
            (Some(name), Rows::Names(names), _) => names.iter().position(|n| n == name),
            _ => None,
        };
        self.at = place.or((self.count() > 0).then_some(0));
    }

    fn app(&self, name: &str) -> App {
        let shelf = self.shelf.as_ref();
        shelf
            .and_then(|shelf| Some(shelf.app(shelf.place(name)?)))
            .unwrap_or_else(|| App::unknown(name))
    }

    pub fn count(&self) -> usize {
        match &self.rows {
            Rows::Places(places) => places.len(),
            Rows::Names(names) => names.len(),
        }
    }

    fn app_in(&self, row: usize) -> Option<App> {
        match &self.rows {
            Rows::Places(places) => {
                let place = *places.get(row)?;
                Some(self.shelf.as_ref()?.app(place))
            }
            Rows::Names(names) => Some(self.app(names.get(row)?)),
        }
    }

    pub fn row(&self, row: usize) -> Option<Row> {
        let app = self.app_in(row)?;
        let standing = self.standing(&app.name);
        let mut label = label(&standing);
        if label.is_empty() && app.unfree {
            label = "Unfree".into();
        }
        Some(Row {
            label,
            icon: app.icon().into(),
            icon_file: app.icon_file.clone(),
            summary: summary(&app, &standing),
            name: app.name,
            title: app.title,
        })
    }

    /// Where an app is in the list. For tests, which look for rows that are out of sight.
    pub fn row_of(&self, name: &str) -> Option<usize> {
        match &self.rows {
            Rows::Places(places) => {
                let place = self.shelf.as_ref()?.place(name)?;
                places.iter().position(|p| *p == place)
            }
            Rows::Names(names) => names.iter().position(|n| n == name),
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.at
    }

    pub fn select(&mut self, row: usize) {
        if let Some(app) = self.app_in(row) {
            self.selected = Some(app.name);
            self.at = Some(row);
        }
    }

    /// What stands beside the search field.
    pub fn hint(&self) -> String {
        if self.words().is_empty() || self.shelf.is_none() {
            if self.only_installed {
                return match self.count() {
                    0 => String::new(),
                    n => format!("{} installed", number(n)),
                };
            }
            let Some(shelf) = &self.shelf else {
                return String::new();
            };
            return match shelf.count().saturating_sub(self.count()) {
                0 => "Well-known apps".into(),
                more => format!("Well-known apps first. Search finds {} more.", about(more)),
            };
        }
        // While a search runs, the last number stays. It would only flicker.
        if self.rows_for.is_empty() {
            "Searching".into()
        } else {
            format!("{} found", number(self.count()))
        }
    }

    /// What the list says when it is empty.
    pub fn nothing(&self) -> Option<String> {
        if self.count() > 0 {
            return None;
        }
        Some(if let Some(trouble) = &self.shelf_trouble {
            trouble.clone()
        } else if self.shelf.is_none() {
            "Reading the list of apps".into()
        } else if self.only_installed && self.work.state().is_none() {
            "Doma's profile service hasn't said yet what is installed.".into()
        } else if self.only_installed && self.words().is_empty() {
            "Nothing is installed yet.".into()
        } else if self.searching.is_some() {
            "Searching".into()
        } else {
            "Nothing by that name. Try a shorter word.".into()
        })
    }

    /// The catalog can't be read, and trying again may help.
    pub fn shelf_failed(&self) -> bool {
        self.shelf_trouble.is_some()
    }
}

// How things are.

impl Model {
    /// Something came back, or happened by itself.
    pub fn told(&mut self, told: Told) {
        match self.work.told(told) {
            Some(News::Ready) => {
                let jobs = self.trials.values().filter_map(|trial| trial.job.as_ref());
                for job in jobs.map(|job| job.id.clone()).collect::<Vec<_>>() {
                    self.work.ask(Ask::Job(job));
                }
            }
            Some(News::Gone) => {
                self.trials.clear();
                self.keeping = None;
            }
            Some(News::State) if self.only_installed => self.fill(),
            Some(News::Kept) => {
                if let Some(intent) = self.keeping.take() {
                    self.apply(&intent);
                }
            }
            Some(News::Refused) => self.keeping = None,
            Some(News::Job(job)) => self.trial_moved(job),
            Some(News::Answer { ask, reply }) => self.answered(ask, reply),
            Some(News::State) | None => {}
        }
    }

    pub fn try_service_again(&mut self) {
        self.work.try_service_again();
    }

    /// What stands across the window if apps can't be installed at all.
    pub fn service_trouble(&self) -> Option<&str> {
        self.work.service_trouble()
    }

    fn answered(&mut self, ask: Ask, reply: Result<Reply, Trouble>) {
        match (ask, reply) {
            (Ask::Try(app), Ok(Reply::Job(job))) => {
                let trial = Trial {
                    job: Some((*job).clone()),
                };
                self.trials.insert(app, trial);
                // It may be over already.
                self.told(Told::JobChanged(job));
            }
            (Ask::Job(_), Ok(Reply::Job(job))) => self.told(Told::JobChanged(job)),
            // From before this window was opened again, and nobody remembers it.
            (Ask::Job(id), Err(_)) => self
                .trials
                .retain(|_, trial| trial.job.as_ref().is_none_or(|job| job.id != id)),
            (Ask::Try(app), Err(trouble)) => {
                self.trials.remove(&app);
                self.work.complain(Some(key(&app)), trouble.text);
            }
            (Ask::Cancel(_) | Ask::Open(_), Err(trouble)) => self.work.complain(None, trouble.text),
            _ => {}
        }
    }

    fn trial_moved(&mut self, job: Job) {
        let mut trials = self.trials.iter_mut();
        let trial = trials.find(|(_, t)| t.job.as_ref().is_some_and(|j| j.id == job.id));
        let Some((app, trial)) = trial else { return };
        if over(&job) {
            let app = app.clone();
            self.trials.remove(&app);
            if let Some(error) = job.error {
                self.work.complain(Some(key(&app)), error);
            }
        } else {
            trial.job = Some(job);
        }
    }

    fn current(&self) -> Option<String> {
        Some(self.app_in(self.at?)?.name)
    }

    fn several(&self) -> bool {
        self.work.computers().len() > 1
    }

    /// The computers that have an app in the profile, this one first.
    fn places(&self, app: &str) -> Vec<String> {
        let Some(has) = self.work.state().and_then(|state| state.apps.get(app)) else {
            return Vec::new();
        };
        let all = self.work.computers();
        all.into_iter().filter(|name| has.contains(name)).collect()
    }

    fn standing(&self, app: &str) -> Standing {
        let Some(state) = self.work.state() else {
            return Standing::Absent;
        };
        let here = state.setup.software.apps.iter().any(|name| name == app);
        match self.work.pending(&key(app)) {
            Some(pending) => Standing::Going {
                removing: !here,
                state: self.work.state_of(pending),
                of_the_set: pending.app_of_the_set().is_some(),
            },
            None if here => Standing::Installed,
            None => match self.places(app) {
                places if places.is_empty() => Standing::Absent,
                places => Standing::Elsewhere(places),
            },
        }
    }

    /// The selected app, with everything to say and do about it.
    pub fn detail(&self) -> Option<Detail> {
        let app = self.app_in(self.at?)?;
        let standing = self.standing(&app.name);
        let places = self.places(&app.name);
        let here = matches!(&standing, Standing::Installed)
            || matches!(&standing, Standing::Going { removing, .. } if !removing);
        // It should be gone, and that didn't work. So it is as good as before, and Undo and Retry stand beside the reason.
        let stays = matches!(
            &standing,
            Standing::Going {
                removing: true,
                state: PendingState::Failed,
                of_the_set: true
            }
        );
        let everywhere = if self.several() {
            places.len() == self.work.computers().len()
        } else {
            here || stays
        };
        let free = self.work.is_free();
        let trial = self.trials.get(&app.name);
        let is_there = stays || standing == Standing::Installed;
        let open = (is_there && app.has_window != Some(false)).then_some(Button {
            enabled: true,
            default: true,
        });
        Some(Detail {
            summary: summary(&app, &standing),
            try_it: Button {
                enabled: self.work.is_there() && trial.is_none(),
                default: false,
            },
            install: (!everywhere).then_some(Button {
                enabled: free,
                default: !here && open.is_none(),
            }),
            remove: (here || !places.is_empty()).then_some(Button {
                enabled: free,
                default: false,
            }),
            open,
            facts: self.facts(&app, &standing, &places),
            going: self
                .work
                .going(&key(&app.name))
                .or_else(|| self.on_its_way(&app.name)),
            trial: trial.map(|trial| self.trial(&app, trial)),
            trouble: self.work.trouble(&key(&app.name)).map(Into::into),
            app,
        })
    }

    fn facts(
        &self,
        app: &App,
        standing: &Standing,
        places: &[String],
    ) -> Vec<(&'static str, String)> {
        let mut facts = Vec::new();
        let mut fact = |name, value: Option<String>| {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                facts.push((name, value));
            }
        };
        fact("Version", app.version.clone());
        fact("Size", app.size.map(size));
        fact("Made by", app.maker.clone());
        if app.maker.is_none() {
            fact("Website", app.website.as_deref().map(address));
        }
        if app.insecure {
            fact(
                "Caution",
                Some("It has known security holes that nobody has fixed".into()),
            );
        }
        if app.unfree {
            fact(
                "License",
                Some("Unfree. It limits what you may do with the app".into()),
            );
        }
        let is_new = matches!(standing, Standing::Absent | Standing::Elsewhere(_));
        if is_new && needs_system(&app.name) {
            fact("System", Some(NEEDS_SYSTEM.into()));
        }
        if self.several() {
            fact("On", Some(and(places)));
        }
        facts
    }

    fn trial(&self, app: &App, trial: &Trial) -> TrialView {
        let open = trial
            .job
            .as_ref()
            .is_some_and(|job| job.state == JobState::Waiting);
        let text = trial
            .job
            .as_ref()
            .map(|job| job.text.clone())
            .unwrap_or_default();
        TrialView {
            text: if open {
                format!(
                    "{} is open for a try. Close it, and its settings are gone.",
                    app.title
                )
            } else if text.is_empty() {
                format!("Getting {} ready", app.title)
            } else {
                text
            },
            percent: trial
                .job
                .as_ref()
                .filter(|_| !open)
                .and_then(|job| job.percent),
            can_cancel: !open && trial.job.is_some(),
        }
    }

    /// Other computers get a change only once it is in the repository.
    fn on_its_way(&self, app: &str) -> Option<Going> {
        let mut uncommitted = self.work.state()?.status.uncommitted.iter();
        let change = uncommitted.find(|change| change.difference.key == key(app))?;
        let mut others = change.difference.computers.clone();
        if others.is_empty() {
            others = self.places(app);
        }
        others.retain(|name| !self.work.is_this_one(name));
        if others.is_empty() {
            return None;
        }
        let gets = if others.len() == 1 { "gets" } else { "get" };
        Some(Going::Note(format!(
            "Commit and push it in Your changes. {} {gets} it with the next Get changes.",
            and(&others)
        )))
    }
}

// Doing something.

impl Model {
    pub fn try_app(&mut self) {
        let Some(detail) = self.detail().filter(|detail| detail.try_it.enabled) else {
            return;
        };
        self.work.forget_trouble();
        self.trials
            .insert(detail.app.name.clone(), Trial { job: None });
        self.out.push(Effect::Ask(Ask::Try(detail.app.name)));
    }

    pub fn cancel_trial(&mut self) {
        let trial = self.current().and_then(|app| self.trials.get(&app));
        if let Some(job) = trial.and_then(|trial| trial.job.as_ref()) {
            self.out.push(Effect::Ask(Ask::Cancel(job.id.clone())));
        }
    }

    pub fn open(&mut self) {
        if let Some(detail) = self.detail().filter(|detail| detail.open.is_some()) {
            self.work.forget_trouble();
            self.out.push(Effect::Ask(Ask::Open(detail.app.name)));
        }
    }

    pub fn open_about(&mut self) {
        self.out.push(Effect::Ask(Ask::Open("about".into())));
    }

    /// Installs the selected app, after the question which computers if there are several.
    pub fn install(&mut self) {
        let Some(detail) = self.detail() else { return };
        if !detail.install.is_some_and(|button| button.enabled) {
            return;
        }
        let app = detail.app.name;
        if !self.several() {
            return self.decide(Intent {
                app,
                install: true,
                computers: Vec::new(),
            });
        }
        let has = self.places(&app);
        let ticks = self.work.computers().into_iter().map(|computer| {
            let fixed = has.contains(&computer);
            Tick {
                on: true,
                fixed,
                note: if fixed {
                    "Has it already".into()
                } else if self.work.is_this_one(&computer) {
                    "This one".into()
                } else {
                    "Arrives when it gets the changes".into()
                },
                computer,
            }
        });
        self.dialog = Some(Dialog::Install {
            app,
            ticks: ticks.collect(),
        });
    }

    /// Asks before the selected app is removed.
    pub fn remove(&mut self) {
        let Some(detail) = self.detail() else { return };
        if !detail.remove.is_some_and(|button| button.enabled) {
            return;
        }
        let app = detail.app.name;
        let ticks: Vec<Tick> = if self.several() {
            let places = self.places(&app).into_iter();
            places
                .map(|computer| Tick {
                    on: true,
                    fixed: false,
                    note: if self.work.is_this_one(&computer) {
                        "This one".into()
                    } else {
                        "Goes when it gets the changes".into()
                    },
                    computer,
                })
                .collect()
        } else {
            Vec::new()
        };
        self.dialog = Some(Dialog::Remove { app, ticks });
    }

    pub fn dialog(&self) -> Option<DialogView> {
        Some(match self.dialog.as_ref()? {
            Dialog::Install { app, ticks } => {
                let app = self.app(app);
                let mut more = Vec::new();
                if app.insecure {
                    more.push(format!(
                        "{} has known security holes that nobody has fixed.",
                        app.title
                    ));
                }
                if app.unfree {
                    more.push(format!(
                        "{} is unfree software. Its license limits what you may do with it.",
                        app.title
                    ));
                }
                if needs_system(&app.name) {
                    more.push(NEEDS_SYSTEM.into());
                }
                DialogView {
                    title: format!("Install {}", app.title),
                    icon: app.icon().into(),
                    heading: "On which computers?".into(),
                    computers: ticks.clone(),
                    more,
                    confirm: "Install",
                    can_confirm: ticks.iter().any(|tick| tick.on && !tick.fixed),
                }
            }
            Dialog::Remove { app, ticks } => {
                let app = self.app(app);
                let mut more =
                    vec!["Your files stay. The version before this one stays in History.".into()];
                let gone = self.shortcuts_of(&app.name);
                let here = ticks.is_empty()
                    || ticks
                        .iter()
                        .any(|t| t.on && self.work.is_this_one(&t.computer));
                if here && !gone.is_empty() {
                    let gone: Vec<String> = gone.iter().map(|k| keys(k)).collect();
                    let goes = if gone.len() == 1 { "goes" } else { "go" };
                    more.push(format!("{} {goes} with it.", and(&gone)));
                }
                DialogView {
                    title: format!("Remove {}", app.title),
                    heading: if ticks.len() > 1 {
                        "From which computers?".into()
                    } else if let [only] = ticks.as_slice() {
                        format!("Remove {} from {}?", app.title, only.computer)
                    } else {
                        format!("Remove {}?", app.title)
                    },
                    // With one computer there is nothing to tick.
                    computers: if ticks.len() > 1 {
                        ticks.clone()
                    } else {
                        Vec::new()
                    },
                    icon: app.icon().into(),
                    more,
                    confirm: "Remove",
                    can_confirm: ticks.is_empty() || ticks.iter().any(|tick| tick.on),
                }
            }
            Dialog::Keep { version, .. } => {
                let (heading, more) = crate::words::earlier_version(version);
                DialogView {
                    title: "Keep this version?".into(),
                    icon: "question".into(),
                    heading,
                    computers: Vec::new(),
                    more: vec![more.into()],
                    confirm: "Keep this version",
                    can_confirm: self.work.is_free(),
                }
            }
        })
    }

    pub fn tick(&mut self, computer: &str, on: bool) {
        if let Some(Dialog::Install { ticks, .. } | Dialog::Remove { ticks, .. }) = &mut self.dialog
        {
            for tick in ticks
                .iter_mut()
                .filter(|t| t.computer == computer && !t.fixed)
            {
                tick.on = on;
            }
        }
    }

    pub fn toggle(&mut self, computer: &str) {
        let ticks = self
            .dialog()
            .map(|dialog| dialog.computers)
            .unwrap_or_default();
        if let Some(tick) = ticks.iter().find(|tick| tick.computer == computer) {
            self.tick(computer, !tick.on);
        }
    }

    pub fn dismiss(&mut self) {
        self.dialog = None;
    }

    pub fn confirm(&mut self) {
        if !self.dialog().is_some_and(|dialog| dialog.can_confirm) {
            return;
        }
        match self.dialog.take() {
            Some(Dialog::Install { app, ticks }) => {
                // With those that have it already, so that an app for all of them stands in one place in the profile.
                let on = ticks.into_iter().filter(|tick| tick.on);
                self.decide(Intent {
                    app,
                    install: true,
                    computers: on.map(|tick| tick.computer).collect(),
                });
            }
            Some(Dialog::Remove { app, ticks }) => {
                let on = ticks.into_iter().filter(|tick| tick.on);
                self.decide(Intent {
                    app,
                    install: false,
                    computers: on.map(|tick| tick.computer).collect(),
                });
            }
            Some(Dialog::Keep { then, .. }) => {
                self.work.begin(
                    &key(&then.app),
                    "Keeping this version",
                    Ask::KeepVersion,
                    false,
                );
                self.keeping = Some(then);
            }
            None => {}
        }
    }

    fn decide(&mut self, intent: Intent) {
        if let Some(version) = self.work.visiting() {
            self.dialog = Some(Dialog::Keep {
                version: version.into(),
                then: intent,
            });
        } else {
            self.apply(&intent);
        }
    }

    fn apply(&mut self, intent: &Intent) {
        let app = intent.app.clone();
        let computers = match intent.computers.as_slice() {
            [] => Computers::All,
            names => Computers::Only(names.to_vec()),
        };
        // Another computer builds its own system.
        let here = intent.computers.is_empty()
            || intent
                .computers
                .iter()
                .any(|name| self.work.is_this_one(name));
        let mut changes = Vec::new();
        if intent.install {
            changes.push(Change::AddApp { app, computers });
        } else {
            changes.push(Change::RemoveApp {
                app: app.clone(),
                computers: computers.clone(),
            });
            // A shortcut to an app that is gone does nothing. Those of other computers aren't known here.
            if here {
                let shortcuts = self.shortcuts_of(&app).into_iter();
                changes.extend(shortcuts.map(|keys| Change::RemoveShortcut {
                    keys,
                    computers: computers.clone(),
                }));
            }
        }
        let text = if intent.install {
            "Adding it to your profile"
        } else {
            "Taking it out of your profile"
        };
        self.work
            .begin(&key(&intent.app), text, Ask::Apply(changes), here);
    }

    fn shortcuts_of(&self, app: &str) -> Vec<String> {
        let state = self.work.state().into_iter();
        let all = state.flat_map(|state| &state.setup.shortcuts);
        all.filter(|shortcut| shortcut.open.as_deref() == Some(app))
            .map(|shortcut| shortcut.keys.clone())
            .collect()
    }

    /// Activates everything that was built together with the selected app.
    pub fn activate(&mut self) {
        if let Some(app) = self.current() {
            self.work.activate(&key(&app));
        }
    }

    /// Builds what is waiting, or tries again what failed.
    pub fn build(&mut self) {
        self.work.build();
    }

    /// Takes the change to the selected app back.
    pub fn undo(&mut self) {
        let Some(app) = self.current() else { return };
        let Standing::Going { removing, .. } = self.standing(&app) else {
            return;
        };
        let here = self.work.computers().into_iter().next();
        let computers = match here.filter(|_| self.several()) {
            Some(here) => Computers::Only(vec![here]),
            None => Computers::All,
        };
        let key = key(&app);
        let opposite = if removing {
            Change::AddApp { app, computers }
        } else {
            Change::RemoveApp { app, computers }
        };
        self.work.undo(&key, Ask::Apply(vec![opposite]));
    }
}

/// What an app costs that isn't only a link in the set of apps. Said before **Install**.
const NEEDS_SYSTEM: &str =
    "It becomes a part of the system. That takes some minutes, and you activate it at the end.";

/// The key of an app in the list of differences.
fn key(app: &str) -> String {
    format!("software.apps.{app}")
}

/// Without what every address begins with.
fn address(website: &str) -> String {
    let address = website
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    address
        .trim_start_matches("www.")
        .trim_end_matches('/')
        .into()
}

fn summary(app: &App, standing: &Standing) -> String {
    if !app.summary.is_empty() {
        app.summary.clone()
    } else if *standing == Standing::Absent {
        app.name.clone()
    } else {
        "Not in the list of apps".into()
    }
}

fn label(standing: &Standing) -> String {
    match standing {
        Standing::Absent => String::new(),
        Standing::Elsewhere(places) => format!("On {}", and(places)),
        Standing::Installed => "Installed".into(),
        Standing::Going {
            removing,
            state,
            of_the_set: true,
        } if matches!(state, PendingState::Building | PendingState::Failed) => {
            match (state, removing) {
                (PendingState::Building, false) => "Downloading",
                (PendingState::Building, true) => "Being removed",
                // Nothing has changed.
                (_, false) => "Not installed",
                (_, true) => "Installed",
            }
            .into()
        }
        Standing::Going {
            removing, state, ..
        } => match state {
            PendingState::Failed => "Build failed",
            PendingState::NeedsRestart => "After a restart",
            PendingState::NeedsSignIn => "After signing in",
            _ if *removing => "Being removed",
            PendingState::Waiting => "Not active yet",
            PendingState::Building => "Building",
            PendingState::Built => "Built, not active yet",
        }
        .into(),
    }
}
