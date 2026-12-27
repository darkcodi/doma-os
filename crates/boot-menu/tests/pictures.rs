//! Compares the menu with the screen for the passphrase, which comes after it. Each is drawn by a program of its own, and
//! nobody should see where one ends and the other begins.
//!
//! With `DOMA_PICTURES=/some/folder`, everything that the menu can show is there afterwards.

use doma_boot_menu::canvas::Kit;
use doma_boot_menu::entries::{Entry, sort};
use doma_boot_menu::menu::{Key, Menu};
use doma_boot_menu::names::{Look, Notes};
use doma_boot_menu::scale::SIZES;
use doma_boot_menu::screens::{self, Drawn};
use doma_splash::assets::Assets;
use doma_splash::pen::{BOLD, PLAIN, Pen};
use std::path::Path;

fn assets() -> Assets {
    Assets::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../look/assets")).unwrap()
}

fn save(name: &str, drawn: &Drawn, (width, height): (i32, i32)) {
    let Some(folder) = std::env::var_os("DOMA_PICTURES") else {
        return;
    };
    let ground = doma_boot_menu::colors::DESK;
    let canvas = &drawn.canvas;
    let picture = image::RgbImage::from_fn(width as u32, height as u32, |x, y| {
        let (x, y) = (x as i32 - drawn.left, y as i32 - drawn.top);
        let inside = (0..canvas.width).contains(&x) && (0..canvas.height).contains(&y);
        let color = if inside {
            canvas.pixels[(y * canvas.width + x) as usize]
        } else {
            ground
        };
        let [_, rest @ ..] = color.to_be_bytes();
        image::Rgb(rest)
    });
    picture
        .save(Path::new(&folder).join(format!("{name}.png")))
        .unwrap();
}

fn notes() -> Notes {
    Notes::read(
        "computer thinkpad\nversion 1 2026-12-19 18:20 Harbor\nversion 2 2026-12-20 09:12 System update\n\
         version 3 2026-12-21 21:40 Firefox and printing\nversion 4 2026-12-22 08:05 Terminal\n\
         version 5 2026-12-23 19:33 Set up my animation tools, with Blender and a large tablet beside it\n\
         version 6 2026-12-24 11:02 Warmer night light\nversion 7 2026-12-24 16:47 Kalender für Köln, Київ, Łódź\n\
         version 8 2026-12-26 10:15 System update\nversion 9 2026-12-26 14:05 Remote sign-in\n",
    )
}

fn entries(newest: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = (1..10)
        .map(|number| {
            let tries = if number == 9 { newest } else { "" };
            let content = format!(
                "title Doma OS\nversion Generation {number} 26.11, built on 2026-12-26\nlinux /k\n"
            );
            Entry::read(&format!("nixos-{number}{tries}.conf"), &content).unwrap()
        })
        .collect();
    sort(&mut entries);
    entries
}

/// The largest difference of a color between two pictures, and how many pixels have one of more than 40.
fn difference(ours: &[u32], theirs: &[u8]) -> (u8, usize) {
    let mut most = 0;
    let mut many = 0;
    for (ours, theirs) in ours.iter().zip(theirs.as_chunks::<4>().0) {
        let [_, ours @ ..] = ours.to_be_bytes();
        let far = (0..3).map(|i| ours[i].abs_diff(theirs[i])).max().unwrap();
        most = most.max(far);
        many += usize::from(far > 40);
    }
    (most, many)
}

#[test]
fn the_dialog_is_the_one_of_the_splash() {
    let assets = assets();
    for size in SIZES {
        let kit = Kit::new(size);
        let drawn = screens::quiet(&kit, (4000, 3000), &Notes::read("computer thinkpad"), false);
        let mut pen = Pen::new(&assets, (404, 279), f64::from(size) / 100.0);
        let (ink, light, shadow) = (
            assets.color("ink"),
            assets.color("light"),
            assets.color("shadow"),
        );
        pen.dialog();
        pen.text(8, 17, "Doma", light, BOLD);
        pen.text(21, 163, "Starting Doma", ink, PLAIN);
        pen.text(21, 207, "Computer", ink, PLAIN);
        pen.text(97, 207, "thinkpad", ink, PLAIN);
        pen.fill([20, 227, 364, 1], shadow);
        pen.fill([20, 228, 364, 1], light);
        let picture = pen.picture().unwrap();
        let canvas = &drawn.canvas;
        assert_eq!(
            (canvas.width, canvas.height),
            (picture.width() as i32, picture.height() as i32)
        );
        // The banner and its line are pictures.
        let parts = [
            0..kit.px(23) * canvas.width,
            kit.px(119) * canvas.width..canvas.height * canvas.width,
        ];
        for part in parts {
            let part = part.start as usize..part.end as usize;
            let bytes = part.start * 4..part.end * 4;
            let (most, many) = difference(&canvas.pixels[part], &picture.data()[bytes]);
            if size % 100 == 0 {
                assert!(most <= 2, "{size}%: a color is {most} away");
            } else {
                // Two programs that draw smooth letters never agree on every pixel.
                assert!(
                    many <= 30,
                    "{size}%: {many} pixels are different, by up to {most}"
                );
            }
        }
    }
}

#[test]
fn everything_fits() {
    let display = (1920, 1080);
    let kit = Kit::new(150);
    let notes = notes();
    save(
        "quiet",
        &screens::quiet(&kit, display, &notes, true),
        display,
    );
    for (name, look) in [
        ("window", Look::Window),
        ("whole", Look::Whole),
        ("houses", Look::Houses),
    ] {
        let good = entries("");
        let mut menu = Menu::new(&good, 0, Some("nixos-9.conf"), &notes);
        menu.has_firmware = true;
        menu.room_for(screens::rows(look, &kit, display));
        save(name, &screens::menu(look, &kit, display, &menu), display);
        menu.press(Key::PageDown);
        menu.press(Key::Tab);
        save(
            &format!("{name}-further"),
            &screens::menu(look, &kit, display, &menu),
            display,
        );
        let broken = entries("+0-3");
        let mut menu = Menu::new(&broken, 1, Some("nixos-9.conf"), &notes);
        menu.room_for(screens::rows(look, &kit, display));
        assert!(menu.opens_by_itself());
        save(
            &format!("{name}-trouble"),
            &screens::menu(look, &kit, display, &menu),
            display,
        );

        // In every size, on the smallest display it is taken for.
        for size in SIZES {
            let kit = Kit::new(size);
            let small = (640 * size as i32 / 100, 480 * size as i32 / 100);
            menu.room_for(screens::rows(look, &kit, small));
            let drawn = screens::menu(look, &kit, small, &menu);
            assert!(drawn.left >= 0 && drawn.top >= 0, "{name} at {size}%");
            assert!(
                drawn.left + drawn.canvas.width <= small.0,
                "{name} at {size}%"
            );
            assert!(
                drawn.top + drawn.canvas.height <= small.1,
                "{name} at {size}%"
            );
            save(&format!("{name}-{size}"), &drawn, small);
        }
    }
}
