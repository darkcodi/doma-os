//! SVG. A drawing has no pixels of its own, so it is drawn as large as it is needed.

use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbaImage};
use resvg::tiny_skia::{Pixmap, Transform};
use usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree, fontdb::Database};

use crate::{
    No,
    decode::{Need, Read},
};

/// As large as this in the viewer, so that somebody can zoom in, and no larger.
const LARGE: f32 = 4096.0;

/// The fonts of the look, already in memory.
pub type Fonts = Database;

/// Reads the fonts. Has to happen while files can still be opened.
pub fn fonts() -> Fonts {
    let beside = doma_beside::build().map(|build| build.join("share/doma/look"));
    let source = cfg!(debug_assertions)
        .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/look/assets"));
    let named = std::env::var_os("DOMA_LOOK").map(PathBuf::from);
    let folders = [named, beside, source].into_iter().flatten();
    let mut fonts = Database::new();
    let found = folders
        .map(|look| look.join("fonts"))
        .find(|folder| folder.is_dir());
    let files = found.and_then(|folder| std::fs::read_dir(folder).ok());
    for file in files.into_iter().flatten().flatten() {
        if let Ok(bytes) = std::fs::read(file.path()) {
            // What isn't a font, such as a license, adds nothing.
            fonts.load_font_data(bytes);
        }
    }
    // What a drawing asks for is rarely here.
    fonts.set_sans_serif_family("Tahoma");
    fonts.set_serif_family("Tahoma");
    fonts
}

/// Whether it looks like one: `<svg` near the beginning, or packed with gzip.
pub fn is_one(file: &[u8]) -> bool {
    let head = &file[..file.len().min(4096)];
    file.starts_with(&[0x1f, 0x8b]) || head.windows(4).any(|four| four == b"<svg")
}

pub fn read(file: &[u8], need: Need, fonts: &Fonts) -> Result<Read, No> {
    let fonts = fonts.clone();
    let font = FontdbResolver::new(move || fonts);
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            // Pictures in other files stay out. The cage wouldn't let them in anyway.
            resolve_string: Box::new(|_, _, _| None),
            ..ImageHrefResolver::default()
        },
        font: &font,
    };
    let tree = Tree::from_data(file, &Options::default(), &resolvers).map_err(|_| No::Damaged)?;
    let own = tree.size();
    let long = own.width().max(own.height());
    let by = match need {
        Need::Side(side) => side as f32 / long,
        Need::Pixels(_) => LARGE / long,
    };
    let length = |own: f32| ((own * by).round() as u32).max(1);
    let mut picture = Pixmap::new(length(own.width()), length(own.height())).ok_or(No::TooLarge)?;
    resvg::render(&tree, Transform::from_scale(by, by), &mut picture.as_mut());
    let (width, height) = (picture.width(), picture.height());
    // Everybody else has colors that aren't multiplied yet.
    let pixels = picture.pixels().iter().flat_map(|pixel| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    });
    let picture = RgbaImage::from_raw(width, height, pixels.collect()).ok_or(No::Damaged)?;
    Ok(Read {
        own: (own.width().ceil() as u32, own.height().ceil() as u32),
        picture: DynamicImage::from(picture),
        moves: false,
    })
}
