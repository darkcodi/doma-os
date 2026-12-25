//! Every app there is, in one file that opens in no time.
//!
//! The file is mapped and not read, so opening it costs the same whatever its size, and its pages belong to the
//! kernel's cache and not to the program. An app is a place in the file: the best known one has place 0. Its texts are
//! read when someone asks for them.

mod format;
#[cfg(feature = "make")]
pub mod make;
mod search;

pub use format::Renown;
use format::{Bytes, Flags, Layout};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The catalog's name in the folder of a Doma build that programs read, `share/doma`, and in the owner's cache.
pub const FILE: &str = "catalog.bin";
/// The folder with pictures of apps, beside the catalog of a Doma build.
pub const PICTURES: &str = "app-pictures";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The list of apps can't be opened: {}: {error}", .path.display())]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    /// Made by another version of Doma, or damaged.
    #[error("The list of apps can't be read: {} {why}", .path.display())]
    Odd { path: PathBuf, why: &'static str },
}

/// One app. Everything but the name can be missing: nixpkgs says more about some packages than about others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// The name in nixpkgs, such as `blender` or `kdePackages.kate`. This is what goes into the profile.
    pub name: String,
    /// What people call it.
    pub title: String,
    /// A few words, such as "Vector drawing". Empty if nobody has said anything.
    pub summary: String,
    /// A sentence or two.
    pub about: Option<String>,
    pub version: Option<String>,
    pub maker: Option<String>,
    /// An address that starts with `https://` or `http://`.
    pub homepage: Option<String>,
    /// The name of its icon: one of Doma's own look for the best-known apps, or else the one that the app installs.
    pub icon: Option<String>,
    /// A picture on the disk, 64 pixels wide. For apps that aren't installed.
    pub picture: Option<PathBuf>,
    /// The program that starts it, if that isn't called like the package.
    pub program: Option<String>,
    /// Its license limits what you may do with it.
    pub unfree: bool,
    /// nixpkgs says that it doesn't build. It is in no search result.
    pub broken: bool,
    /// nixpkgs knows about security holes that nobody has fixed.
    pub insecure: bool,
    /// It has a window of its own. `None` if nobody knows.
    pub has_window: Option<bool>,
    pub renown: Renown,
}

/// The app catalog. Cheap to open, so there is no need to share one between programs or threads.
pub struct Catalog {
    bytes: Bytes,
    layout: Layout,
    /// Where the pictures are, if there are any.
    pictures: Option<PathBuf>,
}

impl Catalog {
    /// Opens one file. Reads only its first page.
    pub fn open(path: &Path) -> Result<Catalog, Error> {
        let bytes = Bytes::map(path).map_err(|error| Error::Io {
            path: path.to_owned(),
            error,
        })?;
        Catalog::over(bytes, path)
    }

