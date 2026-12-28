//! Pictures from files, for whoever shows them: the viewer, Explorer, and later wallpapers and others.
//!
//! Pictures come from strangers, and a file can be made to take over whatever decodes it. So nothing here looks into one.
//! The program `doma-picture-reader` does, a process for each picture, and it gives up its rights before it reads the first
//! byte (docs/SECURITY.md, "Pictures from strangers"):
//!
//! ```text
//! Explorer, Picture Viewer                     doma-picture-reader
//! ────────────────────────                     ───────────────────
//! opens the file          ──── stdin ────▶     gives up everything but reading, writing and memory
//! waits, but not forever                       decodes, turns, brings colors to sRGB, makes it smaller
//! checks what comes back  ◀─── stdout ───      plain pixels, in memory without a name
//! ```
//!
//! [`small`] is for thumbnails and previews, [`whole`] for the viewer, and [`moving`] for pictures that move. [`save_turn`]
//! is the one that writes. All of them take
//! as long as they take, so they belong into [`Cx::work`] and not where a window waits.
//!
//! [`Cx::work`]: https://docs.rs/doma-toolkit

pub mod answer;
mod ask;
mod moving;
mod square;
#[doc(hidden)]
pub mod testing;
mod turn;

use std::{fmt, io, path::Path};

pub use ask::{Level, Shown, Small, small, whole};
pub use moving::{Frame, Moving, moving};
pub use square::square;
pub use turn::{can_save_turn, save_turn};

/// Why there is no picture. What it says is meant for people.
#[derive(Debug)]
pub enum Problem {
    /// The file can't be opened, or isn't a file.
    Closed(io::Error),
    /// Nobody here knows this kind of file.
    Unknown,
    /// It breaks off, or says things that can't be. Also what makes the reader stop.
    Damaged,
    /// More than this computer should be asked for.
    TooLarge,
    /// The program that reads pictures is missing or can't lock itself in.
    NoReader(io::Error),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Closed(e) if e.kind() == io::ErrorKind::NotFound => {
                f.write_str("This picture isn't there any more.")
            }
            Problem::Closed(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                f.write_str("You aren't allowed to open this picture.")
            }
            Problem::Closed(_) => f.write_str("This picture can't be opened."),
            Problem::Unknown => f.write_str("Doma can't show this kind of picture yet."),
            Problem::Damaged => f.write_str("This picture is damaged, so Doma can't show it."),
            Problem::TooLarge => f.write_str("This picture is too large for Doma."),
            Problem::NoReader(_) => f.write_str(
                "Pictures can't be shown at the moment, because a part of Doma is missing.",
            ),
        }
    }
}

impl std::error::Error for Problem {}

/// The endings of the kinds that can be shown, HEIC among them, which a build may be without.
const ENDINGS: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "dib", "tif", "tiff", "ico",
    "svg", "svgz", "avif", "heic", "heif", "hif", "jxl",
];
/// Pictures that nobody here can show yet. The viewer says so instead of passing them over.
const OTHERS: &[&str] = &[
    "arw", "cr2", "cr3", "dng", "exr", "hdr", "jp2", "nef", "orf", "pcx", "pef", "ppm", "psd",
    "qoi", "raf", "rw2", "srw", "tga", "xcf",
];

fn has_ending(name: &Path, among: &[&str]) -> bool {
    let ending = name.extension().unwrap_or_default();
    among.iter().any(|known| ending.eq_ignore_ascii_case(known))
}

/// Whether a file with this name can probably be shown. Only what is in it decides.
pub fn can_show(name: &Path) -> bool {
    has_ending(name, ENDINGS)
}

/// Whether it is a picture by its name, also of a kind that can't be shown yet.
pub fn is_picture(name: &Path) -> bool {
    can_show(name) || has_ending(name, OTHERS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_can_be_shown() {
        let can = |name: &str| (can_show(Path::new(name)), is_picture(Path::new(name)));
        for name in ["a.jpg", "IMG_2041.HEIC", "x.y.webp", "/a/b/c.Svg"] {
            assert_eq!(can(name), (true, true), "{name}");
        }
        assert_eq!(can("DSC_0001.NEF"), (false, true));
        for name in ["notes.txt", "jpg", ".png", "film.mp4"] {
            assert_eq!(can(name), (false, false), "{name}");
        }
    }
}
