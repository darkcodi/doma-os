//! What Software knows and decides. It draws nothing, waits for nothing and asks nobody directly.

use crate::service::{Ask, Reply, Told, Trouble};
use crate::shelf::{App, DEBIAN, DOWNLOAD, FLATHUB, Shelf};
use crate::words::{about, and, keys, number, size};
pub use crate::work::Going;
use crate::work::{News, Work, over};
use doma_bus::types::PendingState;
use doma_downloads::Download;
use doma_profile::{Change, Computers, FileApp, needs_system};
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
    pub install: Option<Button>,
    pub remove: Option<Button>,
    pub open: Option<Button>,
    /// "Version" and "5.1", in the order to show them.
    pub facts: Vec<(&'static str, String)>,
    /// What is going on with it.
    pub going: Option<Going>,
    /// Something didn't work.
    pub trouble: Option<String>,
}

/// A window with a question, in front of the main one.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogView {
    pub title: String,
    /// The name of the icon it shows.
    pub icon: String,
    pub heading: String,
    /// Said more quietly, below.
    pub more: Vec<String>,
    pub confirm: &'static str,
    pub can_confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "ask")]
enum Dialog {
    Remove {
        app: String,
    },
    /// The owner is looking at an earlier version. Changing something means keeping it.
    Keep {
        version: String,
        then: Intent,
    },
}

/// What the owner has decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Intent {
    app: String,
    install: bool,
}

/// What is kept while the app isn't running. Every field can be missing, and unknown ones are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    query: String,
    selected: Option<String>,
    dialog: Option<serde_json::Value>,
}