    /// Reads a catalog that is in memory.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Catalog, Error> {
        Catalog::over(Bytes::Held(bytes), Path::new("in memory"))
    }

    fn over(bytes: Bytes, path: &Path) -> Result<Catalog, Error> {
        let layout = Layout::of(&bytes).map_err(|why| Error::Odd {
            path: path.to_owned(),
            why,
        })?;
        let pictures = path.parent().map(|folder| folder.join(PICTURES));
        Ok(Catalog {
            bytes,
            layout,
            pictures: pictures.filter(|folder| folder.is_dir()),
        })
    }

    /// Opens the newest catalog on this computer.
    ///
    /// `shipped` is the folder `share/doma` of the running Doma build, and `cache` is Doma's folder in the owner's cache,
    /// `~/.cache/doma`. The cache has one after an update: the build's own can't know about later versions. A file that
    /// can't be read is passed over as long as there is another one.
    pub fn newest(shipped: &Path, cache: &Path) -> Result<Catalog, Error> {
        let first = Catalog::open(&shipped.join(FILE)).map(|mut catalog| {
            catalog.pictures = Some(shipped.join(PICTURES)).filter(|folder| folder.is_dir());
            catalog
        });
        let second = Catalog::open(&cache.join(FILE)).map(|mut catalog| {
            catalog.pictures = Some(shipped.join(PICTURES)).filter(|folder| folder.is_dir());
            catalog
        });
        match (first, second) {
            (Ok(first), Ok(second)) if second.time() > first.time() => Ok(second),
            (Ok(first), _) => Ok(first),
            (Err(error), Ok(second)) => {
                tracing::warn!(%error, "using the catalog in the cache");
                Ok(second)
            }
            (Err(error), Err(_)) => Err(error),
        }
    }

    /// How many apps there are.
    pub fn count(&self) -> u32 {
        self.layout.count
    }

    /// The commit of nixpkgs that the versions are from.
    pub fn revision(&self) -> &str {
        self.layout.revision(&self.bytes)
    }

    /// When that commit was made, in seconds since 1970.
    pub fn time(&self) -> i64 {
        self.layout.time
    }

    /// The best-known apps, the first one first. To be shown before anyone has typed anything.
    pub fn well_known(&self) -> Range<u32> {
        0..self.layout.end_of(Renown::WellKnown)
    }

    /// The app at a place below [`Catalog::count`].
    pub fn app(&self, place: u32) -> Option<App> {
        let record = self.layout.record(&self.bytes, place)?;
        let [name, title, _, summary] = record.found;
        let [version, homepage, maker, icon, picture, program, about] = record.more.map(some);
        let flags = record.flags;
        Some(App {
            name: name.into(),
            title: match title {
                "" => doma_profile::app_title(name),
                title => title.into(),
            },
            summary: summary.into(),
            about,
            version,
            maker,
            homepage,
            icon,
            picture: picture.and_then(|file| Some(self.pictures.as_ref()?.join(file))),
            program,
            unfree: flags.has(Flags::UNFREE),
            broken: flags.has(Flags::BROKEN),
            insecure: flags.has(Flags::INSECURE),
            has_window: match (flags.has(Flags::WINDOW), flags.has(Flags::NO_WINDOW)) {
                (true, _) => Some(true),
                (_, true) => Some(false),
                _ => None,
            },
            renown: self.layout.renown(place),
        })
    }

    /// Where the app with this name in nixpkgs is.
    pub fn place(&self, name: &str) -> Option<u32> {
        self.layout.place(&self.bytes, name)
    }

    /// The app with this name in nixpkgs.
    pub fn find(&self, name: &str) -> Option<App> {
        self.app(self.place(name)?)
    }

    /// The version of an app, without reading anything else about it.
    pub fn version(&self, name: &str) -> Option<&str> {
        let record = self.layout.record(&self.bytes, self.place(name)?)?;
        Some(record.more[0]).filter(|version| !version.is_empty())
    }

    /// What people call an app, for a plain sentence such as "Blender installed". Never fails: an app that the catalog
    /// doesn't have gets the best title its name allows. Fits `doma_profile::differences_with`.
    pub fn title(&self, name: &str) -> String {
        let record = self
            .place(name)
            .and_then(|place| self.layout.record(&self.bytes, place));
        match record {
            Some(record) if !record.found[1].is_empty() => record.found[1].into(),
            _ => doma_profile::app_title(name),
        }
    }

    /// The name that someone probably meant, for "there is no package "blendr". Did you mean "blender"?"
    pub fn meant(&self, name: &str) -> Option<String> {
        let folded = name.to_ascii_lowercase();
        let near = |place: u32| {
            let candidate = self.layout.record(&self.bytes, place)?.found[0];
            let length = candidate.len().abs_diff(name.len());
            if length > 2 || name.len() < 3 {
                return None;
            }
            let distance = strsim::osa_distance(&folded, &candidate.to_ascii_lowercase());
            (distance <= if name.len() < 6 { 1 } else { 2 }).then_some((distance, place))
        };
        // Among the libraries of a hundred languages, something is always near.
        let programs = 0..self.layout.end_of(Renown::Library);
        let (_, place) = programs.filter_map(near).min()?;
        Some(self.layout.record(&self.bytes, place)?.found[0].into())
    }
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("revision", &self.revision())
            .field("count", &self.count())
            .finish_non_exhaustive()
    }
}
