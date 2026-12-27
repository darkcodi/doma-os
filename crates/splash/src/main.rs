//! Draws the screen that asks for the passphrase of the disk, and the boot menu of an image, from Doma's own logo, colors and
//! font. It runs while Doma is built, and nix/splash/default.nix says when.
//!
//! ```text
//! doma-splash theme ASSETS SCRIPT STEPS OUT                    What is the same on every computer
//! doma-splash words ASSETS OUT COMPUTER LAYOUT VARIANT RULES   The two lines that are not: its name, and its keyboard
//! doma-splash menu ASSETS OUT                                  A theme for GRUB
//! ```
//!
//! ASSETS is crates/look/assets, or a folder with the few files of it that are needed.

use std::process::ExitCode;

use doma_splash::{menu, theme, words};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let done = match arguments[..] {
        ["theme", assets, script, steps, out] => theme::draw(
            assets.as_ref(),
            script.as_ref(),
            steps.as_ref(),
            out.as_ref(),
        ),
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
