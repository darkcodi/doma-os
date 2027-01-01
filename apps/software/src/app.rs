//! Software as an app: carries out what the model wants, and shows what it says.

use crate::model::{Effect, Model};
use crate::pictures::{Pictures, Source};
use crate::service::{Ask, Services, Told};
use crate::settings::{Done, Settings};
use crate::shelf::{Catalogs, Shelf};
use crate::view;
use doma_debian::Sources;
use doma_toolkit::{
    App, AppInfo, Cx, Event, Key, KeyPress, Mods, Picture, Start, Value, View, ViewCx, What,
    WindowSpec,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "software",
    name: "Software",
};

/// What comes back from everything that takes time.
pub enum Msg {
    /// The services can be asked from now on.
    Connected(Box<Services>),
    Told(Told),
    Shelf(u64, Result<Arc<dyn Shelf>, String>),
    /// The owner has stopped typing for a moment.
    ReadDebian(u64),
    Found {
        shelf: Arc<dyn Shelf>,
        words: String,
        places: Vec<u32>,
    },
    /// The view needs pictures that aren't loaded yet.
    PicturesWanted,
    Pictures(Vec<(Source, Arc<Picture>)>),
}

/// Everything outside of this window: the services, and the catalog on the disk.
pub trait Outside: 'static {
    /// Begins to listen, once at the start and again if nobody answered.
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// The services are there.
    fn connected(&mut self, services: Services);
    fn ask(&mut self, ask: Ask, cx: &mut Cx<Msg>);
    /// Opens the catalog.
    fn read_shelf(&mut self, serial: u64, sources: Sources, cx: &mut Cx<Msg>);
}

/// The real one.
#[derive(Default)]
pub struct Desktop {
    services: Option<Services>,
}

impl Outside for Desktop {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        cx.listen(|sender| {
            let connected = sender.clone();
            Services::attach(
                move |services| connected.send(Msg::Connected(Box::new(services))),
                move |told| sender.send(Msg::Told(told)),
            )
        });
    }

    fn connected(&mut self, services: Services) {
        self.services = Some(services);
    }

    fn ask(&mut self, ask: Ask, cx: &mut Cx<Msg>) {
        match self.services.clone() {
            Some(services) => cx.spawn(async move { Msg::Told(services.answer(ask).await) }),
            // There was no bus. Maybe there is one now, and then everything is asked again.
            None => self.listen(cx),
        }
    }

    fn read_shelf(&mut self, serial: u64, sources: Sources, cx: &mut Cx<Msg>) {
        cx.work(move || Msg::Shelf(serial, open_shelf(&sources)));
    }
}

/// The catalog of the running Doma build, or the newer one that an update has brought.
fn open_shelf(sources: &Sources) -> Result<Arc<dyn Shelf>, String> {
    use doma_updates::Catalog;
    let catalog = match std::env::var_os("DOMA_CATALOG") {
        Some(file) => Catalog::open(&PathBuf::from(file)),
        None => Catalog::newest(&shipped(), &cache()),
    };
    catalog
        .map(|catalog| {
            // Nobody has searched yet, or it is a broken one. A search gets it.
            let flathub = Catalog::open(&cache().join("flathub").join(doma_updates::catalog::FILE));
            let debian = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute())
                .map(|home| doma_debian::apps(&home, sources))
                .unwrap_or_default();
            Arc::new(Catalogs::new(catalog, flathub.ok()).with_debian(debian)) as Arc<dyn Shelf>
        })
        .map_err(|error| error.to_string())
}

/// `share/doma` in the build that this program belongs to.
fn shipped() -> PathBuf {
    doma_beside::build().unwrap_or_default().join("share/doma")
}

fn cache() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    cache
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".cache"))
        .join("doma")
}

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Choices {
    only_installed: bool,
    #[serde(flatten)]
    sources: Sources,
}

pub struct Software {
    pub(crate) model: Model,
    /// Following a link can show Everything without changing the owner's choice.
    choices: Choices,
    pub(crate) settings: Option<Settings>,
    shelf: Option<Arc<dyn Shelf>>,
    shelf_read: u64,
    debian_words: Option<String>,
    debian_request: u64,
    outside: Box<dyn Outside>,
    pub(crate) pictures: Pictures,
    /// The selected app has to come into sight, but the catalog can be faster than the window.
    reveal: bool,
}

impl Software {
    /// The real one: `doma_toolkit::run_once(APP, Software::new)`.
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Software {
        Software::with(Desktop::default(), start, cx)
    }

