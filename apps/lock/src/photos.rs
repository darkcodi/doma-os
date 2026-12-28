//! Photos of somebody, for the lock screen and for the small monitor in Display Properties.
//!
//! No file is decoded here: [`doma_pictures`] has that done by a program without any rights. All of this waits for the disk and for
//! that program, so it belongs into a thread.

use doma_pictures::{Problem, Shown};
use doma_profile::ScreenSaver;
use doma_toolkit::Picture;
use image::RgbaImage;
use image::imageops::{self, FilterType};
use std::path::{Path, PathBuf};

/// More photos than somebody sees while their computer is locked.
const MOST: usize = 20_000;
/// Folders in folders in folders. Whoever has more has made a circle.
const DEEPEST: usize = 16;
/// After so many that can't be shown, nobody looks at the rest until it is time for another one.
const PATIENCE: usize = 25;

/// The photos that somebody has chosen, in the order in which they show.
#[derive(Debug, PartialEq)]
pub struct Photos {
    files: Vec<PathBuf>,
}

impl Photos {
    /// One photo, or those in a folder. None if there is nothing. `luck` is another number each time, for a random order.
    pub fn find(saver: &ScreenSaver, home: &Path, luck: u64) -> Photos {
        let mut files = vec![];
        let chosen = saver.photos.as_deref();
        if let Some(place) = chosen.and_then(|place| place.strip_prefix("~/")) {
            let place = home.join(place);
            match place.is_dir() {
                true => collect(
                    &place,
                    if saver.folders_below { DEEPEST } else { 0 },
                    &mut files,
                ),
                false => files.push(place),
            }
        }
        if saver.random {
            let mut dice = crate::scene::Dice(luck);
            for last in (1..files.len()).rev() {
                files.swap(last, (dice.roll() * (last + 1) as f64) as usize);
            }
        }
        Photos { files }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The first ones, as many as [`show`](Photos::show) tries at once.
    pub fn first(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().take(PATIENCE).map(PathBuf::as_path)
    }

    /// The photo with this number, so large that nothing stays free. One that is gone or broken is passed over, and the answer says
    /// which one it is. Numbers go on after the last photo with the first one.
    pub fn show(&self, number: usize, width: u32, height: u32) -> Option<(usize, Picture)> {
        for number in (number..).take(self.files.len().min(PATIENCE)) {
            let file = &self.files[number % self.files.len()];
            match doma_pictures::whole(file, 4 * u64::from(width) * u64::from(height)) {
                Ok(shown) => return Some((number, fill(&shown, width, height)?)),
                Err(problem) => {
                    // Not its name: whoever reads the log needn't know what somebody has photos of.
                    tracing::info!("A photo can't be shown: {problem}");
                    if matches!(problem, Problem::NoReader(_)) {
                        return None;
                    }
                }
            }
        }
        None
    }
}

fn collect(folder: &Path, deeper: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        if files.len() >= MOST {
            return;
        }
        let path = entry.path();
        let is_hidden = entry.file_name().as_encoded_bytes().starts_with(b".");
        // A link to a folder isn't followed, because it can lead back to where it comes from.
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_hidden {
            continue;
        } else if is_folder && deeper > 0 {
            collect(&path, deeper - 1, files);
        } else if !is_folder && doma_pictures::can_show(&path) {
            files.push(path);
        }
    }
}

