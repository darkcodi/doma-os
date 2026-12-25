//! Pictures of apps: their icons from the catalog, and what one looks like at work.
//!
//! Only what shows is loaded. The view asks for a picture, gets it if it is there, and is made again once it is.

use crate::app::Msg;
use doma_toolkit::{Cx, Picture, Sender};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Icons are 64 pixels wide, so this many take about 2 MB.
const MOST: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// A PNG on the disk.
    File(PathBuf),
    /// The one of this app that comes with Software.
    AtWork(&'static str),
}

impl Source {
    /// Only Blender has one so far, drawn for the approved design.
    pub fn at_work(app: &str) -> Option<Source> {
        (app == "blender").then_some(Source::AtWork("blender"))
    }

    fn load(&self) -> Option<Picture> {
        let decoded = match self {
            Source::File(path) => std::fs::read(path)
                .map_err(|error| error.to_string())
                .and_then(|bytes| decode(&bytes)),
            Source::AtWork(_) => decode(include_bytes!("../pictures/blender.png")),
        };
        decoded
            .inspect_err(|error| tracing::warn!(error, ?self, "a picture of an app"))
            .ok()
    }
}

fn decode(png: &[u8]) -> Result<Picture, String> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    // Nobody makes an icon of this size. A damaged file may say so.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let picture = reader
        .decode()
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = picture.dimensions();
    let faded =
        |color: u8, opacity: u8| ((u16::from(color) * u16::from(opacity) + 127) / 255) as u8;
    Ok(Picture {
        width,
        height,
        pixels: picture
            .pixels()
            .map(|pixel| {
                let [r, g, b, a] = pixel.0;
                [faded(r, a), faded(g, a), faded(b, a), a]
            })
            .collect(),
    })
}

enum Held {
    /// Being loaded, or it can't be.
    Nothing,
    Picture(Arc<Picture>),
}

/// What is loaded, and what the last view asked for.
pub struct Pictures {
    held: RefCell<HashMap<Source, (Held, Cell<u64>)>>,
    wanted: RefCell<Vec<Source>>,
    /// Counts up, to find those that nobody has asked for in a while.
    time: Cell<u64>,
    sender: Sender<Msg>,
}

impl Pictures {
    pub fn new(sender: Sender<Msg>) -> Pictures {
        Pictures {
            held: RefCell::default(),
            wanted: RefCell::default(),
            time: Cell::new(0),
            sender,
        }
    }

    /// For the view: the picture, if it is there. Otherwise it is loaded, and the view is made again.
    pub fn get(&self, source: Source) -> Option<Arc<Picture>> {
        let now = self.time.get() + 1;
        self.time.set(now);
        let mut held = self.held.borrow_mut();
        if let Some((held, used)) = held.get(&source) {
            used.set(now);
            return match held {
                Held::Picture(picture) => Some(picture.clone()),
                Held::Nothing => None,
            };
        }
        held.insert(source.clone(), (Held::Nothing, Cell::new(now)));
        let mut wanted = self.wanted.borrow_mut();
        if wanted.is_empty() {
            self.sender.send(Msg::PicturesWanted);
        }
        wanted.push(source);
        None
    }

    /// Loads what the view asked for, beside the interface.
    pub fn load(&self, cx: &mut Cx<Msg>) {
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());
        if !wanted.is_empty() {
            cx.work(move || {
                let load =
                    |source: Source| source.load().map(|picture| (source, Arc::new(picture)));
                Msg::Pictures(wanted.into_iter().filter_map(load).collect())
            });
        }
    }

    pub fn loaded(&self, pictures: Vec<(Source, Arc<Picture>)>) {
        let mut held = self.held.borrow_mut();
        for (source, picture) in pictures {
            held.insert(source, (Held::Picture(picture), Cell::new(self.time.get())));
        }
        if held.len() > MOST {
            let mut times: Vec<u64> = held.values().map(|(_, used)| used.get()).collect();
            times.sort_unstable();
            let oldest = times[times.len() - MOST / 2];
            held.retain(|_, (_, used)| used.get() >= oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_no_picture() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("icon.png");
        assert_eq!(Source::File(path.clone()).load().map(|p| p.width), None);
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nnothing").expect("a file");
        assert_eq!(Source::File(path).load().map(|p| p.width), None);
        let at_work = Source::at_work("blender").and_then(|source| source.load());
        assert_eq!(at_work.map(|p| (p.width, p.height)), Some((664, 336)));
    }
}
