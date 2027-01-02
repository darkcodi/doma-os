//! Default Programs: which app opens which kind of file or link. A choice is a line under `[open-with]` of the profile. Where that says
//! nothing, the page shows who gets it, as the session does when something opens.

#[cfg(test)]
pub mod fake;
pub mod live;
mod rows;

use crate::desk::Desk;
use crate::page::{Cx, Latest, Page, Watch};
use crate::view;
use doma_profile::Change;
use doma_taskbar::installed::Opener;
use doma_taskbar::model::apps::{Icon, Kind};
use doma_taskbar::open_with::Program;
use doma_taskbar::pictures::{Pictures, read_all};
use doma_toolkit::{Columns, Event, Picture, Selection, View, ViewCx, WindowSpec};
pub use rows::Row;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

pub const KEY: &str = "default-apps";
/// The switch for the question when an app wants to change something here.
pub const ASK: &str = "security.default-apps";
pub const PROGRAMS: usize = 0;
pub const FILES: usize = 1;
/// The first line in **Open With** for a kind that has one in the profile. No app has an ID like this.
pub const NO_CHOICE: &str = "";

/// What isn't in the profile: kinds, and the ID of the app that gets them.
pub type Opens = BTreeMap<String, String>;
/// Hears that something may be different.
pub type Tell = Arc<dyn Fn() + Send + Sync>;

/// What is installed.
#[derive(Debug, Clone, Default)]
pub struct Installed {
    pub apps: Vec<Opener>,
    /// The endings of a kind of file, with their dot, the best known first.
    pub endings: BTreeMap<String, Vec<String>>,
    /// Other names for a kind. No file is called that.
    pub aliases: BTreeSet<String>,
}

/// Who knows which apps there are.
pub trait Source: Send + Sync + 'static {
    /// Reads the disk.
    fn installed(&self) -> Installed;
    /// Who gets each of these kinds. Reads the disk for each.
    fn opens(&self, kinds: &[String]) -> Opens;
    /// Tells once at first, and then of changes, for as long as it runs.
    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// One field on the first tab.
#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    /// The last part of its ID.
    pub key: &'static str,
    pub name: &'static str,
    pub kinds: &'static [&'static str],
}

/// An app for web addresses gets all of these, whatever it says about each.
const WEB: Group = Group {
    key: "web",
    name: "Web browser",
    kinds: &[
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "text/html",
        "application/xhtml+xml",
    ],
};

/// In the order of the window. What is rare is on the second tab only.
pub const GROUPS: &[Group] = &[
    WEB,
    Group {
        key: "mail",
        name: "E-mail",
        kinds: &["x-scheme-handler/mailto", "message/rfc822"],
    },
    Group {
        key: "pictures",
        name: "Pictures",
        kinds: &[
            "image/jpeg",
            "image/png",
            "image/gif",
            "image/webp",
            "image/bmp",
            "image/tiff",
            "image/svg+xml",
            "image/avif",
            "image/heif",
            "image/jxl",
        ],
    },
    // Other files with text in them, such as `.toml`, follow plain text.
    Group {
        key: "text",
        name: "Text",
        kinds: &["text/plain", "text/markdown", "text/x-log"],
    },
    Group {
        key: "music",
        name: "Music",
        kinds: &[
            "audio/mpeg",
            "audio/flac",
            "audio/mp4",
            "audio/aac",
            "audio/ogg",
            "audio/x-vorbis+ogg",
            "audio/x-opus+ogg",
            "audio/vnd.wave",
            "audio/x-wav",
            "audio/x-ms-wma",
        ],
    },
    Group {
        key: "videos",
        name: "Videos",
        kinds: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/quicktime",
            "video/vnd.avi",
            "video/x-msvideo",
            "video/mpeg",
            "video/ogg",
            "video/x-ms-wmv",
        ],
    },
    Group {
        key: "pdf",
        name: "PDF",
        kinds: &["application/pdf"],
    },
];

impl Group {
    pub fn id(&self) -> String {
        format!("settings.default-apps.{}", self.key)
    }

    fn is_web(&self) -> bool {
        self.key == WEB.key
    }

    /// Whether the app belongs into the list of this field. A word processor says that it opens web pages, too, and is no browser.
    fn is_for(&self, app: &Opener) -> bool {
        let links = |kind: &&&str| !self.is_web() || kind.starts_with("x-scheme-handler/");
        self.kinds
            .iter()
            .filter(links)
            .any(|kind| can_open(app, kind))
    }
}