/// Scales it until it fills the room, and cuts off evenly what is too much.
fn fill(shown: &Shown, width: u32, height: u32) -> Option<Picture> {
    let by = |level: &doma_pictures::Level| {
        let across = f64::from(width) / f64::from(level.width.max(1));
        across.max(f64::from(height) / f64::from(level.height.max(1)))
    };
    // The smallest one that doesn't have to grow.
    let levels = shown.levels.iter().rev();
    let level = levels
        .clone()
        .find(|level| by(level) <= 1.0)
        .or(shown.levels.first())?;
    let pixels = shown.pixels(level).iter();
    let solid = pixels.flat_map(|[r, g, b, _]| [*r, *g, *b, 255]).collect();
    let image = RgbaImage::from_raw(level.width, level.height, solid)?;
    let part = |side: u32, own: u32| ((f64::from(side) / by(level)).round() as u32).clamp(1, own);
    let (wide, high) = (part(width, level.width), part(height, level.height));
    let (x, y) = ((level.width - wide) / 2, (level.height - high) / 2);
    let part = imageops::crop_imm(&image, x, y, wide, high).to_image();
    let sized = match (wide, high) == (width, height) {
        true => part,
        false => imageops::resize(&part, width, height, FilterType::Triangle),
    };
    Some(Picture {
        width,
        height,
        pixels: sized.pixels().map(|pixel| pixel.0).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::Scene;

    const RED: [u8; 4] = [200, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 200, 255];

    /// What reads the pictures of these tests, started by them.
    #[test]
    fn reads_pictures() {
        doma_picture_reader::testing::reader();
    }

    fn save(home: &Path, name: &str, color: [u8; 4], width: u32, height: u32) {
        let path = home.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        RgbaImage::from_pixel(width, height, image::Rgba(color))
            .save(path)
            .unwrap();
    }

    fn saver(photos: &str) -> ScreenSaver {
        ScreenSaver {
            shows: Scene::Photos,
            photos: Some(photos.into()),
            ..ScreenSaver::default()
        }
    }

    fn names(photos: &Photos) -> Vec<String> {
        let name = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        photos.files.iter().map(name).collect()
    }

    #[test]
    fn a_folder_has_its_photos_and_nothing_else() {
        let home = tempfile::tempdir().unwrap();
        for name in [
            "b.png",
            "a.png",
            "below/c.png",
            ".hidden.png",
            ".cache/d.png",
        ] {
            save(home.path(), &format!("Norway/{name}"), RED, 4, 4);
        }
        std::fs::write(home.path().join("Norway/notes.txt"), "no photo").unwrap();
        std::os::unix::fs::symlink(home.path(), home.path().join("Norway/circle")).unwrap();
        let chosen = saver("~/Norway");
        let find = |saver: &ScreenSaver, luck| Photos::find(saver, home.path(), luck);
        assert_eq!(names(&find(&chosen, 0)), ["a.png", "b.png", "c.png"]);
        let flat = ScreenSaver {
            folders_below: false,
            ..chosen.clone()
        };
        assert_eq!(names(&find(&flat, 0)), ["a.png", "b.png"]);
        assert_eq!(names(&find(&saver("~/Norway/b.png"), 0)), ["b.png"]);
        assert!(find(&ScreenSaver::default(), 0).is_empty());

        let random = ScreenSaver {
            random: true,
            ..chosen
        };
        let orders: std::collections::BTreeSet<_> =
            (0..40).map(|luck| names(&find(&random, luck))).collect();
        assert_eq!(orders.len(), 6, "every order of three comes sometimes");
    }

    #[test]
    fn a_photo_that_is_gone_or_broken_is_passed_over() {
        doma_picture_reader::testing::read_here("photos::tests::reads_pictures");
        let home = tempfile::tempdir().unwrap();
        for (name, color) in [
            ("1.png", RED),
            ("2.png", RED),
            ("3.png", RED),
            ("4.png", BLUE),
        ] {
            save(home.path(), &format!("Norway/{name}"), color, 40, 20);
        }
        let photos = Photos::find(&saver("~/Norway"), home.path(), 0);
        std::fs::remove_file(home.path().join("Norway/2.png")).unwrap();
        std::fs::write(home.path().join("Norway/3.png"), "broken").unwrap();
        let first = |number| {
            let (number, picture) = photos.show(number, 16, 16).unwrap();
            assert_eq!((picture.width, picture.height), (16, 16));
            (number, picture.pixels[0])
        };
        assert_eq!(first(0), (0, RED));
        assert_eq!(first(1), (3, BLUE));
        assert_eq!(first(4), (4, RED), "after the last one comes the first");
        std::fs::remove_dir_all(home.path().join("Norway")).unwrap();
        assert!(photos.show(0, 16, 16).is_none());
        // One that was chosen by itself, and isn't there.
        assert!(
            Photos::find(&saver("~/gone.png"), home.path(), 0)
                .show(0, 16, 16)
                .is_none()
        );
    }

    /// Red at the left, blue at the right, and white above and below.
    #[test]
    fn a_photo_fills_the_display_and_keeps_its_shape() {
        doma_picture_reader::testing::read_here("photos::tests::reads_pictures");
        let home = tempfile::tempdir().unwrap();
        let tall = RgbaImage::from_fn(300, 600, |x, y| match (x, y) {
            (_, 0..150 | 450..) => image::Rgba([255; 4]),
            (0..150, _) => image::Rgba(RED),
            _ => image::Rgba(BLUE),
        });
        tall.save(home.path().join("tall.png")).unwrap();
        let photos = Photos::find(&saver("~/tall.png"), home.path(), 0);
        for (width, height) in [(200, 200), (64, 40), (900, 900)] {
            let (_, picture) = photos.show(0, width, height).unwrap();
            let middle = height / 2;
            assert_eq!(picture.pixel(width / 4, middle), RED, "{width}");
            assert_eq!(picture.pixel(3 * width / 4, middle), BLUE, "{width}");
            assert_ne!(
                picture.pixel(2, height / 16),
                [255; 4],
                "{width}: cut off, not squeezed"
            );
        }
    }
}
