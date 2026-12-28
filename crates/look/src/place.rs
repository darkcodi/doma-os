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
    /// The folder belongs to the build of this program, so the drawings in it are the ones that are compiled in.
    is_own: bool,
}

/// A font file, on the disk or in the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontFile {
    /// Can be mapped into memory, so that programs share it.
    Path(PathBuf),
    Bytes(&'static [u8]),
}

impl LookPlace {
    /// The folder in `DOMA_LOOK`, else `share/doma/look` in the build of the program, else this crate's own folder in
    /// development builds. If there is none of them, what is compiled in.
    pub fn find() -> LookPlace {
        let beside = doma_beside::build().map(|build| build.join("share/doma/look"));
        let source =
            cfg!(debug_assertions).then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"));
        let named = env::var_os("DOMA_LOOK")
            .filter(|f| !f.is_empty())
            .map(PathBuf::from);
        let is_there = |folder: &PathBuf| folder.join("look.toml").is_file();
        let beside = beside.filter(is_there);
        // While somebody works on the look, the files count.
        let is_own = named.is_none() && beside.is_some() && !cfg!(debug_assertions);
        // A folder somebody named counts even if it is broken, so that the mistake shows.
        let folder = named.or(beside).or_else(|| source.filter(is_there));
        LookPlace { folder, is_own }
    }

    pub fn folder(folder: impl Into<PathBuf>) -> LookPlace {
        LookPlace {
            folder: Some(folder.into()),
            is_own: false,
        }
    }

    /// Only what is compiled in, whatever is on the disk.
    pub const fn built_in() -> LookPlace {
        LookPlace {
            folder: None,
            is_own: false,
        }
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

    /// The text of a drawing, such as `icons/home`. From the program itself if it is the same there: a click on Start needs dozens,
    /// and a drive that has much to do takes its time for each.
    pub(crate) fn svg(&self, name: &str) -> Option<std::borrow::Cow<'static, str>> {
        let compiled_in = || {
            let place = embedded::DRAWINGS
                .binary_search_by_key(&name, |(n, _)| n)
                .ok()?;
            Some(embedded::DRAWINGS[place].1.into())
        };
        let from_folder = || {
            let text = fs::read_to_string(self.folder.as_ref()?.join(format!("{name}.svg")));
            Some(text.ok()?.into())
        };
        match self.is_own {
            true => compiled_in().or_else(from_folder),
            false => from_folder().or_else(compiled_in),
        }
    }
}

/// The wallpapers that come with Doma, in the order to show them. The first one is there until somebody chooses. The last one
/// is nothing but the color of the desk, so a desktop that shows it needs no picture.
pub const WALLPAPERS: &[&str] = &["lake", "harbor", "meadow", "dunes", "plain"];

pub(crate) fn names_in(folder: &'static str) -> impl Iterator<Item = &'static str> {
    let names = embedded::DRAWINGS
        .iter()
        .filter_map(move |(name, _)| name.strip_prefix(folder)?.strip_prefix('/'));
    names.filter(|name| !name.contains('/'))
}

/// The names of all glyphs.
pub fn glyph_names() -> impl Iterator<Item = &'static str> {
    names_in("glyphs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_reads_no_drawings_from_its_own_build() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("glyphs")).unwrap();
        for name in ["glyphs/check", "glyphs/only-there"] {
            fs::write(folder.path().join(format!("{name}.svg")), "from the folder").unwrap();
        }
        let of = |is_own, name| {
            let folder = Some(folder.path().into());
            LookPlace { folder, is_own }.svg(name).unwrap()
        };
        assert_eq!(of(false, "glyphs/check"), "from the folder");
        assert_ne!(of(true, "glyphs/check"), "from the folder");
        // One that only the folder has is still found.
        assert_eq!(of(true, "glyphs/only-there"), "from the folder");
    }
}