pub fn can_open(app: &Opener, kind: &str) -> bool {
    app.kinds.iter().any(|own| own == kind)
}

/// What a field shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now {
    /// Nobody has looked yet.
    Unknown,
    None,
    Several,
    /// The ID of the app. It may not be installed.
    App(String),
}

/// The window **Open With**.
#[derive(Debug, Clone)]
pub struct Question {
    pub row: Row,
    pub programs: Vec<Program>,
    pub chosen: Option<usize>,
}

pub enum Msg {
    Changed,
    Installed(u64, Box<Installed>, Opens),
    /// The kinds that are only on the second tab.
    Opens(u64, Opens),
    Pictures(Vec<(PathBuf, Option<Picture>)>),
}

pub struct DefaultApps {
    source: Arc<dyn Source>,
    watch: Option<Watch>,
    looks: Latest,
    tab: usize,
    installed: Option<Installed>,
    opens: Opens,
    /// Whether somebody is looking who gets the kinds of the second tab, or has.
    has_asked_for_all: bool,
    pub pictures: Pictures,
    rows: Vec<Row>,
    /// The kind in the selected line.
    selected: Option<String>,
    pub columns: Option<Columns>,
    pub question: Option<Question>,
}

impl DefaultApps {
    pub fn new(source: Arc<dyn Source>) -> DefaultApps {
        DefaultApps {
            source,
            watch: None,
            looks: Latest::default(),
            tab: PROGRAMS,
            installed: None,
            opens: Opens::new(),
            has_asked_for_all: false,
            pictures: Pictures::default(),
            rows: Vec::new(),
            selected: None,
            columns: None,
            question: None,
        }
    }

    fn apps(&self) -> &[Opener] {
        self.installed.as_ref().map_or(&[], |all| &all.apps)
    }

    pub fn app(&self, id: &str) -> Option<&Opener> {
        self.apps().iter().find(|app| app.app.id == id)
    }

    /// Both the profile and the apps are known.
    pub fn is_ready(&self, desk: &Desk) -> bool {
        desk.setup().is_some() && self.installed.is_some()
    }

    /// The ID of the app that gets this kind: what the profile says, and otherwise what the session finds.
    fn opens<'a>(&'a self, kind: &str, desk: &'a Desk) -> Option<&'a str> {
        let chosen = desk.setup().and_then(|setup| setup.open_with.get(kind));
        chosen.or_else(|| self.opens.get(kind)).map(String::as_str)
    }

    /// The name of an app, also of one that isn't here.
    pub fn name_of(&self, id: &str) -> String {
        match self.app(id) {
            Some(app) => app.app.name.clone(),
            None => format!("{}, not installed", doma_permissions::plain(id)),
        }
    }

    // The tab Programs.

    /// A kind that the app can't open stays with another one, and that makes it no mixed choice. For the web, every kind counts.
    pub fn now(&self, group: &Group, desk: &Desk) -> Now {
        if !self.is_ready(desk) {
            return Now::Unknown;
        }
        let kinds = group.kinds.iter();
        let opened: Vec<(&str, &str)> = kinds
            .filter_map(|kind| Some((*kind, self.opens(kind, desk)?)))
            .collect();
        let apps: BTreeSet<&str> = opened.iter().map(|(_, app)| *app).collect();
        let has_all_it_can = |id: &&&str| {
            let Some(app) = self.app(id) else {
                return false;
            };
            let mut own = opened.iter().filter(|(kind, _)| can_open(app, kind));
            group.is_for(app) && own.all(|(_, now)| *now == **id)
        };
        let mut whole = apps.iter().filter(has_all_it_can);
        match (apps.len(), whole.next(), whole.next()) {
            (0, ..) => Now::None,
            (1, ..) => Now::App(apps.first().copied().unwrap_or_default().to_owned()),
            (_, Some(one), None) if !group.is_web() => Now::App((*one).to_owned()),
            _ => Now::Several,
        }
    }

