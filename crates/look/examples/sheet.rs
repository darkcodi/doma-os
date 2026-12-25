//! Draws every icon, glyph and pattern at every size, to look at them side by side:
//!
//! ```sh
//! cargo run -p doma-look --example sheet -- /tmp/sheets
//! ```

use std::path::PathBuf;

use doma_look::{
    Color, IconState, Icons, Light, LookPlace, Paint, Part, Picture, State, WALLPAPERS,
    glyph_names, icon_names,
};
use image::{Rgba, RgbaImage};

struct Sheet(RgbaImage);

impl Sheet {
    fn new(width: u32, height: u32, ground: Color) -> Sheet {
        Sheet(RgbaImage::from_pixel(
            width,
            height,
            Rgba(ground.to_array()),
        ))
    }

    fn put(&mut self, picture: &Picture, x: u32, y: u32) {
        for (i, [r, g, b, a]) in picture.pixels.iter().enumerate() {
            let (x, y) = (x + i as u32 % picture.width, y + i as u32 / picture.width);
            if x < self.0.width() && y < self.0.height() {
                let below = self.0.get_pixel_mut(x, y);
                let over = |c: u8, d: u8| c + ((d as u32 * (255 - *a as u32) + 127) / 255) as u8;
                *below = Rgba([
                    over(*r, below[0]),
                    over(*g, below[1]),
                    over(*b, below[2]),
                    255,
                ]);
            }
        }
    }

    fn square(&mut self, x: u32, y: u32, width: u32, height: u32, color: Color) {
        let pixels = vec![color.premultiplied(); (width * height) as usize];
        self.put(
            &Picture {
                width,
                height,
                pixels: pixels.into(),
            },
            x,
            y,
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("name a folder for the pictures")?,
    );
    std::fs::create_dir_all(&folder)?;
    let place = LookPlace::find();
    let (look, problem) = place.load();
    if let Some(problem) = problem {
        return Err(problem.into());
    }
    let mut icons = Icons::new(&look, &place);
    let normal = IconState::default();
    let pale = IconState {
        temporary: true,
        ..normal
    };
    let selected = IconState {
        light: Light::Selected,
        ..normal
    };
    let (doc, face, desk) = (
        look.color(Paint::Doc),
        look.color(Paint::Face),
        look.color(Paint::Desk),
    );

    let names: Vec<_> = icon_names()
        .filter(|n| !n.ends_with("-temporary"))
        .collect();
    // One row per icon: 16, 24, 32, 48 and 64 pixels, then pale, then selected.
    for scale in [1.0_f32, 1.5, 2.0] {
        for (page, names) in names.chunks(20).enumerate() {
            let step = (68.0 * scale) as u32;
            let width = (430.0 * scale) as u32;
            let mut sheet = Sheet::new(width, step * names.len() as u32, doc);
            sheet.square(
                (206.0 * scale) as u32,
                0,
                (68.0 * scale) as u32,
                step * names.len() as u32,
                face,
            );
            sheet.square(
                (342.0 * scale) as u32,
                0,
                (88.0 * scale) as u32,
                step * names.len() as u32,
                desk,
            );
            for (row, name) in names.iter().enumerate() {
                let y = row as u32 * step;
                let columns = [
                    (4.0, 16.0, normal),
                    (4.0, 16.0, pale),
                    (26.0, 24.0, normal),
                    (56.0, 32.0, normal),
                    (94.0, 48.0, normal),
                    (146.0, 64.0, normal),
                    (214.0, 32.0, pale),
                    (246.0, 20.0, normal),
                    (278.0, 64.0, pale),
                    (350.0, 48.0, normal),
                    (398.0, 32.0, selected),
                ];
                for (i, (x, size, state)) in columns.into_iter().enumerate() {
                    let down = if i == 1 { 24.0 } else { 2.0 };
                    sheet.put(
                        &icons.icon(name, size, scale, state),
                        (x * scale) as u32,
                        y + (down * scale) as u32,
                    );
                }
            }
            sheet
                .0
                .save(folder.join(format!("icons-{scale}x-{}.png", page + 1)))?;
            println!("icons-{scale}x-{}: {}", page + 1, names.join(" "));
        }
    }

    let names: Vec<_> = glyph_names().collect();
    for scale in [1.0_f32, 1.5, 2.0, 6.0] {
        let step = (26.0 * scale) as u32;
        let mut sheet = Sheet::new(step * 10, step * names.len().div_ceil(10) as u32, face);
        for (i, name) in names.iter().enumerate() {
            let (width, _) = icons.glyph_size(name).ok_or("a glyph without a size")?;
            let glyph = icons.glyph(name, width, scale, look.color(Paint::InkStrip));
            sheet.put(
                &glyph,
                i as u32 % 10 * step + (4.0 * scale) as u32,
                i as u32 / 10 * step + (4.0 * scale) as u32,
            );
        }
        sheet.0.save(folder.join(format!("glyphs-{scale}x.png")))?;
    }
    println!("glyphs: {}", names.join(" "));

    let mut sheet = Sheet::new(800, 480, face);
    for (row, scale) in [1.0_f32, 1.5, 2.0].into_iter().enumerate() {
        for (i, part) in [
            Part::Temporary,
            Part::Ledge,
            Part::FramePreview,
            Part::ScrollTrack,
            Part::DeskPlan,
        ]
        .into_iter()
        .enumerate()
        {
            let surface = look.surface(part, State::Rest);
            let (x, y) = (i as u32 * 160 + 4, row as u32 * 160 + 4);
            sheet.square(x, y, 152, 152, surface.fill.at(0.5));
            let Some(tile) = surface.pattern.tile(scale) else {
                continue;
            };
            for across in 0..152 / tile.width {
                for down in 0..152 / tile.height {
                    sheet.put(&tile, x + across * tile.width, y + down * tile.height);
                }
            }
        }
    }
    sheet.0.save(folder.join("patterns.png"))?;

    for name in WALLPAPERS {
        let picture = place
            .wallpaper(name, 1440, 900)
            .ok_or("a wallpaper that can't be drawn")?;
        let mut sheet = Sheet::new(1440, 900, desk);
        sheet.put(&picture, 0, 0);
        sheet.0.save(folder.join(format!("wallpaper-{name}.png")))?;
    }
    Ok(())
}
