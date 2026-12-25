//! Writes the wallpapers that come with Doma as JPEG files, large enough for every display so far:
//!
//! ```sh
//! cargo run --release -p doma-look --example wallpapers -- share/doma/wallpapers
//! ```
//!
//! A profile holds its wallpaper as a file, so that it goes along when somebody shares it.

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;

use doma_look::{LookPlace, WALLPAPERS};
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

/// As wide as the largest display Doma is made for, in the shape of the drawings.
const SIZE: (u32, u32) = (5120, 3200);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("name a folder for the wallpapers")?,
    );
    std::fs::create_dir_all(&folder)?;
    for name in WALLPAPERS {
        let picture = LookPlace::find()
            .wallpaper(name, SIZE.0, SIZE.1)
            .ok_or("a wallpaper that can't be drawn")?;
        let rgb: Vec<u8> = picture
            .pixels
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let file = folder.join(format!("{name}.jpg"));
        let out = BufWriter::new(File::create(&file)?);
        JpegEncoder::new_with_quality(out, 92).write_image(
            &rgb,
            SIZE.0,
            SIZE.1,
            ExtendedColorType::Rgb8,
        )?;
        println!("{}", file.display());
    }
    Ok(())
}
