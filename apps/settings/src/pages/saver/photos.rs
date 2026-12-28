//! Whose photos the screen saver shows: what was typed becomes a path in the home folder, and the first photo there is found for
//! the small monitor.

use crate::folders::Folders;
use crate::pages::appearance::{Gallery, Thumbnail};
use std::fs;
use std::path::{Path, PathBuf};

/// What is at the place that the profile names.
#[derive(Debug, Clone)]
pub enum Found {
    /// The first photo, and whether it is the only one, because no folder is named but a picture.
    Photo { picture: Thumbnail, alone: bool },
    /// There is nothing with this name.
    Gone,
    /// A folder without photos.
    Empty,
    /// None of the first few can be read.
    Broken,
}

/// The size of the photo in pixels. Twice as large as it shows, for displays with small pixels.
const SMALL: (u32, u32) = (288, 162);

/// A folder with more in it than this isn't searched to its end. The monitor only needs one.
const MOST: usize = 20_000;

/// How many photos are tried if the first ones are broken.
const TRIES: usize = 4;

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
    let photos = first(&place, below);
    if photos.is_empty() {
        return Found::Empty;
    }
    match photos.iter().find_map(|file| read(file)) {
        Some(picture) => Found::Photo {
            picture,
            alone: false,
        },
        None => Found::Broken,
    }
}

/// The first few photos, in the order in which the lock screen shows them: by name, and those of a folder where its name stands.
fn first(folder: &Path, below: bool) -> Vec<PathBuf> {
    let (mut photos, mut seen) = (Vec::new(), 0);
    // What is still to be looked at, the next one at the end.
    let mut next = in_order(folder, &mut seen);
    while let Some((path, is_folder)) = next.pop() {
        if is_folder {
            if below && seen < MOST {
                next.extend(in_order(&path, &mut seen));
            }
        } else if is_one(&path.to_string_lossy()) {
            photos.push(path);
            if photos.len() == TRIES {
                break;
            }
        }
    }
    photos
}

/// What is in a folder and isn't hidden, and whether it is a folder, backwards.
fn in_order(folder: &Path, seen: &mut usize) -> Vec<(PathBuf, bool)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut entries: Vec<_> = entries
        .take(MOST.saturating_sub(*seen))
        .filter(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"."))
        // A link to a folder isn't one, because it could lead in a circle.
        .map(|entry| {
            (
                entry.path(),
                entry.file_type().is_ok_and(|kind| kind.is_dir()),
            )
        })
        .collect();
    *seen += entries.len();
    entries.sort_by(|one, other| other.cmp(one));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(files: &[&str]) -> (tempfile::TempDir, Folders) {
        let home = tempfile::tempdir().unwrap();
        for file in files {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let folders = Folders {
            home: home.path().into(),
            profile: home.path().into(),
        };
        (home, folders)
    }

    #[test]
    fn a_path_can_be_typed_in_three_ways() {
        let (home, folders) = home(&[]);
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

    #[test]
    fn the_first_photos_are_the_first_by_name() {
        let (home, _) = home(&[
            "a/2.jpg",
            "a/.hidden.jpg",
            "a/notes.txt",
            "a/deeper/1.jpg",
            "a/z.jpg",
            "a/.thumbnails/0.jpg",
            "a/1.png",
        ]);
        let names = |below| -> Vec<String> {
            let found = first(&home.path().join("a"), below);
            let inside = |file: &PathBuf| {
                file.strip_prefix(home.path().join("a"))
                    .unwrap()
                    .display()
                    .to_string()
            };
            found.iter().map(inside).collect()
        };
        assert_eq!(names(false), ["1.png", "2.jpg", "z.jpg"]);
        assert_eq!(names(true), ["1.png", "2.jpg", "deeper/1.jpg", "z.jpg"]);
    }

    #[test]
    fn a_link_that_leads_in_a_circle_is_no_trap() {
        let (home, _) = home(&["a/b/1.jpg"]);
        std::os::unix::fs::symlink(home.path().join("a"), home.path().join("a/b/again")).unwrap();
        assert_eq!(first(&home.path().join("a"), true).len(), 1);
    }
}
