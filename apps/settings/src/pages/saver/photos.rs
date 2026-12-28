//! Whose photos the screen saver shows: what was typed becomes a path in the home folder, and the first photo there is found for
//! the small monitor.

use crate::folders::Folders;
use crate::pages::appearance::{Gallery, Thumbnail};
use doma_lock::photos::Photos;
use doma_profile::ScreenSaver;
use std::fs;
use std::path::Path;

/// What is at the place that the profile names.
#[derive(Debug, Clone)]
pub enum Found {
    /// The first photo, and whether it is the only one, because no folder is named but a picture.
    Photo { picture: Thumbnail, alone: bool },
    /// There is nothing with this name.
    Gone,
    /// A folder without photos.
    Empty,
    /// None of them can be read.
    Broken,
}

/// The size of the photo in pixels. Twice as large as it shows, for displays with small pixels.
const SMALL: (u32, u32) = (288, 162);

/// Whether a path is that of a picture and not of a folder, by its name.
pub fn is_one(photos: &str) -> bool {
    crate::chooser::is_picture(photos)
}

/// As people read it: `Pictures/Norway`.
pub fn short(photos: &str) -> &str {
    photos.strip_prefix("~/").unwrap_or(photos)
}

/// Only the last name, for a sentence. One that is very long loses its middle.
pub fn name(photos: &str) -> String {
    const LONGEST: usize = 20;
    let name = photos.rsplit('/').next().unwrap_or(photos);
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= LONGEST {
        return name.to_owned();
    }
    let (begin, end) = (LONGEST * 2 / 3, LONGEST / 3);
    let begin: String = letters[..begin].iter().collect();
    let end: String = letters[letters.len() - end..].iter().collect();
    format!("{begin}…{end}")
}

/// The path for the profile, `~/Pictures/Norway`. It can also be typed without `~/`, or as a whole.
pub fn path(typed: &str, folders: &Folders) -> Result<String, String> {
    let typed = typed.trim();
    let text = match Path::new(typed).strip_prefix(&folders.home) {
        Ok(_) => folders.short(Path::new(typed)),
        Err(_) if typed.starts_with(['/', '~']) => typed.to_owned(),
        Err(_) => format!("~/{typed}"),
    };
    doma_profile::check_folder(&text)
        .map_err(|_| "Choose a folder or a picture in your home folder.".to_owned())
}

/// Finds the first photo. This reads the disk, so it needs a thread of its own.
pub fn find(photos: &str, below: bool, folders: &Folders, gallery: &dyn Gallery) -> Found {
    let place = folders.home.join(short(photos));
    let read = |file: &Path| gallery.read(file, SMALL.0, SMALL.1);
    let Ok(meta) = fs::metadata(&place) else {
        return Found::Gone;
    };
    if meta.is_file() {
        return match read(&place) {
            Some(picture) => Found::Photo {
                picture,
                alone: true,
            },
            None => Found::Broken,
        };
    }
    // The same ones in the same order as on the lock screen, which also passes over what is broken.
    let saver = ScreenSaver {
        photos: Some(photos.to_owned()),
        folders_below: below,
        ..ScreenSaver::default()
    };
    let photos = Photos::find(&saver, &folders.home, 0);
    if photos.is_empty() {
        return Found::Empty;
    }
    match photos.first().find_map(read) {
        Some(picture) => Found::Photo {
            picture,
            alone: false,
        },
        None => Found::Broken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_can_be_typed_in_three_ways() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders {
            home: home.path().into(),
            profile: home.path().into(),
        };
        let whole = home.path().join("Pictures/Norway");
        for typed in [
            " Pictures/Norway ",
            "~/Pictures/Norway/",
            whole.to_str().unwrap(),
        ] {
            assert_eq!(
                path(typed, &folders).unwrap(),
                "~/Pictures/Norway",
                "{typed}"
            );
        }
        for typed in ["/etc", "~", "~/..", "../ana", "~ben/Pictures"] {
            assert!(path(typed, &folders).is_err(), "{typed}");
        }
    }

    #[test]
    fn a_long_name_keeps_both_ends() {
        assert_eq!(name("~/Pictures/Norway"), "Norway");
        assert_eq!(
            name("~/Pictures/Two weeks in Norway with everybody.jpg"),
            "Two weeks in …dy.jpg"
        );
    }
}