/// Where an app is between the profile and the running system.
#[derive(Debug, Clone, PartialEq)]
enum Standing {
    Absent,
    Installed,
    /// On its way in, or out.
    Going {
        removing: bool,
        state: PendingState,
        /// It is only a link, and nobody has to activate it.
        of_the_set: bool,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Flathub {
    #[default]
    NotAsked,
    Reading,
    Over,
}

/// At most one lookup is outstanding. If the search changes during a download,
/// the last complete query gets the next turn.
struct Lookup {
    words: String,
    job: Option<String>,
    next: Option<String>,
}

enum Rows {
    Places(Vec<u32>),
    /// Apps by name, because the profile can name one that the catalog hasn't.
    Names(Vec<String>),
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
    /// Whether the list of Flathub was asked for since Software is open. Once is enough.
    flathub: Flathub,
    debian: Option<Lookup>,
    debian_error: Option<String>,
    selected: Option<String>,
    /// Where the selected one is in `rows`.
    at: Option<usize>,
    /// To be shown once the catalog is there.
    wanted: Option<String>,

    work: Work,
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
        Model {
            shelf: None,
            shelf_trouble: None,
            query: saved.query,
            only_installed: false,
            rows: Rows::Places(Vec::new()),
            rows_for: String::new(),
            searching: None,
            flathub: Flathub::default(),
            debian: None,
            debian_error: None,
            selected: saved.selected,
            at: None,
            wanted,
            work: Work::default(),
            dialog: saved.dialog.and_then(|d| serde_json::from_value(d).ok()),
            keeping: None,
            out: vec![Effect::ReadShelf],
        }
    }

    pub fn save(&self) -> serde_json::Value {
        let saved = Saved {
            query: self.query.clone(),
            selected: self.selected.clone(),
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
                // Places and outstanding search results belonged to the previous catalog.
                self.searching = None;
                self.rows = Rows::Places(Vec::new());
                self.rows_for.clear();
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
        if self.query != words {
            self.debian_error = None;
        }
        self.query = words.into();
        self.fill();
    }

    pub(crate) fn debian_words(&self) -> Option<String> {
        if self.only_installed || !self.work.is_there() || self.query.len() > 512 {
            return None;
        }
        let words = self.words();
        (!words.is_empty()).then_some(words)
    }

    pub(crate) fn read_debian(&mut self) {
        let Some(words) = self.debian_words() else {
            return;
        };
        self.debian_error = None;
        if let Some(active) = &mut self.debian {
            active.next = Some(words);
            return;
        }
        self.out.push(Effect::Ask(Ask::ReadDebian(words.clone())));
        self.debian = Some(Lookup {
            words,
            job: None,
            next: None,
        });
    }

    fn debian_done(&mut self, error: Option<String>) {
        let Some(active) = self.debian.take() else {
            return;
        };
        let wanted = self.debian_words();
        if Some(&active.words) == wanted.as_ref() {
            self.debian_error = error;
        }
        // A failed request can still have updated other publishers.
        self.out.push(Effect::ReadShelf);
        if active.next.is_some() && active.next == wanted {
            self.read_debian();
        }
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
        if wanted
            && self.flathub == Flathub::NotAsked
            && self.work.is_there()
            && self
                .shelf
                .as_ref()
                .is_some_and(|shelf| shelf.wants_flathub())
        {
            self.flathub = Flathub::Reading;
            self.out.push(Effect::Ask(Ask::ReadFlathub));
        }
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
        let mut apps: BTreeMap<(String, String), ()> = BTreeMap::new();
        let software = &state.setup.software;
        let nixpkgs = software.apps.iter().cloned();
        let flathub = software.flathub.keys().map(|id| format!("{FLATHUB}{id}"));
        let named = software.files.keys().map(|app| format!("{DOWNLOAD}{app}"));
        let files = state.downloads.iter().map(|download| download.id.clone());
        let files = named.chain(files);
        for name in nixpkgs.chain(flathub).chain(files) {
            let app = self.app(&name);
            let text = format!("{} {} {name}", app.title, app.summary).to_lowercase();
            if words.split(' ').all(|word| text.contains(word)) {
                apps.insert((app.title.to_lowercase(), name.clone()), ());
            }
        }
        apps.into_keys().map(|(_, name)| name).collect()
    }

    /// Finds the selected app in a new list. If it isn't there, the first one is selected instead, but only of what somebody has
    /// searched for or installed. In the list that Software opens with, the first one would look like a recommendation.
    fn locate(&mut self) {
        let place = match (&self.selected, &self.rows, &self.shelf) {
            (Some(name), Rows::Places(places), Some(shelf)) => shelf
                .place(name)
                .and_then(|place| places.iter().position(|p| *p == place)),
            (Some(name), Rows::Names(names), _) => names.iter().position(|n| n == name),
            _ => None,
        };
        let asked = self.only_installed || !self.words().is_empty();
        self.at = place.or((asked && self.count() > 0).then_some(0));
    }

    fn download(&self, id: &str) -> Option<&Download> {
        let mut all = self
            .work
            .state()
            .into_iter()
            .flat_map(|state| &state.downloads);
        all.find(|download| download.id == id)
    }

    /// How the profile has an app from a file, if it has it.
    fn named(&self, id: &str) -> Option<&FileApp> {
        let app = id.strip_prefix(DOWNLOAD)?;
        self.work.state()?.setup.software.files.get(app)
    }

    fn app(&self, name: &str) -> App {
        if let Some(download) = self.download(name) {
            return App {
                name: name.into(),
                title: download.title.clone(),
                summary: match &*download.comment {
                    "" => format!("From {}", download.file),
                    comment => comment.into(),
                },
                version: Some(download.version.clone()),
                size: Some(download.size),
                icon_file: download.icon.clone(),
                has_window: Some(true),
                ..App::default()
            };
        }
        if let Some(named) = self.named(name) {
            return App {
                title: named.title.clone(),
                summary: "An app from a file, as your profile has it".into(),
                version: named.version.clone(),
                ..App::unknown(name)
            };
        }
        let shelf = self.shelf.as_ref();
        shelf
            .and_then(|shelf| Some(shelf.app(shelf.place(name)?)))
            .unwrap_or_else(|| App::unknown(name))
    }

    fn newer_debian(&self, name: &str) -> Option<String> {
        if !name.starts_with(DEBIAN) {
            return None;
        }
        let installed = self.download(name)?;
        let shelf = self.shelf.as_ref()?;
        let latest = shelf.app(shelf.place(name)?).version?;
        doma_debian::newer(&latest, &installed.version).then_some(latest)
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
        if label.is_empty()
            && let Some(source) = App::source(&app.name)
        {
            label = source.into();
        }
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
                0 => String::new(),
                more => format!("Search finds {} more.", about(more)),
            };
        }
        // While a search runs, the last number stays. It would only flicker.
        if self.rows_for.is_empty() {
            "Searching".into()
        } else {
            let found = number(self.count());
            match self.flathub {
                Flathub::Reading => format!("{found} found. Reading the list of Flathub"),
                _ if !self.only_installed && self.debian.is_some() => {
                    format!("{found} found. Looking for Debian packages")
                }
                _ if !self.only_installed && self.debian_error.is_some() => {
                    format!("{found} found. Some Debian lists are missing")
                }
                _ => format!("{found} found"),
            }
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
        } else if !self.only_installed && self.debian.is_some() {
            "Looking for Debian packages".into()
        } else if !self.only_installed
            && let Some(error) = &self.debian_error
        {
            error.clone()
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
            Some(News::State) if self.only_installed => self.fill(),
            Some(News::Kept) => {
                if let Some(intent) = self.keeping.take() {
                    self.apply(&intent);
                }
            }
            Some(News::Gone) => {
                self.keeping = None;
                self.debian = None;
            }
            Some(News::Refused) => self.keeping = None,
            Some(News::Answer { ask, reply }) => self.answered(ask, reply),
            Some(News::Job(job)) if job.kind == "list" && over(&job) => {
                if self.debian.as_ref().and_then(|active| active.job.as_ref()) == Some(&job.id) {
                    self.debian_done(job.error);
                } else if !job
                    .about
                    .as_deref()
                    .is_some_and(|id| id.starts_with("debian:"))
                {
                    self.flathub = Flathub::Over;
                    self.out.push(Effect::ReadShelf);
                }
            }
            Some(News::Ready | News::State | News::Job(_)) | None => {}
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
            (Ask::Cancel(_) | Ask::Open(_), Err(trouble)) => self.work.complain(None, trouble.text),
            // Everything else is there all the same.
            (Ask::ReadFlathub, Err(_)) => self.flathub = Flathub::Over,
            (Ask::ReadFlathub, Ok(Reply::Job(job))) if over(&job) => {
                self.flathub = Flathub::Over;
                self.out.push(Effect::ReadShelf);
            }
            (Ask::ReadDebian(words), reply)
                if self
                    .debian
                    .as_ref()
                    .is_some_and(|active| active.words == words) =>
            {
                match reply {
                    Ok(Reply::Job(job)) if over(&job) => self.debian_done(job.error),
                    Ok(Reply::Job(job)) => {
                        if let Some(active) = &mut self.debian {
                            active.job = Some(job.id);
                        }
                    }
                    Err(error) if error.kind != crate::service::Kind::Unsupported => {
                        self.debian_done(Some(error.text))
                    }
                    _ => self.debian_done(None),
                }
            }
            _ => {}
        }
    }

