//! The apps there are to install, as Software sees them.

use doma_updates::Catalog;
use doma_updates::catalog::Renown;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

/// One app. Everything but the name can be missing: nixpkgs says more about some packages than about others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// The name in nixpkgs, such as `blender` or `kdePackages.kate`. This is what goes into the profile. For others it is
    /// the ID of their desktop file: `flathub.org.gimp.GIMP` or `download.converter.1f2e3d4c5b6a79880123456789abcdef`.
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
    /// Where it is from, if that isn't nixpkgs.
    pub fn source(name: &str) -> Option<&'static str> {
        match name {
            name if name.starts_with(FLATHUB) => Some("Flathub"),
            name if name.starts_with(DOWNLOAD) => Some("A file"),
            _ => None,
        }
    }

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
    /// The list of Flathub isn't there, or is an old one.
    fn wants_flathub(&self) -> bool {
        false
    }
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

/// The apps of nixpkgs, and behind them those of Flathub that nixpkgs doesn't have.
pub struct Both {
    nixpkgs: Catalog,
    /// `None` until somebody has searched for the first time.
    flathub: Option<Catalog>,
    /// How the apps of nixpkgs are called, for finding the same ones. Made for the first search.
    known: OnceLock<HashSet<String>>,
}

/// Before the names of apps from Flathub, here and in the IDs of their desktop files.
pub const FLATHUB: &str = "flathub.";
/// The same for apps that came as a file.
pub const DOWNLOAD: &str = "download.";
/// How long the list of Flathub is good for, in seconds.
const FRESH: i64 = 24 * 60 * 60;