    /// With other services, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> Software {
        let wanted = start.args.first().cloned();
        let choices: Choices = cx.preferences_as();
        let mut model = Model::start(start.saved, wanted);
        model.show_only_installed(choices.only_installed);
        let mut software = Software {
            model,
            choices,
            settings: None,
            shelf: None,
            shelf_read: 0,
            debian_words: None,
            debian_request: 0,
            outside: Box::new(outside),
            pictures: Pictures::new(cx.sender()),
            reveal: false,
        };
        software.outside.listen(cx);
        software.carry_out(cx);
        software
    }

    /// Does what the model wants now.
    fn carry_out(&mut self, cx: &mut Cx<Msg>) {
        // Search locally on each keystroke. Only the final words decide which publishers
        // to contact, and a new catalog arriving never starts the same request again.
        let words = self.model.debian_words();
        if self.debian_words != words {
            self.debian_words = words;
            self.debian_request += 1;
            if self.debian_words.is_some() {
                cx.after(
                    Duration::from_millis(350),
                    Msg::ReadDebian(self.debian_request),
                );
            }
        }
        for effect in self.model.effects() {
            match effect {
                Effect::Ask(ask) => self.outside.ask(ask, cx),
                Effect::ReadShelf => {
                    self.shelf_read += 1;
                    self.outside
                        .read_shelf(self.shelf_read, self.choices.sources.clone(), cx);
                }
                Effect::Search { words } => {
                    let Some(shelf) = self.shelf.clone() else {
                        continue;
                    };
                    cx.work(move || Msg::Found {
                        places: shelf.search(&words),
                        shelf,
                        words,
                    });
                }
            }
        }
    }

    fn reveal_selected(&mut self, cx: &mut Cx<Msg>) {
        if let Some(row) = self.model.selected() {
            cx.reveal(view::MAIN, view::LIST, row);
        }
    }

    /// Selects another row and brings it into sight.
    fn go_to(&mut self, row: usize, cx: &mut Cx<Msg>) {
        self.model.select(row);
        cx.reveal(view::MAIN, view::LIST, row);
    }

    fn choose_filter(&mut self, only_installed: bool, cx: &mut Cx<Msg>) {
        self.choices.only_installed = only_installed;
        self.model.show_only_installed(only_installed);
        cx.preferences_changed();
    }

    /// The arrow keys lead through the list while the search field has the keyboard.
    fn walk(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) {
        const PAGE: usize = 8;
        let Some(last) = self.model.count().checked_sub(1) else {
            return;
        };
        let at = self.model.selected();
        self.go_to(
            match (at, press.key) {
                // None is selected at first, and then every key begins with the first one.
                (None, _) => 0,
                (Some(at), Key::Up) => at.saturating_sub(1),
                (Some(at), Key::PageUp) => at.saturating_sub(PAGE),
                (Some(at), Key::PageDown) => (at + PAGE).min(last),
                (Some(at), _) => (at + 1).min(last),
            },
            cx,
        );
    }

    /// A key that no control wanted. Whoever types is looking for something.
    fn key(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) {
        if press.key == Key::Char('f') && press.mods == Mods::ALT {
            cx.focus(view::MAIN, view::SEARCH);
        } else if let Some(text) = press.text.as_ref().filter(|text| !text.trim().is_empty())
            && !press.mods.is_command()
        {
            let query = format!("{}{text}", self.model.query());
            self.model.find(&query);
            cx.focus(view::MAIN, view::SEARCH);
        }
    }

    /// What the button with the ring around it does.
    fn default_action(&mut self) {
        let Some(detail) = self.model.detail() else {
            return;
        };
        let is_default =
            |button: Option<crate::model::Button>| button.is_some_and(|b| b.default && b.enabled);
        if is_default(detail.open) {
            self.model.open();
        } else if is_default(detail.install) {
            self.model.install();
        } else {
            self.model.activate();
        }
    }
}

impl App for Software {
    type Msg = Msg;
    const PREFERENCES: &'static str = "software";