    /// The apps for a field, real browsers first. The one that has it now is always among them, if it is installed.
    pub fn choices(&self, group: &Group, desk: &Desk) -> Vec<&Opener> {
        let now = self.now(group, desk);
        let has_it = |app: &Opener| matches!(&now, Now::App(id) if *id == app.app.id);
        let fits = |app: &&Opener| (group.is_for(app) && !app.app.hidden) || has_it(app);
        let mut apps: Vec<&Opener> = self.apps().iter().filter(fits).collect();
        apps.sort_by_cached_key(|app| {
            let is_browser = app.app.kind == Some(Kind::Browser);
            (group.is_web() && !is_browser, app.app.name.to_lowercase())
        });
        apps
    }

    pub fn choose(&self, group: &Group, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
        let choices = self.choices(group, desk);
        let Some(app) = choices.get(at).filter(|_| self.is_ready(desk)) else {
            return;
        };
        let kinds = group.kinds.iter().copied();
        let kinds = kinds.filter(|kind| group.is_web() || can_open(app, kind));
        cx.apply(changes(kinds, Some(&app.app.id), desk));
    }

    // The question when an app wants to change something.

    pub fn asks(desk: &Desk) -> bool {
        desk.setup()
            .is_some_and(|setup| setup.security.default_apps)
    }

    pub fn set_asks(on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Change::Set {
            key: ASK.into(),
            value: on.into(),
            computers: desk.this_computer(),
        }]);
    }

    // The tab Files and links.

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn at(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows
            .iter()
            .position(|row| row.kinds.contains(selected))
    }

    pub fn select(&mut self, selection: &Selection) {
        let row = selection.single().and_then(|at| self.rows.get(at));
        self.selected = row.map(|row| row.kinds[0].clone());
    }

    fn make_rows(&mut self, desk: &Desk) {
        self.rows = match (&self.installed, desk.setup()) {
            (Some(installed), Some(setup)) => {
                rows::all(installed, &setup.open_with, |kind| self.opens(kind, desk))
            }
            _ => Vec::new(),
        };
    }

    /// **Change…** for the selected line.
    pub fn change(&mut self, desk: &Desk) {
        let Some(row) = self.at().map(|at| self.rows[at].clone()) else {
            return;
        };
        let can = |app: &Opener| row.kinds.iter().any(|kind| can_open(app, kind));
        let has_it = |app: &Opener| row.app.as_ref() == Some(&app.app.id);
        // Nobody can open an address with an app that doesn't know that kind. A file is another matter.
        let fits = |app: &&Opener| {
            has_it(app) || !app.app.hidden && (can(app) || app.takes_files && !row.is_link())
        };
        let mut apps: Vec<&Opener> = self.apps().iter().filter(fits).collect();
        apps.sort_by_cached_key(|app| (!has_it(app), !can(app), app.app.name.to_lowercase()));
        let chosen = desk.setup().map(|setup| &setup.open_with);
        let has_choice = chosen.is_some_and(|own| row.kinds.iter().any(|k| own.contains_key(k)));
        let none = has_choice.then(|| Program {
            id: NO_CHOICE.into(),
            name: "No choice of my own".into(),
            icon: Icon::look("programs"),
        });
        let programs: Vec<Program> = none
            .into_iter()
            .chain(apps.into_iter().map(|app| Program {
                id: app.app.id.clone(),
                name: app.app.name.clone(),
                icon: app.app.icon.clone(),
            }))
            .collect();
        let now = programs
            .iter()
            .position(|program| row.app.as_ref() == Some(&program.id));
        self.question = Some(Question {
            chosen: now,
            programs,
            row,
        });
    }

    pub fn answer(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(question) = self.question.take() else {
            return;
        };
        let Some(program) = question.chosen.and_then(|at| question.programs.get(at)) else {
            return;
        };
        let app = (program.id != NO_CHOICE).then_some(program.id.as_str());
        let kinds = question.row.kinds.iter().map(String::as_str);
        cx.apply(changes(kinds, app, desk));
    }

    // Looking.

    fn look(&mut self, cx: &mut Cx<Msg>) {
        let (source, turn) = (self.source.clone(), self.looks.next());
        self.has_asked_for_all = false;
        cx.block(move || {
            let kinds = GROUPS.iter().flat_map(|group| group.kinds);
            let kinds: Vec<String> = kinds.map(|kind| (*kind).to_owned()).collect();
            let opens = source.opens(&kinds);
            Msg::Installed(turn, Box::new(source.installed()), opens)
        });
    }

    /// There are hundreds of kinds, so this waits until somebody wants to see them.
    fn look_for_all(&mut self, cx: &mut Cx<Msg>) {
        let Some(installed) = self.installed.as_ref().filter(|_| self.tab == FILES) else {
            return;
        };
        if std::mem::replace(&mut self.has_asked_for_all, true) {
            return;
        }
        let is_known = |kind: &str| GROUPS.iter().any(|group| group.kinds.contains(&kind));
        let kinds: Vec<String> = rows::kinds(installed)
            .filter(|kind| !is_known(kind))
            .map(str::to_owned)
            .collect();
        let (source, turn) = (self.source.clone(), self.looks);
        let turn = turn.asked();
        cx.block(move || Msg::Opens(turn, source.opens(&kinds)));
    }

    fn look_at_icons(&mut self, cx: &mut Cx<Msg>) {
        let icons = self.apps().iter().filter_map(|app| match &app.app.icon {
            Icon::File(file) => Some(file),
            Icon::Look(_) => None,
        });
        let missing = self.pictures.missing(icons);
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            cx.block(move || Msg::Pictures(read_all(missing)));
        }
    }
}