/// `freecad` for `Free CAD`.
fn squeezed(title: &str) -> String {
    let letters = title.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

impl Both {
    pub fn new(nixpkgs: Catalog, flathub: Option<Catalog>) -> Both {
        Both {
            nixpkgs,
            flathub,
            known: OnceLock::new(),
        }
    }

    fn known(&self) -> &HashSet<String> {
        self.known.get_or_init(|| {
            let apps = (0..self.nixpkgs.count()).map_while(|place| {
                let app = self.nixpkgs.app(place)?;
                (app.renown <= Renown::App).then_some(app)
            });
            // The icon of an app usually has the name that Flathub gives it, too.
            apps.flat_map(|app| {
                [
                    squeezed(&app.title),
                    app.icon.unwrap_or_default().to_lowercase(),
                ]
            })
            .collect()
        })
    }

    fn is_in_nixpkgs(&self, app: &doma_updates::App) -> bool {
        let title = squeezed(&app.title);
        let same = |name: &str| {
            let place = self.nixpkgs.place(name);
            let app = place.and_then(|place| self.nixpkgs.app(place));
            app.is_some_and(|app| app.renown <= Renown::Program && !app.broken)
        };
        self.known().contains(&app.name.to_lowercase())
            || self.known().contains(&title)
            || same(&title)
            || same(&app.title.to_lowercase().replace(' ', "-"))
    }
}

impl Shelf for Both {
    fn count(&self) -> usize {
        let flathub = self.flathub.as_ref().map_or(0, Catalog::count);
        (self.nixpkgs.count() + flathub) as usize
    }

    fn app(&self, place: u32) -> App {
        let Some(behind) = place.checked_sub(self.nixpkgs.count()) else {
            return Shelf::app(&self.nixpkgs, place);
        };
        let app = self
            .flathub
            .as_ref()
            .and_then(|flathub| flathub.app(behind));
        app.map(|app| App {
            name: format!("{FLATHUB}{}", app.name),
            ..App::from(app)
        })
        .unwrap_or_default()
    }

    fn place(&self, name: &str) -> Option<u32> {
        match name.strip_prefix(FLATHUB) {
            Some(id) => Some(self.nixpkgs.count() + self.flathub.as_ref()?.place(id)?),
            None => self.nixpkgs.place(name),
        }
    }

    fn well_known(&self) -> Vec<u32> {
        Shelf::well_known(&self.nixpkgs)
    }

    fn search(&self, words: &str) -> Vec<u32> {
        let mut found = self.nixpkgs.search(words);
        let Some(flathub) = &self.flathub else {
            return found;
        };
        let more = flathub.search(words).into_iter();
        let more = more.filter(|place| {
            flathub
                .app(*place)
                .is_some_and(|app| !self.is_in_nixpkgs(&app))
        });
        let more = more.map(|place| self.nixpkgs.count() + place);
        // Parts of other programs come last. Nobody who looks for an app means them.
        let is_app = |place: &u32| {
            self.nixpkgs
                .app(*place)
                .is_some_and(|app| app.renown < Renown::Part)
        };
        let parts: Vec<u32> = found.extract_if(.., |place| !is_app(place)).collect();
        found.extend(more);
        found.extend(parts);
        found
    }

    fn wants_flathub(&self) -> bool {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs() as i64);
        self.flathub
            .as_ref()
            .is_none_or(|flathub| now - flathub.time() > FRESH)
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

#[cfg(test)]
mod tests {
    use super::*;
    use doma_updates::catalog::make::{self, Listing, Listings, Maker, Package};

    fn nixpkgs() -> Catalog {
        let mut listings = Listings::new();
        for (name, title, icon) in [
            ("gimp3", "GIMP", "org.gimp.GIMP"),
            ("krita", "Krita", "krita"),
        ] {
            let listing = Listing {
                title: title.into(),
                summary: "Paint pictures".into(),
                icon: icon.into(),
                has_window: true,
                ..Listing::default()
            };
            listings.insert(name.into(), listing);
        }
        let mut maker = Maker::new(listings).unwrap();
        for (name, program) in [
            ("gimp3", "gimp"),
            ("krita", "krita"),
            ("color-picker", "picker"),
            ("libs.paint", ""),
        ] {
            maker.add(Package {
                name: name.into(),
                summary: "Something to paint with".into(),
                program: program.into(),
                ..Package::default()
            });
        }
        Catalog::from_bytes(maker.finish("", 1).unwrap().file).unwrap()
    }

    fn flathub(time: i64) -> Catalog {
        let app = |id: &str, title: &str| {
            format!(
                "<component type=\"desktop-application\"><name>{title}</name><summary>Paint a lot</summary>\
                 <bundle type=\"flatpak\">app/{id}/x86_64/stable</bundle></component>"
            )
        };
        let data = [
            app("org.gimp.GIMP", "GNU Image Program"),
            app("org.kde.krita", "Krita"),
            app("com.example.Picker", "Color Picker"),
            app("org.example.Paint", "Painter"),
        ];
        let data = format!("<components>{}</components>", data.concat());
        Catalog::from_bytes(make::flathub(data.as_bytes(), time).unwrap()).unwrap()
    }

    #[test]
    fn flathub_comes_after_nixpkgs_and_only_with_what_that_lacks() {
        let both = Both::new(nixpkgs(), Some(flathub(1)));
        let found: Vec<String> = both
            .search("paint")
            .iter()
            .map(|place| both.app(*place).name)
            .collect();
        let at = |name: &str| found.iter().position(|found| found == name);
        assert_eq!(at("flathub.org.example.Paint"), Some(3), "{found:?}");
        // Parts of other programs are behind everything that somebody could mean.
        assert_eq!(found.last().map(String::as_str), Some("libs.paint"));
        assert_eq!(found.len(), 5, "{found:?}");
        let place = both.place("flathub.org.example.Paint").unwrap();
        assert_eq!(
            (&*both.app(place).title, both.app(place).icon()),
            ("Painter", "flathub.org.example.Paint")
        );
        assert_eq!(both.count(), 8);
        // Those that both have are still found by their names, because a profile can have them.
        assert!(both.place("flathub.org.gimp.GIMP").is_some());
        assert_eq!(both.place("flathub.org.none"), None);
    }

    #[test]
    fn the_list_of_flathub_is_wanted_once_a_day() {
        assert!(Both::new(nixpkgs(), None).wants_flathub());
        assert!(Both::new(nixpkgs(), Some(flathub(1))).wants_flathub());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(!Both::new(nixpkgs(), Some(flathub(now.as_secs() as i64))).wants_flathub());
    }
}
