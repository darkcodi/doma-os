//! Draws the screen that asks for the passphrase of the disk, and the boot menu of an image, from Doma's own logo, colors and
//! font. It runs while Doma is built, and nix/splash/default.nix says when.
//!
//! ```text
//! doma-splash theme ASSETS SCRIPT OUT                       What is the same on every computer
//! doma-splash words ASSETS OUT COMPUTER LAYOUT VARIANT RULES   The two lines that are not: its name, and its keyboard
//! doma-splash menu ASSETS OUT                               A theme for GRUB
//! ```
//!
//! ASSETS is crates/look/assets, or a folder with the few files of it that are needed.

mod assets;
mod letters;
mod logo;
mod menu;
mod pen;
mod theme;
mod words;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use assets::Assets;
use pen::Pen;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let done = match arguments[..] {
        ["theme", assets, script, out] => {
            theme::draw(assets.as_ref(), script.as_ref(), out.as_ref())
        }
        ["words", assets, out, computer, layout, variant, rules] => {
            let keyboard = words::Keyboard::find(layout, variant, rules.as_ref());
            keyboard.and_then(|keyboard| {
                words::draw(assets.as_ref(), out.as_ref(), computer, &keyboard)
            })
        }
        ["menu", assets, out] => menu::draw(assets.as_ref(), out.as_ref()),
        _ => {
            eprintln!("doma-splash theme|words|menu ASSETS …");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("The pictures can't be drawn: {e}.");
            ExitCode::FAILURE
        }
    }
}

/// How large things are, in hundredths. doma.script takes the one that suits the display.
const SIZES: [u32; 9] = [100, 125, 150, 175, 200, 225, 250, 275, 300];

/// Draws the same picture in every size.
struct Everywhere<'a> {
    assets: &'a Assets,
    out: PathBuf,
}

impl<'a> Everywhere<'a> {
    fn new(assets: &'a Assets, out: &Path) -> Self {
        Everywhere {
            assets,
            out: out.into(),
        }
    }

    fn draw(&self, name: &str, size: (i32, i32), draw: impl Fn(&mut Pen)) -> Result {
        for hundredths in SIZES {
            let mut pen = Pen::new(self.assets, size, f64::from(hundredths) / 100.0);
            draw(&mut pen);
            pen.save(&self.out.join(format!("{hundredths}/{name}.png")))?;
        }
        Ok(())
    }

    /// A line of 14 pixels. Its letters stand on the eleventh.
    fn line(&self, name: &str, width: i32, text: &str, color: &str, style: pen::Style) -> Result {
        self.draw(name, (width, 14), |pen| pen.text(1, 11, text, color, style))
    }
}
