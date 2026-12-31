//! Doma's menu with the versions, which shows before any system runs (`crates/boot-menu`). All that there is of it for a test is
//! a picture, and the only thing that it hears is the keyboard.

use crate::boots::{PATIENCE, started_after};
use crate::picture::{Color, Picture};
use crate::run::{fact, machine, wait_until};
use crate::updates::all_marked_good;
use std::thread::sleep;
use std::time::Duration;

const DESK: Color = [0x3a, 0x6e, 0xa5];
const FACE: Color = [0xd4, 0xd0, 0xc8];
const BLACK: Color = [0; 3];

/// What is on the display, by a few places that only one of them has in this color. The size is in hundredths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    /// The dialog with the houses at night. The splash has the same.
    Houses(usize),
    /// The menu, below the houses.
    Menu(usize),
    /// White or grey letters on black.
    Text,
    Black,
    Other,
}

pub fn display(picture: &Picture) -> Shows {
    let (width, height) = (picture.width, picture.height);
    if width < 1280 || height < 800 {
        return Shows::Other;
    }
    let low = height - 80;
    let ground = (picture.at(4, low), picture.at(width - 5, low));
    if ground == (BLACK, BLACK) {
        return if picture.bytes.iter().all(|&byte| byte == 0) {
            Shows::Black
        } else {
            Shows::Text
        };
    }
    if ground != (DESK, DESK) {
        return Shows::Other;
    }
    // Two places at the left edge: near the end of the dialog, and near that of the menu, which begins at the same height.
    for size in [150, 100] {
        let left = (width - 404 * size / 100).div_ceil(2);
        let top = (height - 279 * size / 100).div_ceil(2);
        let at = |down: usize| picture.at(left + 9 * size / 100, top + down * size / 100);
        match (at(259), at(372)) {
            (_, FACE) => return Shows::Menu(size),
            (FACE, _) => return Shows::Houses(size),
            _ => {}
        }
    }
    Shows::Other
}

/// Waits until this is on the display.
pub fn wait_for(wanted: Shows) {
    let mut last = None;
    wait_until(PATIENCE, &format!("{wanted:?} doesn't show"), || {
        let Some(picture) = machine().try_pixels() else {
            return false;
        };
        let now = display(&picture);
        if Some(now) != last {
            // The firmware gives us one second to press Space. Printing the picture counts all its colors first.
            machine().log(&format!(
                "the display shows {now:?}, {} x {} pixels",
                picture.width, picture.height
            ));
            last = Some(now);
        }
        now == wanted
    });
}

/// Restarts, up to the moment in which the firmware begins. The last picture stays until then, and it can be the one that a
/// test waits for.
pub fn restart_into_the_firmware() {
    machine().send_command("sync; systemctl --no-block reboot");
    wait_until(PATIENCE, "the computer doesn't restart", || {
        let picture = machine().try_pixels();
        picture.is_some_and(|picture| matches!(display(&picture), Shows::Black | Shows::Text))
    });
}

/// Keeps a picture, once the firmware has drawn all of it.
pub fn settled(name: &str) {
    machine().save(&settled_picture(), name);
}

/// Waits for the same picture twice, leaving the test to save it when it has time.
pub fn settled_picture() -> Picture {
    let mut before = machine().pixels();
    wait_until(PATIENCE, "the picture doesn't come to rest", || {
        sleep(Duration::from_millis(100));
        let now = machine().pixels();
        let rests = now == before;
        before = now;
        rests
    });
    before
}

/// The first start of a computer whose menu goes wrong as `trouble` says (`crates/boot-menu/src/firmware.rs`). `install` is a fact
/// from Nix. From the next start on, the firmware begins with that menu.
pub fn has_a_menu_with(trouble: &str) {
    machine().start_and_let_it_restart();
    started_after(1);
    all_marked_good();
    // The disk was made without a firmware.
    machine().succeed(format!(
        "bootctl install && {} && echo {trouble} > /boot/EFI/doma/trouble",
        fact("install")
    ));
}

/// What the menu has written down about itself, such as `stuck 0 last nixos-….conf`.
pub fn menu_state() -> String {
    let state = machine().succeed("cat /boot/EFI/doma/state");
    state.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the firmware has on its list, in its order.
pub fn firmware() -> Vec<String> {
    let list = machine().succeed("efibootmgr");
    let line = |begin: &str| list.lines().find_map(|line| line.strip_prefix(begin));
    let order = line("BootOrder: ").unwrap_or_default();
    order
        .split(',')
        .filter_map(|number| line(&format!("Boot{number}* ")))
        .map(|entry| entry.split('\t').next().unwrap_or_default().into())
        .collect()
}

/// The number of the commit that somebody has chosen in the menu before this start, for the system.
pub fn chosen_commit() -> Option<String> {
    let variable = "/sys/firmware/efi/efivars/DomaVersion-6f0e5b1c-5a0d-4f6b-9d1e-3c2b7a8e4d10";
    let said = machine().succeed(format!(
        "[ ! -e {variable} ] || {{ echo is; tail -c +5 {variable}; }}"
    ));
    said.strip_prefix("is\n").map(|number| number.trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display with a dialog of this height in it, at this size.
    fn with_a_dialog(width: usize, height: usize, tall: usize, size: usize) -> Picture {
        let left = (width - 404 * size / 100).div_ceil(2);
        let top = (height - 279 * size / 100).div_ceil(2);
        let (across, down) = (left..left + 404 * size / 100, top..top + tall * size / 100);
        let bytes = (0..width * height).flat_map(|place| {
            match across.contains(&(place % width)) && down.contains(&(place / width)) {
                true => FACE,
                false => DESK,
            }
        });
        Picture {
            width,
            height,
            bytes: bytes.collect(),
        }
    }

    #[test]
    fn a_single_lit_pixel_distinguishes_text_from_black() {
        let mut picture = Picture {
            width: 1280,
            height: 800,
            bytes: vec![0; 1280 * 800 * 3],
        };
        assert_eq!(display(&picture), Shows::Black);
        *picture.bytes.last_mut().unwrap() = 1;
        assert_eq!(display(&picture), Shows::Text);
    }

    #[test]
    fn the_menu_is_known_on_a_small_and_on_a_large_display() {
        for (width, height, size) in [(1280, 800, 100), (1920, 1080, 100), (1920, 1080, 150)] {
            let shows = |tall| display(&with_a_dialog(width, height, tall, size));
            assert_eq!(shows(279), Shows::Houses(size));
            assert_eq!(shows(379), Shows::Menu(size));
            assert_eq!(shows(0), Shows::Other);
        }
    }
}
