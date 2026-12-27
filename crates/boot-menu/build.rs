//! Puts the colors, letters and pictures together that the menu is drawn with. They come from `crates/look/assets`, through
//! the same program that draws the screen for the passphrase.

use doma_splash::assets::Assets;
use doma_splash::{Result, SIZES, firmware};
use std::fmt::Write;
use std::path::Path;

fn main() -> Result {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../look/assets");
    let out = std::env::var("OUT_DIR")?;
    let out = Path::new(&out);
    for part in [
        "look.toml",
        "icons/64/doma.svg",
        "icons/32/doma.svg",
        "icons/16/warning.svg",
        "fonts/tahoma.ttf",
        "fonts/tahomabd.ttf",
    ] {
        println!("cargo::rerun-if-changed={}", assets.join(part).display());
    }
    let assets = Assets::read(&assets)?;

    let mut colors = String::new();
    for name in COLORS {
        let color = assets.color(name).trim_start_matches('#');
        let constant = name.replace('-', "_").to_uppercase();
        writeln!(colors, "pub const {constant}: u32 = 0x{color};")?;
    }
    std::fs::write(out.join("colors.rs"), colors)?;

    let pack = |bytes: &[u8]| miniz_oxide::deflate::compress_to_vec(bytes, 9);
    let mut letters = Vec::new();
    for bold in [false, true] {
        letters.extend(firmware::letters(&assets, bold));
    }
    std::fs::write(out.join("letters"), pack(&letters))?;
    for size in SIZES {
        let mut pictures = Vec::new();
        for (width, height, pixels) in firmware::pictures(&assets, size)? {
            pictures.extend((width as u16).to_le_bytes());
            pictures.extend((height as u16).to_le_bytes());
            pictures.extend(pixels);
        }
        std::fs::write(out.join(format!("pictures-{size}")), pack(&pictures))?;
    }
    Ok(())
}

/// The colors of look.toml that the menu has.
const COLORS: [&str; 14] = [
    "dark",
    "desk",
    "doc",
    "face",
    "ink",
    "ink-off",
    "ink-soft",
    "light",
    "select",
    "select-ink",
    "shadow",
    "title-from",
    "title-ink",
    "title-to",
];
