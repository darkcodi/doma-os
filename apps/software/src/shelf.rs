//! The apps there are to install, as Software sees them.

use std::path::PathBuf;

/// One app. Everything but the name can be missing: nixpkgs says more about some packages than about others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// The name in nixpkgs, such as `blender` or `kdePackages.kate`. This is what goes into the profile.
    pub name: String,
    /// What people call it.
    pub title: String,
    /// A few words, such as "Vector drawing".
    pub summary: String,
    /// A sentence or two.
    pub about: Option<String>,
    pub version: Option<String>,
    /// Bytes to download, with everything it needs.
    pub size: Option<u64>,
    pub maker: Option<String>,
    pub website: Option<String>,
    /// The name of its icon, if it isn't called like the app.
    pub icon: Option<String>,
    /// Its icon as a file.
    pub icon_file: Option<PathBuf>,
    /// Its license limits what you may do with it.
    pub unfree: bool,
    /// It has security holes that everybody knows and nobody has fixed.
    pub insecure: bool,
    /// It has a window of its own. `None` if nobody knows.
    pub has_window: Option<bool>,
}

impl App {
    /// The name of its icon.
    pub fn icon(&self) -> &str {
        self.icon.as_deref().unwrap_or(&self.name)
    }

    /// An app that the profile names and the catalog doesn't have.
    pub fn unknown(name: &str) -> App {
        App {
            name: name.into(),
            title: doma_profile::app_title(name),
            ..App::default()
        }
    }
}

/// The catalog. Reading one app has to be quick, because it happens while drawing. Searching runs beside the interface.
pub trait Shelf: Send + Sync {
    /// How many apps there are.
    fn count(&self) -> usize;
    /// The app at a place, below [`Shelf::count`].
    fn app(&self, place: u32) -> App;
    /// Where the app with this name in nixpkgs is.
    fn place(&self, name: &str) -> Option<u32>;
    /// The apps to show before anyone has typed anything, by title. None of them goes first: Doma suggests no app.
    fn well_known(&self) -> Vec<u32>;
    /// What fits these words, the best first and well-known apps before others that fit as well.
    fn search(&self, words: &str) -> Vec<u32>;
}

impl From<doma_updates::App> for App {
    fn from(app: doma_updates::App) -> App {
        App {
            name: app.name,
            title: app.title,
            summary: app.summary,
            about: app.about,
            version: app.version,
            // nixpkgs doesn't say.
            size: None,
            maker: app.maker,
            website: app.homepage,
            icon: app.icon,
            icon_file: app.picture,
            unfree: app.unfree,
            insecure: app.insecure,
            has_window: app.has_window,
        }
    }
}

impl Shelf for doma_updates::Catalog {
    fn count(&self) -> usize {
        doma_updates::Catalog::count(self) as usize
    }

    fn app(&self, place: u32) -> App {
        doma_updates::Catalog::app(self, place)
            .map(App::from)
            .unwrap_or_default()
    }

    fn place(&self, name: &str) -> Option<u32> {
        doma_updates::Catalog::place(self, name)
    }

    fn well_known(&self) -> Vec<u32> {
        let mut places: Vec<u32> = doma_updates::Catalog::well_known(self).collect();
        places.sort_by_cached_key(|place| Shelf::app(self, *place).title.to_lowercase());
        places
    }

    fn search(&self, words: &str) -> Vec<u32> {
        doma_updates::Catalog::search(self, words)
    }
}
