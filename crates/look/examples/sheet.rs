//! Draws every icon, glyph and wallpaper at every size, to look at them side by side:
//!
//! ```sh
//! cargo run -p doma-look --example sheet -- /tmp/sheets
//! ```

use std::path::PathBuf;

use doma_look::{
    Color, IconState, Icons, Light, LookPlace, Picture, WALLPAPERS, glyph_names, icon_names,
    tool_icon_names,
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
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("name a folder for the pictures")?,
    );
    std::fs::create_dir_all(&folder)?;
    let place = LookPlace::find();
    let mut icons = Icons::new(&place.load().0, &place);
    let normal = IconState::default();
    let (white, face, black) = (
        Color::new(255, 255, 255, 255),
        Color::new(0xd4, 0xd0, 0xc8, 255),
        Color::new(0, 0, 0, 255),
    );

    let mut names: Vec<_> = icon_names().chain(tool_icon_names()).collect();
    names.sort_unstable();
    for scale in [1.0_f32, 1.5, 2.0] {
        // Every icon in one row, large and small, and what can be said about it: temporary, selected, off
        let (across, step) = (4, (104.0 * scale, 68.0 * scale));
        let states = [
            normal,
            IconState {
                temporary: true,
                ..normal
            },
            IconState {
                light: Light::Selected,
                ..normal
            },
            IconState {
                light: Light::Off,
                ..normal
            },
        ];
        for (page, names) in names.chunks(48).enumerate() {
            let rows = names.len().div_ceil(across) as f32;
            let width = (step.0 * 3.0 * across as f32) as u32;
            let mut sheet = Sheet::new(width, (step.1 * rows) as u32, white);
            for (i, name) in names.iter().enumerate() {
                let (x, y) = (
                    (i % across) as f32 * step.0 * 3.0,
                    (i / across) as f32 * step.1,
                );
                let mut put = |size: f32, state, (dx, dy): (f32, f32)| {
                    let picture = icons.icon(name, size, scale, state);
                    sheet.put(&picture, (x + dx * scale) as u32, (y + dy * scale) as u32);
                };
                put(64.0, normal, (2.0, 2.0));
                put(48.0, normal, (70.0, 2.0));
                put(24.0, normal, (122.0, 4.0));
                for (i, state) in states.into_iter().enumerate() {
                    put(32.0, state, (152.0 + 38.0 * i as f32, 2.0));
                    put(16.0, state, (160.0 + 38.0 * i as f32, 42.0));
                }
            }
            let file = format!("icons-{scale}x-{}.png", page + 1);
            sheet.0.save(folder.join(&file))?;
            println!("{file}: {}", names.join(" "));
        }
    }

    let names: Vec<_> = glyph_names().collect();
    for scale in [1.0_f32, 1.5, 2.0, 6.0] {
        let step = (20.0 * scale) as u32;
        let mut sheet = Sheet::new(step * 10, step * names.len().div_ceil(10) as u32, face);
        for (i, name) in names.iter().enumerate() {
            let (width, _) = icons.glyph_size(name).ok_or("a glyph without a size")?;
            let glyph = icons.glyph(name, width, scale, black);
            sheet.put(
                &glyph,
                i as u32 % 10 * step + (2.0 * scale) as u32,
                i as u32 / 10 * step + (2.0 * scale) as u32,
            );
        }
        sheet.0.save(folder.join(format!("glyphs-{scale}x.png")))?;
    }
    println!("glyphs: {}", names.join(" "));

    for name in WALLPAPERS {
        let picture = place
            .wallpaper(name, 1440, 900)
            .ok_or("a wallpaper that can't be drawn")?;
        let mut sheet = Sheet::new(1440, 900, white);
        sheet.put(&picture, 0, 0);
        sheet.0.save(folder.join(format!("wallpaper-{name}.png")))?;
    }
    Ok(())
}
