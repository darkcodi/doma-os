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
    /// Its license limits what you may do with it.
    pub unfree: bool,
    /// It has a window of its own. `None` if nobody knows.
    pub has_window: Option<bool>,
    pub picture: Option<PathBuf>,
}

impl App {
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
    /// The apps to show before anyone has typed anything.
    fn well_known(&self) -> Vec<u32>;
    /// What fits these words, the best first and well-known apps before others that fit as well.
    fn search(&self, words: &str) -> Vec<u32>;
}
