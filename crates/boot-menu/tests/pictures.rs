//! Compares the menu with the screen for the passphrase, which comes after it. Each is drawn by a program of its own, and
//! nobody should see where one ends and the other begins.
//!
//! With `DOMA_PICTURES=/some/folder`, everything that the menu can show is there afterwards.

use doma_boot_menu::canvas::Kit;
use doma_boot_menu::entries::{Entry, sort};
use doma_boot_menu::menu::{Key, Menu};
use doma_boot_menu::names::Notes;
use doma_boot_menu::scale::SIZES;
use doma_boot_menu::screens::{self, Drawn};
use doma_boot_menu::trust::State;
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
        "version 1 2026-12-19 18:20 Harbor\nversion 2 2026-12-20 09:12 System update\n\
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

/// What the menu has written down at the last start.
fn last(version: u32, commit: Option<u32>) -> State {
    State {
        last: Some(format!("nixos-{version}.conf")),
        commit,
        ..State::default()
    }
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
        let drawn = screens::quiet(&kit, (4000, 3000), false);
        let mut pen = Pen::new(&assets, (404, 279), f64::from(size) / 100.0);
        let (ink, light, shadow) = (
            assets.color("ink"),
            assets.color("light"),
            assets.color("shadow"),
        );
        pen.dialog();
        pen.text(8, 17, "Doma", light, BOLD);
        pen.text(21, 163, "Starting Doma", ink, PLAIN);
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
    let has = |letter| kit.fonts[0].has(letter);
    save("quiet", &screens::quiet(&kit, display, true), display);

    let good = entries("");
    let mut menu = Menu::new(&good, 0, &last(9, None), &notes, has);
    menu.has_firmware = true;
    menu.room_for(screens::ROWS);
    save("menu", &screens::menu(&kit, display, &menu), display);
    menu.press(Key::PageDown);
    menu.press(Key::Tab);
    save(
        "menu-further",
        &screens::menu(&kit, display, &menu),
        display,
    );
    let broken = entries("+0-3");
    let mut menu = Menu::new(&broken, 1, &last(9, None), &notes, has);
    menu.room_for(screens::ROWS);
    assert!(menu.opens_by_itself());
    save(
        "menu-trouble",
        &screens::menu(&kit, display, &menu),
        display,
    );

    // The commits of three systems, with something that isn't one yet, and two systems from before.
    let commits = Notes::read(
        "version 1 2026-12-19 18:20 Harbor\nversion 2 2026-12-20 09:12 System update\nhere 0\n\
         commit 0 9 2026-12-27 10:12 Not committed yet\ncommit 57 9 2026-12-27 09:30 Add Blender\n\
         commit 56 9 2026-12-26 17:48 Warmer night light\ncommit 55 9 2026-12-26 14:05 Remote sign-in\n\
         commit 54 8 2026-12-26 10:15 Set up my animation tools, with Blender and a large tablet beside it\n\
         commit 53 8 2026-12-24 16:47 Kalender für Köln, Київ, Łódź\ncommit 52 3 2026-12-23 19:33 Another wallpaper\n",
    );
    let some = |newest: &str| -> Vec<Entry> {
        let all = entries(newest).into_iter();
        all.filter(|entry| matches!(entry.number(), Some(9 | 8 | 3 | 2 | 1)))
            .collect()
    };
    let mut menu = Menu::new(&some(""), 0, &last(9, Some(0)), &commits, has);
    menu.has_firmware = true;
    menu.room_for(screens::ROWS);
    save("commits", &screens::menu(&kit, display, &menu), display);
    let (plain, laptop) = (Kit::new(100), (1280, 800));
    save("commits-100", &screens::menu(&plain, laptop, &menu), laptop);
    menu.press(Key::End);
    menu.press(Key::Up);
    save(
        "commits-further",
        &screens::menu(&kit, display, &menu),
        display,
    );
    let words: Vec<&str> = menu.versions.iter().map(|one| &*one.words).collect();
    assert_eq!(
        (words.len(), words[0], words[7], words[8]),
        (9, "Not committed yet", "System update", "Harbor")
    );
    let mut menu = Menu::new(&some("+0-3"), 1, &last(9, Some(0)), &commits, has);
    menu.room_for(screens::ROWS);
    save(
        "commits-trouble",
        &screens::menu(&kit, display, &menu),
        display,
    );

    // In every size, on the smallest display it is taken for.
    for size in SIZES {
        let kit = Kit::new(size);
        let small = (640 * size as i32 / 100, 480 * size as i32 / 100);
        let drawn = screens::menu(&kit, small, &menu);
        assert!(drawn.left >= 0 && drawn.top >= 0, "{size}%");
        assert!(drawn.left + drawn.canvas.width <= small.0, "{size}%");
        assert!(drawn.top + drawn.canvas.height <= small.1, "{size}%");
        save(&format!("menu-{size}"), &drawn, small);
    }
}

/// Several versions of one day differ in nothing else.
#[test]
fn the_time_is_never_cut() {
    let lines: String = (1..=12)
        .map(|month| format!("version {month} 2026-{month:02}-28 20:48 Harbor\n"))
        .collect();
    let notes = Notes::read(&lines);
    for size in SIZES {
        let kit = Kit::new(size);
        for month in 1..=12 {
            let made = &notes.of(month).unwrap().made;
            assert_eq!(kit.cut(made, screens::MADE - 8), *made, "{size}%");
        }
    }
}

/// Names come from a repository that others may have written to.
#[test]
fn names_that_somebody_else_has_chosen() {
    let kit = Kit::new(150);
    let has = |letter| kit.fonts[0].has(letter);
    let names = [
        &"W".repeat(60_000),
        "\u{202e}gpj.exe\u{1b}[2J",
        "ブレンダーを追加",
        "🎉 Blender & ブレンダー",
        "",
        "scale 300",
        "e\u{301}te\u{301}",
        "\u{feff}\u{200b}",
        "“ ” didn’t start.",
    ];
    let lines: String = (1..)
        .zip(names)
        .map(|(number, name)| format!("version {number} 2026-12-20 09:12 {name}\n"))
        .collect();
    let notes = Notes::read(&lines);
    let mut menu = Menu::new(&entries("+0-3"), 8, &last(1, None), &notes, has);
    let shown: Vec<&str> = menu.versions.iter().map(|one| &*one.words).collect();
    assert_eq!(
        shown[..8],
        [
            "“ ” didn’t start.",
            "Version 8",
            "ete",
            "scale 300",
            "Version 5",
            "Blender & …",
            "Version 3",
            "gpj.exe [2J",
        ]
    );
    assert!(shown[8].chars().all(|letter| letter == 'W'));
    // A long name leaves room for the rest of the sentence.
    menu.seconds = Some(10);
    let said = kit.sentence(&menu.countdown().unwrap(), 362);
    assert!(
        said.starts_with("“WWW") && said.ends_with("W…” starts in 10 seconds."),
        "{said}"
    );
    assert!(kit.fonts[0].width(&said, 12, 150) <= kit.px(362), "{said}");
    menu.room_for(screens::ROWS);
    let display = (1920, 1080);
    save(
        "menu-hostile",
        &screens::menu(&kit, display, &menu),
        display,
    );
}
