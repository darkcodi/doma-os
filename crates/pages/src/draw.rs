//! A page as a picture, for the print window.

use crate::Page;
use doma_toolkit::{Picture, Size, resize};
use vello_cpu::{
    Glyph, PixmapMut, RasterizerSettings, RenderContext, RenderSettings, Resources, TargetInit,
    color::{AlphaColor, Srgb},
    kurbo::Affine,
};

/// The page in exactly this size. Without colors if the printer gets none.
pub fn draw(page: &Page, width: u32, height: u32, without_colors: bool) -> Picture {
    let (width, height) = (width.clamp(1, 4096), height.clamp(1, 4096));
    let mut pixels = vec![[255u8; 4]; (width * height) as usize];
    let by = width as f32 / page.width;
    if let Some((picture, place)) = &page.picture {
        let at = |length: f32| (length * by).round() as i32;
        let size = Size::new(at(place.width).max(1), at(place.height).max(1));
        let small = resize(picture, size);
        let (left, top) = (at(place.left), at(place.top));
        for y in 0..small.height {
            for x in 0..small.width {
                let (to_x, to_y) = (left + x as i32, top + y as i32);
                if (0..width as i32).contains(&to_x) && (0..height as i32).contains(&to_y) {
                    let [red, green, blue, opacity] = small.pixel(x, y);
                    let white = 255 - opacity;
                    let on_white = |part: u8| part.saturating_add(white);
                    pixels[(to_y as u32 * width + to_x as u32) as usize] =
                        [on_white(red), on_white(green), on_white(blue), 255];
                }
            }
        }
    }
    if !page.runs.is_empty() {
        write(page, by, (width as u16, height as u16), &mut pixels);
    }
    if without_colors {
        for pixel in &mut pixels {
            let [red, green, blue, _] = pixel.map(u32::from);
            let gray = ((red * 299 + green * 587 + blue * 114 + 500) / 1000) as u8;
            *pixel = [gray, gray, gray, 255];
        }
    }
    Picture {
        width,
        height,
        pixels: pixels.into(),
    }
}

fn write(page: &Page, by: f32, (width, height): (u16, u16), pixels: &mut [[u8; 4]]) {
    let settings = RenderSettings {
        num_threads: 0,
        ..RenderSettings::default()
    };
    let mut context = RenderContext::new_with(width, height, settings);
    let mut resources = Resources::new();
    context.set_transform(Affine::IDENTITY);
    context.set_paint(AlphaColor::<Srgb>::BLACK);
    for run in &page.runs {
        let letters = run.letters.iter().map(|letter| Glyph {
            id: letter.glyph,
            x: letter.x * by,
            y: letter.y * by,
        });
        let _ = context
            .glyph_run(&mut resources, &run.font)
            .font_size(run.size * by)
            .hint(false)
            .normalized_coords(bytemuck::cast_slice(&run.coords))
            .fill_glyphs(letters);
    }
    context.flush();
    if let Some(target) = PixmapMut::new(width, height, pixels.as_flattened_mut()) {
        let onto = RasterizerSettings {
            target_init: TargetInit::SrcOver,
            ..RasterizerSettings::default()
        };
        context.render_with(target, &mut resources, onto);
    }
}