    fn current(&self) -> Option<String> {
        Some(self.app_in(self.at?)?.name)
    }

    fn standing(&self, app: &str) -> Standing {
        let Some(state) = self.work.state() else {
            return Standing::Absent;
        };
        let pending = self.work.pending(&key(app));
        let here = match app.strip_prefix(FLATHUB) {
            Some(id) => state.setup.software.flathub.contains_key(id),
            None if app.starts_with(DOWNLOAD) => match pending {
                Some(_) => self.named(app).is_some(),
                None => self.download(app).is_some(),
            },
            None => state.setup.software.apps.iter().any(|name| name == app),
        };
        match pending {
            Some(pending) => Standing::Going {
                removing: !here,
                state: self.work.state_of(pending),
                of_the_set: pending.app_of_the_set().is_some(),
            },
            None if here => Standing::Installed,
            None => Standing::Absent,
        }
    }

    /// The selected app, with everything to say and do about it.
    pub fn detail(&self) -> Option<Detail> {
        let app = self.app_in(self.at?)?;
        let standing = self.standing(&app.name);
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
        let free = self.work.is_free();
        let is_there = stays || standing == Standing::Installed;
        let open = (is_there && app.has_window != Some(false)).then_some(Button {
            enabled: true,
            default: true,
        });
        Some(Detail {
            summary: summary(&app, &standing),
            install: ((!here && !stays) || self.newer_debian(&app.name).is_some()).then_some(
                Button {
                    enabled: free,
                    default: open.is_none(),
                },
            ),
            remove: here.then_some(Button {
                enabled: free,
                default: false,
            }),
            open,
            facts: self.facts(&app, &standing),
            going: self.work.going(&key(&app.name)),
            trouble: self.work.trouble(&key(&app.name)).map(Into::into),
            app,
        })
    }