/// Lets an app have these kinds. Without one, the profile says nothing about them any more.
fn changes<'a>(
    kinds: impl Iterator<Item = &'a str>,
    app: Option<&str>,
    desk: &Desk,
) -> Vec<Change> {
    let change = |kind: &str| {
        let (key, computers) = (format!("open-with.{kind}"), desk.this_computer());
        match app {
            Some(app) => Change::Set {
                key,
                value: app.into(),
                computers,
            },
            None => Change::Unset { key, computers },
        }
    };
    let own = desk.setup().map(|setup| &setup.open_with);
    let has_line = |kind: &&str| own.is_some_and(|own| own.contains_key(*kind));
    kinds
        .filter(|kind| app.is_some() || has_line(kind))
        .map(change)
        .collect()
}

impl Page for DefaultApps {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        KEY
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let source = self.source.clone();
        let watch =
            cx.watch(move |sender| source.watch(Arc::new(move || sender.send(Msg::Changed))));
        self.watch = Some(watch);
    }

    fn turned(&mut self, tab: usize, _: &Desk, cx: &mut Cx<Msg>) {
        self.tab = tab;
        self.look_for_all(cx);
    }

    fn hide(&mut self) {
        let columns = self.columns.take();
        *self = DefaultApps {
            columns,
            ..DefaultApps::new(self.source.clone())
        };
    }

    fn desk_changed(&mut self, desk: &Desk, _: &mut Cx<Msg>) {
        self.make_rows(desk);
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        // The window has closed.
        if self.watch.is_none() {
            return;
        }
        match message {
            Msg::Changed => self.look(cx),
            Msg::Installed(turn, installed, opens) if self.looks.is(turn) => {
                self.installed = Some(*installed);
                // What is known about the others is better than nothing until somebody has looked again.
                let groups = || GROUPS.iter().flat_map(|group| group.kinds);
                self.opens
                    .retain(|kind, _| !groups().any(|own| own == kind));
                self.opens.extend(opens);
                self.make_rows(desk);
                self.look_at_icons(cx);
                self.look_for_all(cx);
            }
            Msg::Opens(turn, opens) if self.looks.is(turn) => {
                let groups = || GROUPS.iter().flat_map(|group| group.kinds);
                self.opens.retain(|kind, _| groups().any(|own| own == kind));
                self.opens.extend(opens);
                self.make_rows(desk);
            }
            Msg::Installed(..) | Msg::Opens(..) => {}
            Msg::Pictures(read) => self.pictures.learn(read),
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let is_field = place == "ask" || GROUPS.iter().any(|group| group.key == place);
        (is_field || place == "files").then(|| format!("settings.default-apps.{place}"))
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["Programs", "Files and links"]
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        match place {
            "files" => FILES,
            _ => PROGRAMS,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::default_apps::view(self, tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::default_apps::event(self, event, desk, cx);
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::default_apps::windows(self)
    }

    fn window_view(&self, _: &str, _: &Desk, cx: &ViewCx) -> View {
        view::default_apps::open_with(self, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        if list == doma_taskbar::open_with::LIST {
            let question = self.question.as_ref()?;
            return question.programs.iter().position(|one| one.name == name);
        }
        self.rows.iter().position(|row| row.name == name)
    }
}
