use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Look, LookError, Picture, Watch};

pub(crate) const LOOK: &str = include_str!("../assets/look.toml");

/// What is compiled in: `(name, content)`, sorted by name. The names are paths without `.svg`.
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

/// Where the look comes from: a folder with `look.toml`, `icons`, `glyphs`, `wallpapers` and `fonts`, or the program
/// itself.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LookPlace {
    folder: Option<PathBuf>,
}

/// A font file, on the disk or in the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontFile {
    /// Can be mapped into memory, so that programs share it.
    Path(PathBuf),
    Bytes(&'static [u8]),
}

impl LookPlace {
    /// The folder in `DOMA_LOOK`, else `../share/doma/look` beside the program, else this crate's own folder in
    /// development builds. If there is none of them, what is compiled in.
    pub fn find() -> LookPlace {
        let beside = env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.parent()?.join("share/doma/look")));
        let source =
            cfg!(debug_assertions).then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"));
        let named = env::var_os("DOMA_LOOK")
            .filter(|f| !f.is_empty())
            .map(PathBuf::from);
        // A folder somebody named counts even if it is broken, so that the mistake shows.
        let folder = named.or_else(|| {
            [beside, source]
                .into_iter()
                .flatten()
                .find(|f| f.join("look.toml").is_file())
        });
        LookPlace { folder }
    }

    pub fn folder(folder: impl Into<PathBuf>) -> LookPlace {
        LookPlace {
            folder: Some(folder.into()),
        }
    }

    /// Only what is compiled in, whatever is on the disk.
    pub const fn built_in() -> LookPlace {
        LookPlace { folder: None }
    }

    pub fn path(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn read(&self) -> Result<Look, LookError> {
        let Some(folder) = &self.folder else {
            return Ok(Look::built_in().clone());
        };
        let file = folder.join("look.toml");
        let text = fs::read_to_string(&file)
            .map_err(|e| LookError::one(format!("{} can't be read: {e}", file.display())))?;
        Look::parse(&text, &file.display().to_string())
    }

    /// Always a look to work with. If the file is broken, it is the one that is compiled in, together with what is
    /// wrong.
    pub fn load(&self) -> (Arc<Look>, Option<LookError>) {
        match self.read() {
            Ok(look) => (Arc::new(look), None),
            Err(problem) => (Arc::new(Look::built_in().clone()), Some(problem)),
        }
    }

    /// Tells when a file of the look changes. `None` in builds for everyday use, and for the look that is compiled in.
    pub fn watch(&self) -> io::Result<Option<Watch>> {
        match &self.folder {
            Some(folder) if cfg!(debug_assertions) => Watch::new(folder).map(Some),
            _ => Ok(None),
        }
    }

    /// The fonts to load, and no others. Pictures then look the same on every computer.
    pub fn fonts(&self, look: &Look) -> Vec<FontFile> {
        let files = look
            .font
            .files
            .iter()
            .chain(look.font.fallback.values().flat_map(|f| &f.files));
        files
            .filter_map(|name| {
                let path = self
                    .folder
                    .as_ref()
                    .map(|f| f.join("fonts").join(name))
                    .filter(|p| p.is_file());
                path.map(FontFile::Path).or_else(|| {
                    let known = embedded::FONTS.iter().find(|(n, _)| n == name);
                    known.map(|(_, bytes)| FontFile::Bytes(bytes))
                })
            })
            .collect()
    }

    /// One of [`WALLPAPERS`], drawn to fill this size in physical pixels. It takes a while for a large display, so
    /// don't let a window wait for it.
    pub fn wallpaper(&self, name: &str, width: u32, height: u32) -> Option<Picture> {
        crate::draw::fill(&self.svg(&format!("wallpapers/{name}"))?, width, height)
    }

    /// The text of a drawing, such as `icons/home`.
    pub(crate) fn svg(&self, name: &str) -> Option<std::borrow::Cow<'static, str>> {
        let from_folder =
            || fs::read_to_string(self.folder.as_ref()?.join(format!("{name}.svg"))).ok();
        from_folder().map(Into::into).or_else(|| {
            let place = embedded::DRAWINGS
                .binary_search_by_key(&name, |(n, _)| n)
                .ok()?;
            Some(embedded::DRAWINGS[place].1.into())
        })
    }
}

/// The wallpapers that come with Doma.
pub const WALLPAPERS: &[&str] = &["default", "harbor", "meadow", "dunes"];

fn names_in(folder: &'static str) -> impl Iterator<Item = &'static str> {
    let names = embedded::DRAWINGS
        .iter()
        .filter_map(move |(name, _)| name.strip_prefix(folder)?.strip_prefix('/'));
    names.filter(|name| !name.contains('/'))
}

/// The names of all icons that come with Doma, without the other names for them in `[icon.same]`.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    names_in("icons")
}

/// The names of all glyphs.
pub fn glyph_names() -> impl Iterator<Item = &'static str> {
    names_in("glyphs")
}