    fn facts(&self, app: &App, standing: &Standing) -> Vec<(&'static str, String)> {
        let mut facts = Vec::new();
        let mut fact = |name, value: Option<String>| {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                facts.push((name, value));
            }
        };
        if let Some(latest) = self.newer_debian(&app.name) {
            fact(
                "Version",
                self.download(&app.name).map(|app| app.version.clone()),
            );
            fact("Available", Some(latest));
        } else {
            fact("Version", app.version.clone());
        }
        fact("Size", app.size.map(size));
        fact(
            "From",
            match self.download(&app.name) {
                Some(download) => Some(download.file.clone()),
                None => app
                    .repository
                    .clone()
                    .or_else(|| App::source(&app.name).map(String::from)),
            },
        );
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
        if *standing == Standing::Absent && needs_system(&app.name) {
            fact("System", Some(NEEDS_SYSTEM.into()));
        }
        facts
    }
}

// Doing something.

impl Model {
    pub fn open(&mut self) {
        if let Some(detail) = self.detail().filter(|detail| detail.open.is_some()) {
            self.work.forget_trouble();
            self.out.push(Effect::Ask(Ask::Open(detail.app.name)));
        }
    }

    pub fn open_about(&mut self) {
        self.out.push(Effect::Ask(Ask::Open("about".into())));
    }

    /// Installs the selected app.
    pub fn install(&mut self) {
        let Some(detail) = self.detail() else { return };
        if !detail.install.is_some_and(|button| button.enabled) {
            return;
        }
        self.decide(Intent {
            app: detail.app.name,
            install: true,
        });
    }

    /// Asks before the selected app is removed.
    pub fn remove(&mut self) {
        let Some(detail) = self.detail() else { return };
        if !detail.remove.is_some_and(|button| button.enabled) {
            return;
        }
        self.dialog = Some(Dialog::Remove {
            app: detail.app.name,
        });
    }

    pub fn dialog(&self) -> Option<DialogView> {
        Some(match self.dialog.as_ref()? {
            Dialog::Remove { app } => {
                let its_file = self.download(app).map(|download| download.file.clone());
                let app = self.app(app);
                let mut more = vec![match its_file {
                    Some(file) => format!(
                        "Your files stay. Its settings go with it, and so does Doma's copy of {file}."
                    ),
                    None => "Your files stay. The version before this one stays in History.".into(),
                }];
                let gone = self.shortcuts_of(&app.name);
                if !gone.is_empty() {
                    let gone: Vec<String> = gone.iter().map(|k| keys(k)).collect();
                    let goes = if gone.len() == 1 { "goes" } else { "go" };
                    more.push(format!("{} {goes} with it.", and(&gone)));
                }
                DialogView {
                    title: format!("Remove {}", app.title),
                    heading: format!("Remove {}?", app.title),
                    icon: app.icon().into(),
                    more,
                    confirm: "Remove",
                    can_confirm: true,
                }
            }
            Dialog::Keep { version, .. } => {
                let (heading, more) = crate::words::earlier_version(version);
                DialogView {
                    title: "Keep this version?".into(),
                    icon: "question".into(),
                    heading,
                    more: vec![more.into()],
                    confirm: "Keep this version",
                    can_confirm: self.work.is_free(),
                }
            }
        })
    }