    fn preferences(&self) -> serde_json::Value {
        let mut value = serde_json::json!({"only-installed": self.choices.only_installed});
        let sources = &self.choices.sources;
        if !sources.extrepo {
            value["extrepo"] = false.into();
        }
        if !sources.extra.is_empty() {
            value["extra"] = serde_json::json!(sources.extra);
        }
        value
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let choices: Choices = cx.preferences_as();
        // An answer to an earlier click mustn't hide an app just opened by a link.
        if self.choices.only_installed != choices.only_installed {
            self.model.show_only_installed(choices.only_installed);
        }
        if self.choices.sources != choices.sources {
            self.debian_words = None;
            self.model.read_shelf_again();
        }
        self.choices = choices;
        self.carry_out(cx);
    }

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self)
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        view::view(self, window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if let Some(settings) = &mut self.settings
            && let Some(done) = settings.event(&event, cx)
        {
            match done {
                Done::Editing => {}
                Done::Cancel => self.settings = None,
                Done::Save => {
                    if let Some(settings) = self.settings.take()
                        && self.choices.sources != settings.sources
                    {
                        self.choices.sources = settings.sources;
                        cx.preferences_changed();
                        self.debian_words = None;
                        self.model.read_shelf_again();
                        self.carry_out(cx);
                    }
                }
            }
            return;
        }
        let model = &mut self.model;
        match (event.id.as_str(), &event.what) {
            ("", What::Close) if event.window == view::MAIN => return cx.quit(),
            ("", What::Active(true)) if event.window == view::MAIN && self.reveal => {
                self.reveal = false;
                self.reveal_selected(cx);
            }
            ("", What::Close | What::Cancel) if event.window == view::QUESTION => model.dismiss(),
            ("", What::Key(press)) if event.window == view::MAIN => {
                let press = press.clone();
                self.key(&press, cx);
            }
            (view::SEARCH, What::Change(Value::Text(text))) => model.find(text),
            (view::SEARCH, What::Submit) => self.default_action(),
            (_, What::Cancel) => model.find(""),
            (view::LIST, What::Select(selection)) => {
                if let Some(row) = selection.lead {
                    model.select(row);
                }
            }
            (view::LIST, What::Open(row)) => {
                model.select(*row);
                self.default_action();
            }
            ("software.close", What::Activate) => return cx.quit(),
            ("software.settings", What::Activate) => {
                self.settings = Some(Settings::new(self.choices.sources.clone()));
            }
            (view::TABS, What::Change(Value::Choice(at))) => self.choose_filter(*at == 1, cx),
            ("software.show.everything", What::Activate) => self.choose_filter(false, cx),
            ("software.show.installed", What::Activate) => self.choose_filter(true, cx),
            ("software.about", What::Activate) => model.open_about(),
            ("software.read-again", What::Activate) => model.read_shelf_again(),
            ("software.try-again", What::Activate) => model.try_service_again(),
            ("software.install", What::Activate) => model.install(),
            ("software.remove", What::Activate) => model.remove(),
            ("software.open", What::Activate) => model.open(),
            ("software.build" | "software.retry", What::Activate) => model.build(),
            ("software.undo", What::Activate) => model.undo(),
            ("software.activate", What::Activate) => model.activate(),
            ("install.cancel" | "alert.cancel", What::Activate) => model.dismiss(),
            ("install.confirm" | "alert.remove" | "alert.keep-this-version", What::Activate) => {
                model.confirm()
            }
            (view::KEYS, What::Key(press)) => {
                let press = press.clone();
                self.walk(&press, cx);
            }
            _ => {}
        }
        self.carry_out(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Connected(services) => self.outside.connected(*services),
            Msg::Told(told) => self.model.told(told),
            Msg::ReadDebian(serial) => {
                if serial == self.debian_request {
                    self.model.read_debian();
                }
            }
            Msg::Shelf(serial, shelf) => {
                if serial != self.shelf_read {
                    return;
                }
                if let Ok(shelf) = &shelf {
                    self.shelf = Some(shelf.clone());
                }
                self.model.shelf(shelf);
                self.reveal = true;
                self.reveal_selected(cx);
            }
            Msg::Found {
                shelf,
                words,
                places,
            } => {
                // A place is an index into one particular catalog. It can name another
                // app after a refresh or after the owner disables a repository.
                if !self
                    .shelf
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &shelf))
                {
                    return;
                }
                self.model.found(&words, places);
                self.reveal_selected(cx);
            }
            Msg::PicturesWanted => return self.pictures.load(cx),
            Msg::Pictures(pictures) => return self.pictures.loaded(pictures),
        }
        self.carry_out(cx);
    }

    /// Somebody wants to see an app while the window is open already.
    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Msg>) {
        if let Some(app) = files.first() {
            self.model.show(app);
            self.reveal_selected(cx);
            self.carry_out(cx);
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let name = name.strip_prefix("software.app.").unwrap_or(name);
        (list == view::LIST).then(|| self.model.row_of(name))?
    }

    fn save(&self) -> serde_json::Value {
        self.model.save()
    }
}
