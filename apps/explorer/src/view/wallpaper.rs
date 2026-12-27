//! The wallpaper, made for exactly one display.
//!
//! Decoding and scaling takes a moment, so it happens on a thread of its own. Until it is done, the display shows the color
//! of the desk, or the picture it had.

use super::Msg;
use doma_look::{Look, LookPlace, Paint, Picture};
use doma_profile::{Fit, Wallpaper, from_doma};
use doma_toolkit::Sender;
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// No display has more pixels to a side.
const WIDEST: u32 = 32_768;
/// As many as a display of 8K has. A larger picture is halved.
const MOST_PIXELS: u64 = 34_000_000;

/// What a display shows, and how large.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub picture: Wallpaper,
    pub size: (u32, u32),
    /// Counts how often the profile was read: the same name can be another picture.
    pub turn: u64,
}

/// The wallpapers of all displays, by the key of their window.
pub struct Walls {
    folder: PathBuf,
    sender: Sender<Msg>,
    walls: RefCell<BTreeMap<String, Wall>>,
}

struct Wall {
    wanted: Wanted,
    shown: Option<Arc<Picture>>,
    /// The file that `shown` comes from, as in the profile.
    file: Option<String>,
    /// The first one is there, or there is none.
    is_done: bool,
}

impl Walls {
    /// `folder` is the profile's.
    pub fn new(folder: PathBuf, sender: Sender<Msg>) -> Self {
        Walls {
            folder,
            sender,
            walls: RefCell::default(),
        }
    }

    /// What there is for this window now. If something else is wanted, it is made and [`Msg::Painted`] says when it is there.
    /// The plain one is the color of the desk, which costs nothing.
    pub fn get(&self, window: &str, wanted: Wanted) -> Option<Arc<Picture>> {
        let mut walls = self.walls.borrow_mut();
        if from_doma(&wanted.picture.file) == Some(PLAIN) {
            walls.remove(window);
            return None;
        }
        let before = walls.get(window);
        if before.is_none_or(|wall| wall.wanted != wanted) {
            let shown = before.and_then(|wall| wall.shown.clone());
            let file = before.and_then(|wall| wall.file.clone());
            let before_is_done = before.is_some_and(|wall| wall.is_done);
            let (folder, sender) = (self.folder.clone(), self.sender.clone());
            let (key, order) = (window.to_owned(), wanted.clone());
            let thread = std::thread::Builder::new().name("wallpaper".into());
            let started = thread.spawn(move || {
                // It shows for hours, and everything on top of it is drawn with what is behind.
                let picture = draw(&order, &folder).map(|own| Arc::new(own.on_disk()));
                sender.send(Msg::Painted(key, order, picture));
            });
            if let Err(e) = started {
                tracing::warn!("The wallpaper can't be drawn: {e}");
            }
            walls.insert(
                window.to_owned(),
                Wall {
                    wanted,
                    shown,
                    file,
                    is_done: before_is_done,
                },
            );
        }
        walls.get(window)?.shown.clone()
    }

    pub fn painted(&self, window: &str, order: &Wanted, picture: Option<Arc<Picture>>) {
        if let Some(wall) = self.walls.borrow_mut().get_mut(window)
            // Something else may be wanted by now.
            && wall.wanted == *order
        {
            wall.file = picture.is_some().then(|| order.picture.file.clone());
            wall.shown = picture;
            wall.is_done = true;
        }
    }

    /// Whether the first picture of a window is still being made.
    pub fn is_painting(&self, window: &str) -> bool {
        self.walls
            .borrow()
            .get(window)
            .is_some_and(|wall| !wall.is_done)
    }

    /// The file of the picture that shows in this window. Nothing for the plain desk.
    pub fn file(&self, window: &str) -> Option<String> {
        self.walls.borrow().get(window)?.file.clone()
    }

    /// Only these windows are left.
    pub fn keep(&self, windows: &[String]) {
        self.walls
            .borrow_mut()
            .retain(|window, _| windows.contains(window));
    }
}

/// The color of the desk, which needs no picture.
const PLAIN: &str = "plain";

fn draw(wanted: &Wanted, folder: &Path) -> Option<Picture> {
    let (width, height) = wanted.size;
    let (width, height) = (width.clamp(1, WIDEST), height.clamp(1, WIDEST));
    let wallpaper = &wanted.picture;
    if let Some(name) = from_doma(&wallpaper.file) {
        let picture = LookPlace::find().wallpaper(name, width, height);
        if picture.is_none() {
            tracing::warn!("This Doma has no picture with the name {name}.");
        }
        return picture;
    }
    let file = folder.join(&wallpaper.file);
    let image = read(&file)
        .inspect_err(|e| {
            tracing::warn!("The wallpaper {} can't be shown: {e}", file.display());
        })
        .ok()?;
    let desk = Look::built_in().color(Paint::Desk);
    let desk = Rgba([desk.r, desk.g, desk.b, 255]);
    let picture = arrange(image, wallpaper.fit, width, height, desk);
    Some(to_picture(&picture))
}

/// Of any kind that Doma can show. Where it is clear, it is black.
fn read(file: &Path) -> Result<RgbaImage, doma_pictures::Problem> {
    let shown = doma_pictures::whole(file, MOST_PIXELS)?;
    let first = shown.levels[0];
    let pixels = shown.pixels(&first).iter();
    let solid = pixels.flat_map(|[r, g, b, _]| [*r, *g, *b, 255]).collect();
    RgbaImage::from_raw(first.width, first.height, solid).ok_or(doma_pictures::Problem::Damaged)
}