    pub fn dismiss(&mut self) {
        self.dialog = None;
    }

    pub fn confirm(&mut self) {
        if !self.dialog().is_some_and(|dialog| dialog.can_confirm) {
            return;
        }
        match self.dialog.take() {
            Some(Dialog::Remove { app }) => self.decide(Intent {
                app,
                install: false,
            }),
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
        if let Some(id) = app.strip_prefix(FLATHUB)
            && intent.install
        {
            let text = format!("Asking Flathub for {}", self.app(&app).title);
            let ask = Ask::InstallFromFlathub(id.into());
            return self.work.begin(&key(&app), &text, ask, false);
        }
        if intent.install && app.starts_with(DEBIAN) {
            let text = format!("Getting {} ready", self.app(&app).title);
            return self
                .work
                .begin(&key(&app), &text, Ask::InstallFromDebian(app), false);
        }
        if self.download(&app).is_some() {
            // The service takes it out of the profile, too.
            let ask = Ask::RemoveDownload(app.clone());
            return self.work.begin(&key(&app), "Taking it away", ask, false);
        }
        // One setup is for one computer, and the profile service knows its place in the files.
        let computers = Computers::All;
        let mut changes = Vec::new();
        if intent.install {
            changes.push(Change::AddApp { app, computers });
        } else {
            changes.push(taken_out(&app));
            // A shortcut to an app that is gone does nothing.
            let shortcuts = self.shortcuts_of(&app).into_iter();
            changes.extend(shortcuts.map(|keys| Change::RemoveShortcut {
                keys,
                computers: computers.clone(),
            }));
        }
        let text = if intent.install {
            "Adding it to your profile"
        } else {
            "Taking it out of your profile"
        };
        self.work
            .begin(&key(&intent.app), text, Ask::Apply(changes), true);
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
        let computers = Computers::All;
        let key = key(&app);
        let opposite = match (removing, app.strip_prefix(FLATHUB)) {
            (true, Some(id)) => Ask::InstallFromFlathub(id.into()),
            (true, None) if app.starts_with(DOWNLOAD) => match self.back_in(&app) {
                Some(change) => Ask::Apply(vec![change]),
                None => return,
            },
            (true, None) => Ask::Apply(vec![Change::AddApp { app, computers }]),
            (false, _) => Ask::Apply(vec![taken_out(&app)]),
        };
        self.work.undo(&key, opposite);
    }

    /// Names an app from a file in the profile again, as it is here.
    fn back_in(&self, app: &str) -> Option<Change> {
        let download = self.download(app)?;
        let named = FileApp {
            title: download.title.clone(),
            version: Some(download.version.clone()).filter(|version| !version.is_empty()),
            address: download.address.clone()?,
            sha256: download.sha256.clone(),
        };
        Some(Change::Set {
            key: key(app),
            value: serde_json::to_value(named).ok()?,
            computers: Computers::All,
        })
    }
}

/// What an app costs that isn't only a link in the set of apps. Said before **Install**.
const NEEDS_SYSTEM: &str =
    "It becomes a part of the system. That takes some minutes, and you activate it at the end.";

/// The change that takes an app out of the profile.
fn taken_out(app: &str) -> Change {
    let computers = Computers::All;
    match app.starts_with(FLATHUB) || app.starts_with(DOWNLOAD) {
        true => Change::Unset {
            key: key(app),
            computers,
        },
        false => Change::RemoveApp {
            app: app.into(),
            computers,
        },
    }
}

/// The key of an app in the list of differences.
fn key(app: &str) -> String {
    if let Some(id) = app.strip_prefix(FLATHUB) {
        return format!("software.flathub.{id}");
    }
    match app.strip_prefix(DOWNLOAD) {
        // It is in no profile.
        Some(_) if app.starts_with(DEBIAN) => app.into(),
        Some(id) => format!("software.files.{id}"),
        None => format!("software.apps.{app}"),
    }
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
