//! Icons, glyphs and pictures in the size they are drawn in, kept for as long as somebody uses them.

use std::{collections::HashMap, sync::Arc};

use doma_look::{Icons, LookPlace};

use crate::{
    geometry::Size,
    look::{Color, IconState, Look, Picture},
};

pub(crate) struct Art {
    icons: Icons,
    glyph_sizes: HashMap<String, Option<(f32, f32)>>,
    scaled: HashMap<(usize, Size), Scaled>,
    round: u32,
}

struct Scaled {
    /// Also keeps the original alive, so that its address stays its own.
    from: Arc<Picture>,
    picture: Arc<Picture>,
    used: u32,
}

impl Art {
    pub fn new(look: &Look, place: &LookPlace) -> Art {
        Art {
            icons: Icons::new(look, place),
            glyph_sizes: HashMap::new(),
            scaled: HashMap::new(),
            round: 0,
        }
    }

    pub fn icon(&mut self, name: &str, size: f32, scale: f32, state: IconState) -> Arc<Picture> {
        self.icons.icon(name, size, scale, state)
    }

    pub fn glyph(&mut self, name: &str, width: f32, scale: f32, color: Color) -> Arc<Picture> {
        self.icons.glyph(name, width, scale, color)
    }

    /// The size a glyph was drawn for, in logical pixels.
    pub fn glyph_size(&mut self, name: &str) -> Option<(f32, f32)> {
        if let Some(known) = self.glyph_sizes.get(name) {
            return *known;
        }
        let size = self.icons.glyph_size(name);
        self.glyph_sizes.insert(name.to_string(), size);
        size
    }

    /// The picture in exactly this size.
    pub fn sized(&mut self, picture: &Arc<Picture>, size: Size) -> Arc<Picture> {
        if (picture.width as i32, picture.height as i32) == (size.width, size.height) {
            return picture.clone();
        }
        let round = self.round;
        let known = self
            .scaled
            .entry((Arc::as_ptr(picture) as usize, size))
            .or_insert_with(|| Scaled {
                from: picture.clone(),
                picture: Arc::new(resize(picture, size)),
                used: round,
            });
        debug_assert!(Arc::ptr_eq(&known.from, picture));
        known.used = round;
        known.picture.clone()
    }

    /// Call it after each picture. A thumbnail is used again when something else in its window changes, so it stays for
    /// a while.
    pub fn next_round(&mut self) {
        const ROUNDS: u32 = 120;
        let since = self.round.saturating_sub(ROUNDS);
        self.scaled.retain(|_, scaled| scaled.used >= since);
        self.round += 1;
    }
}

/// Every new pixel is the middle of all old ones it covers, so that small pictures of large ones are calm.
pub fn resize(picture: &Picture, size: Size) -> Picture {
    let (width, height) = (size.width.max(1) as u32, size.height.max(1) as u32);
    let bytes: Vec<u8> = picture.pixels.as_flattened().to_vec();
    let pixels = image::RgbaImage::from_raw(picture.width, picture.height, bytes)
        .map(|image| {
            let filter = image::imageops::FilterType::Triangle;
            image::imageops::resize(&image, width, height, filter)
                .pixels()
                .map(|pixel| pixel.0)
                .collect()
        })
        .unwrap_or_else(|| vec![[0; 4]; (width * height) as usize]);
    Picture {
        width,
        height,
        pixels: pixels.into(),
    }
}