fn arrange(image: RgbaImage, fit: Fit, width: u32, height: u32, desk: Rgba<u8>) -> RgbaImage {
    if image.dimensions() == (width, height) {
        return image;
    }
    let (own_width, own_height) = image.dimensions();
    let mut whole = RgbaImage::from_pixel(width, height, desk);
    if own_width == 0 || own_height == 0 {
        return whole;
    }
    let across = f64::from(width) / f64::from(own_width);
    let down = f64::from(height) / f64::from(own_height);
    let scale =
        |image: &RgbaImage, w: u32, h: u32| imageops::resize(image, w, h, FilterType::Triangle);
    let mut center = |image: &RgbaImage| {
        let free = |own: u32, all: u32| (i64::from(all) - i64::from(own)) / 2;
        let (x, y) = (free(image.width(), width), free(image.height(), height));
        imageops::overlay(&mut whole, image, x, y);
    };
    match fit {
        Fit::Stretch => return scale(&image, width, height),
        Fit::Fill => {
            // Only the part that shows is scaled.
            let by = across.max(down);
            let part = |side: u32, own: u32| ((f64::from(side) / by).round() as u32).clamp(1, own);
            let (wide, high) = (part(width, own_width), part(height, own_height));
            let (x, y) = ((own_width - wide) / 2, (own_height - high) / 2);
            let part = imageops::crop_imm(&image, x, y, wide, high).to_image();
            return scale(&part, width, height);
        }
        Fit::Fit => {
            let by = across.min(down);
            let side = |own: u32| (f64::from(own) * by).round().max(1.0) as u32;
            center(&scale(&image, side(own_width), side(own_height)));
        }
        Fit::Center => center(&image),
        Fit::Tile => imageops::tile(&mut whole, &image),
    }
    whole
}

/// A wallpaper hides everything behind it. Where the file is transparent, it is black.
fn to_picture(image: &RgbaImage) -> Picture {
    let part = |color: u8, alpha: u8| ((u16::from(color) * u16::from(alpha) + 127) / 255) as u8;
    let pixels = image
        .pixels()
        .map(|&Rgba([r, g, b, a])| [part(r, a), part(g, a), part(b, a), 255]);
    Picture {
        width: image.width(),
        height: image.height(),
        pixels: pixels.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);
    const BLUE: Rgba<u8> = Rgba([0, 0, 200, 255]);
    const DESK: Rgba<u8> = Rgba([1, 2, 3, 255]);

    /// Red at the left, blue at the right.
    fn halves(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, _| if x < width / 2 { RED } else { BLUE })
    }

    #[test]
    fn every_way_to_fit_covers_the_display() {
        let corners = |fit| {
            let whole = arrange(halves(40, 20), fit, 20, 20, DESK);
            assert_eq!(whole.dimensions(), (20, 20));
            [*whole.get_pixel(0, 0), *whole.get_pixel(19, 10)]
        };
        assert_eq!(corners(Fit::Fill), [RED, BLUE]);
        assert_eq!(corners(Fit::Stretch), [RED, BLUE]);
        assert_eq!(corners(Fit::Fit), [DESK, BLUE]);
        assert_eq!(corners(Fit::Center), [RED, BLUE]);
        let tiled = arrange(halves(4, 4), Fit::Tile, 10, 10, DESK);
        assert_eq!(
            [*tiled.get_pixel(0, 9), *tiled.get_pixel(6, 9)],
            [RED, BLUE]
        );
    }

    /// What reads the pictures of this test, started by it.
    #[test]
    fn reads_pictures() {
        doma_picture_reader::testing::reader();
    }

    #[test]
    fn a_file_that_is_no_picture_leaves_the_color_of_the_desk() {
        doma_picture_reader::testing::read_here("view::wallpaper::tests::reads_pictures");
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.png"), "not a picture").unwrap();
        let wanted = Wanted {
            picture: Wallpaper {
                file: "a.png".into(),
                fit: Fit::Fill,
            },
            size: (64, 40),
            turn: 0,
        };
        assert!(draw(&wanted, folder.path()).is_none());
        halves(64, 40).save(folder.path().join("a.png")).unwrap();
        let picture = draw(&wanted, folder.path()).unwrap();
        assert_eq!(picture.pixels[0], [200, 0, 0, 255]);
    }

    #[test]
    fn domas_own_pictures_need_no_file() {
        let drawn = |name: &str| {
            let wanted = Wanted {
                picture: Wallpaper {
                    file: format!("doma:{name}"),
                    fit: Fit::Tile,
                },
                size: (320, 200),
                turn: 0,
            };
            draw(&wanted, Path::new("/nonexistent")).map(|own| (own.width, own.height))
        };
        assert_eq!(drawn("harbor"), Some((320, 200)));
        assert_eq!(drawn("from-a-newer-doma"), None);
        // The one that shows until somebody chooses, and the one that is nothing but a color.
        let first = Wallpaper::default().file;
        assert_eq!(from_doma(&first), Some(doma_look::WALLPAPERS[0]));
        assert_eq!(drawn(doma_look::WALLPAPERS[0]), Some((320, 200)));
        assert_eq!(doma_look::WALLPAPERS.last(), Some(&PLAIN));
    }
}
