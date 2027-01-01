//! The apps there are to install, as Software sees them.

use doma_updates::Catalog;
use doma_updates::catalog::Renown;
use std::collections::{HashMap, HashSet};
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
    /// Which publisher or distribution supplies this version of a Debian package.
    pub repository: Option<String>,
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
            name if name.starts_with(DEBIAN) => Some("Debian package"),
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
            repository: None,
            icon: app.icon,
            icon_file: app.picture,
            unfree: app.unfree,
            insecure: app.insecure,
            has_window: app.has_window,
        }
    }
}

/// Apps of nixpkgs first, then those of Flathub that nixpkgs doesn't have,
/// then Debian packages. Each publisher of a package is a distinct source.
pub struct Catalogs {
    nixpkgs: Catalog,
    /// `None` until somebody has searched for the first time.
    flathub: Option<Catalog>,
    /// A search can run on each keystroke. Keep its text in lowercase beside each entry.
    debian: Vec<(doma_debian::App, String)>,
    by_id: HashMap<String, u32>,
    /// How the apps of nixpkgs are called, for finding the same ones. Made for the first search.
    known: OnceLock<HashSet<String>>,
}

/// Before the names of apps from Flathub, here and in the IDs of their desktop files.
pub const FLATHUB: &str = "flathub.";
/// The same for apps that came as a file.
pub const DOWNLOAD: &str = "download.";
/// Stable across versions, unlike IDs of files opened by hand.
pub const DEBIAN: &str = "download.debian.";
/// How long the list of Flathub is good for, in seconds.
const FRESH: i64 = 24 * 60 * 60;

/// `freecad` for `Free CAD`.
fn squeezed(title: &str) -> String {
    let letters = title.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

impl Catalogs {
    pub fn new(nixpkgs: Catalog, flathub: Option<Catalog>) -> Catalogs {
        Catalogs {
            nixpkgs,
            flathub,
            debian: Vec::new(),
            by_id: HashMap::new(),
            known: OnceLock::new(),
        }
    }

    fn debian_start(&self) -> u32 {
        self.nixpkgs.count() + self.flathub.as_ref().map_or(0, Catalog::count)
    }

    pub fn with_debian(mut self, apps: Vec<doma_debian::App>) -> Self {
        let start = self.debian_start();
        for app in apps {
            if self.by_id.contains_key(&app.id) {
                continue;
            }
            let words = format!(
                "{} {} {} {}",
                app.package, app.title, app.source, app.summary
            )
            .to_lowercase();
            self.by_id
                .insert(app.id.clone(), start + self.debian.len() as u32);
            self.debian.push((app, words));
        }
        self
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

impl Shelf for Catalogs {
    fn count(&self) -> usize {
        self.debian_start() as usize + self.debian.len()
    }

    fn app(&self, place: u32) -> App {
        if let Some(index) = place.checked_sub(self.debian_start()) {
            let Some((app, _)) = self.debian.get(index as usize) else {
                return App::default();
            };
            return App {
                name: app.id.clone(),
                title: app.title.clone(),
                summary: app.summary.clone(),
                version: Some(app.version.clone()),
                size: Some(app.size),
                repository: Some(app.source.clone()),
                website: (!app.website.is_empty()).then(|| app.website.clone()),
                unfree: app.unfree,
                has_window: Some(true),
                ..App::default()
            };
        }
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
        if name.starts_with(DEBIAN) {
            return self.by_id.get(name).copied();
        }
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
        // Parts of other programs come last. Nobody who looks for an app means them.
        let is_app = |place: &u32| {
            self.nixpkgs
                .app(*place)
                .is_some_and(|app| app.renown < Renown::Part)
        };
        let parts: Vec<u32> = found.extract_if(.., |place| !is_app(place)).collect();
        if let Some(flathub) = &self.flathub {
            let more = flathub.search(words).into_iter().filter(|place| {
                flathub
                    .app(*place)
                    .is_some_and(|app| !self.is_in_nixpkgs(&app))
            });
            found.extend(more.map(|place| self.nixpkgs.count() + place));
        }
        let words = words.to_lowercase();
        let terms: Vec<_> = words.split_whitespace().collect();
        let mut debian: Vec<_> = self
            .debian
            .iter()
            .enumerate()
            .filter(|(_, (_, text))| terms.iter().all(|term| text.contains(term)))
            .collect();
        debian.sort_by_key(|(_, (app, _))| {
            let title = app.title.to_lowercase();
            (
                title != words && app.package != words,
                !title.starts_with(&words),
                title,
            )
        });
        let start = self.debian_start();
        found.extend(debian.into_iter().map(|(at, _)| start + at as u32));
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
    fn debian_is_searchable_by_package_publisher_and_title_with_or_without_flathub() {
        let app = doma_debian::App {
            id: "download.debian.0123456789abcdef0123456789abcdef".into(),
            package: "sketch-studio".into(),
            title: "Sketch Studio".into(),
            summary: "Paint".into(),
            source: "example.org".into(),
            ..Default::default()
        };
        for flat in [None, Some(flathub(1))] {
            let catalogs =
                Catalogs::new(nixpkgs(), flat).with_debian(vec![app.clone(), app.clone()]);
            let at = catalogs.place(&app.id).unwrap();
            assert_eq!(catalogs.count(), at as usize + 1);
            assert_eq!(catalogs.app(at).repository.as_deref(), Some("example.org"));
            assert!(!catalogs.well_known().contains(&at));
            for query in ["sketch studio", "sketch-studio", "example.org"] {
                assert_eq!(catalogs.search(query), [at]);
            }
            let found = catalogs.search("paint");
            assert_eq!(found[found.len() - 2], at);
        }
    }

    #[test]
    fn flathub_comes_after_nixpkgs_and_only_with_what_that_lacks() {
        let both = Catalogs::new(nixpkgs(), Some(flathub(1)));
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
        assert!(Catalogs::new(nixpkgs(), None).wants_flathub());
        assert!(Catalogs::new(nixpkgs(), Some(flathub(1))).wants_flathub());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(!Catalogs::new(nixpkgs(), Some(flathub(now.as_secs() as i64))).wants_flathub());
    }
}
