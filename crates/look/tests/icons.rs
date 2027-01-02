//! Icons, glyphs and wallpapers: all there, drawn sharply at every size, kept and forgotten.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;

use doma_look::{
    Color, IconState, Icons, Light, Look, LookPlace, Picture, WALLPAPERS, glyph_names, icon_names,
    tool_icon_names,
};

const PLACE: LookPlace = LookPlace::built_in();
const NORMAL: IconState = IconState {
    temporary: false,
    light: Light::Normal,
};
const TEMPORARY: IconState = IconState {
    temporary: true,
    light: Light::Normal,
};
const STATES: [IconState; 4] = [
    NORMAL,
    TEMPORARY,
    IconState {
        temporary: false,
        light: Light::Selected,
    },
    IconState {
        temporary: false,
        light: Light::Off,
    },
];

fn icons() -> Icons {
    Icons::new(Look::built_in(), &PLACE)
}

/// How much of a picture is covered, from 0 to 1.
fn covered(picture: &Picture) -> f32 {
    let sum: f32 = picture.pixels.iter().map(|p| p[3] as f32 / 255.0).sum();
    sum / picture.pixels.len() as f32
}

#[test]
fn there_is_an_icon_for_everything_the_apps_show() {
    let there: BTreeSet<&str> = icon_names().chain(tool_icon_names()).collect();
    let wanted = "folder folder-open projects downloads documents music pictures videos desktop home computer trash \
        trash-full explorer \
        file text note toml image video audio sheet table pdf document slides model archive key-file key font program \
        disk-image code web calendar builds mail mail-read mail-reply \
        usb sd-card disc drive disk storage laptop display displays phone tablet headphones speaker sound microphone \
        keyboard mouse gamepad printer print camera battery network internet maintenance computers \
        processor memory graphics \
        doma about app apps recent window software settings history updates changes search installer \
        wifi bluetooth time appearance shortcuts services git person lock shutdown restart sleep sign-out cleared package \
        info question warning warn error notifications sum \
        devices paint paint-free-select paint-select paint-eraser paint-fill paint-pick paint-pencil paint-brush paint-spray paint-text \
        paint-line paint-curve paint-box paint-polygon paint-ellipse paint-rounded graphics network-card controller system-device processor webcam fingerprint smart-card port unknown-device \
        browser firefox terminal editor viewer blender gimp libreoffice vlc obs thunderbird inkscape audacity signal \
        steam chromium krita kdenlive vscodium godot freecad keepassxc telegram mpv calibre \
        back forward up folders copy move delete undo views cut paste new-folder save \
        default-apps refresh show-desktop get push diff commit go eject \
        secured tray-build-hammer tray-build-level tray-wifi-0 tray-wifi-1 tray-wifi-2 tray-wifi-3 tray-wifi-none tray-wifi-connecting badge-no-internet \
        tray-wired tray-wired-off tray-bluetooth tray-muted tray-volume-1 tray-volume-2 tray-volume-3 \
        tray-sun-1 tray-sun-2 tray-sun-3 tray-moon-1 tray-moon-2 tray-moon-3 \
        tray-battery tray-battery-high tray-battery-half tray-battery-low \
        tray-battery-empty tray-battery-charging battery-empty tray-awake plug power tray-changes tray-screen tray-tailscale tailscale badge-exit badge-problem badge-warning badge-off \
        badge-link badge-link-beside properties scan minesweeper solitaire";
    let missing: Vec<_> = wanted
        .split_whitespace()
        .filter(|name| !there.contains(name))
        .collect();
    assert!(missing.is_empty(), "no icon for {missing:?}");
}

#[test]
fn every_icon_can_be_drawn_at_every_size() {
    let mut icons = icons();
    let unknown = icons.icon("file", 32.0, 1.0, NORMAL);
    for name in icon_names().chain(tool_icon_names()) {
        assert!(
            name == "file" || icons.icon(name, 32.0, 1.0, NORMAL) != unknown,
            "{name} has no drawing"
        );
        for (size, scale) in [
            (16.0, 1.0),
            (16.0, 1.5),
            (24.0, 1.0),
            (32.0, 2.0),
            (48.0, 1.25),
        ] {
            for state in STATES {
                let picture = icons.icon(name, size, scale, state);
                let pixels = (size * scale) as u32;
                assert_eq!((picture.width, picture.height), (pixels, pixels));
                let covered = covered(&picture);
                assert!(
                    (0.04..=1.0).contains(&covered),
                    "{name} at {size} × {scale}: {covered}"
                );
                // The colors are never brighter than the opacity they were multiplied with.
                let fits = |p: &[u8; 4]| p[..3].iter().all(|c| *c <= p[3]);
                assert!(picture.pixels.iter().all(fits), "{name}");
            }
        }
    }
}

#[test]
fn an_unknown_icon_is_an_unknown_file() {
    let mut icons = icons();
    let file = icons.icon("file", 32.0, 1.0, NORMAL);
    assert_eq!(icons.icon("no-such-thing", 32.0, 1.0, NORMAL), file);
    // A name comes from a program, but it must not lead out of the folder by accident either.
    assert_eq!(icons.icon("", 32.0, 1.0, NORMAL), file);
    assert_eq!(
        covered(&icons.glyph("no-such-thing", 14.0, 1.0, Color::new(0, 0, 0, 255))),
        0.0
    );
}

#[test]
fn small_icons_are_made_of_whole_pixels() {
    let mut icons = icons();
    for name in [
        "folder",
        "text",
        "doma",
        "back",
        "tray-wifi-3",
        "tray-build-level",
    ] {
        for state in STATES {
            let picture = icons.icon(name, 16.0, 1.0, state);
            let sharp = picture.pixels.iter().all(|p| matches!(p[3], 0 | 255));
            assert!(sharp || state.light == Light::Off, "{name} is blurred");
            // At twice the size, each pixel is a square of four.
            let twice = icons.icon(name, 16.0, 2.0, state);
            let same = |i: u32| twice.pixel(i % 32, i / 32) == picture.pixel(i % 32 / 2, i / 64);
            assert!((0..32 * 32).all(same), "{name} is uneven at twice the size");
        }
    }
    // A small icon has less in it than a large one, and isn't the large one made smaller.
    let small = icons.icon("computer", 16.0, 2.0, NORMAL);
    assert_ne!(small, icons.icon("computer", 32.0, 1.0, NORMAL));
}

#[test]
fn what_is_temporary_has_a_clock_at_the_lower_left() {
    let mut icons = icons();
    for (size, reach) in [(16.0, 10), (32.0, 13)] {
        let (stays, goes) = (
            icons.icon("folder", size, 1.0, NORMAL),
            icons.icon("folder", size, 1.0, TEMPORARY),
        );
        let changed: Vec<_> = (0..stays.width * stays.height)
            .map(|i| (i % stays.width, i / stays.width))
            .filter(|(x, y)| stays.pixel(*x, *y) != goes.pixel(*x, *y))
            .collect();
        assert!(changed.len() > 20);
        let inside = |(x, y): &(u32, u32)| *x < reach && *y >= stays.height - reach;
        assert!(changed.iter().all(inside), "at {size}");
    }
}

/// Rows and columns that a drawing covers: from where, and to where.
fn reach(picture: &Picture) -> [u32; 4] {
    let there = (0..picture.width * picture.height)
        .map(|i| (i % picture.width, i / picture.width))
        .filter(|(x, y)| picture.pixel(*x, *y)[3] > 0);
    there.fold([u32::MAX, u32::MAX, 0, 0], |[l, t, r, b], (x, y)| {
        [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]
    })
}

#[test]
fn the_arrow_of_a_link_is_in_the_corner_of_the_clock_or_beside_it() {
    let mut icons = icons();
    for (size, side, clock) in [(16.0, 8, 9), (24.0, 9, 9), (32.0, 11, 12), (48.0, 16, 18)] {
        let whole = size as u32;
        let mut at = |name| reach(&icons.icon(name, size, 1.0, NORMAL));
        assert_eq!(at("badge-link"), [0, whole - side, side, whole]);
        assert_eq!(
            at("badge-link-beside"),
            [whole - side, whole - side, whole, whole]
        );
        assert!(at("badge-clock")[2] <= clock + 1, "at {size}");
    }
}

#[test]
fn a_selected_icon_is_blue_and_one_that_is_off_is_grey() {
    let mut icons = icons();
    let selected = icons.icon("folder", 32.0, 1.0, STATES[2]);
    let solid = |p: &&[u8; 4]| p[3] == 255;
    assert!(selected.pixels.iter().filter(solid).all(|p| p[2] > p[0]));
    let off = icons.icon("folder", 16.0, 1.0, STATES[3]);
    assert!(off.pixels.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
}

#[test]
fn the_logo_has_windows_only_where_they_can_be_seen() {
    let mut icons = icons();
    let mut lit = |size: f32| {
        let picture = icons.icon("doma", size, 2.0, NORMAL);
        let near = |p: &[u8; 4]| (0..3).all(|i| p[i].abs_diff([0xff, 0xf3, 0xc4][i]) < 8);
        picture.pixels.iter().any(|p| p[3] == 255 && near(p))
    };
    assert!(!lit(24.0) && lit(32.0) && lit(64.0));
}

#[test]
fn glyphs_have_the_color_and_the_shape_they_are_asked_for() {
    let mut icons = icons();
    let ink = Color::new(10, 36, 106, 255);
    for name in glyph_names() {
        let (width, height) = icons.glyph_size(name).expect("a size");
        for scale in [1.0, 1.5, 2.0] {
            let glyph = icons.glyph(name, width, scale, ink);
            let whole = |size: f32| (size * scale).round() as u32;
            assert_eq!(
                (glyph.width, glyph.height),
                (whole(width), whole(height)),
                "{name}"
            );
            assert!(covered(&glyph) > 0.04, "{name}");
        }
    }
    let tick = icons.glyph("check", 7.0, 1.0, Color::new(255, 0, 0, 128));
    assert_eq!(tick.pixel(6, 0), [128, 0, 0, 128]);
    assert_eq!(tick.pixel(0, 0), [0; 4]);
}

#[test]
fn an_icon_is_drawn_once_and_memory_goes_back() {
    let mut icons = icons();
    let first = icons.icon("home", 48.0, 2.0, NORMAL);
    assert!(Arc::ptr_eq(&first, &icons.icon("home", 48.0, 2.0, NORMAL)));
    let gone = Arc::downgrade(&first);
    drop(first);
    // One that is asked for all the time stays, whatever else is drawn.
    let used = icons.icon("trash", 16.0, 2.0, NORMAL);
    for size in 100..200 {
        icons.icon("storage", size as f32, 1.0, NORMAL);
        let same = icons.icon("trash", 16.0, 2.0, NORMAL);
        assert!(Arc::ptr_eq(&used, &same));
    }
    assert!(
        gone.upgrade().is_none(),
        "an icon nobody uses is still in memory"
    );
}

#[test]
fn a_drawing_in_the_folder_wins() {
    let folder = tempfile::tempdir().expect("a folder");
    fs::create_dir_all(folder.path().join("icons/32")).expect("a folder");
    let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#f00"/></svg>"##;
    fs::write(folder.path().join("icons/32/home.svg"), red).expect("written");
    let mut icons = Icons::new(Look::built_in(), &LookPlace::folder(folder.path()));
    let home = icons.icon("home", 32.0, 1.0, NORMAL);
    assert!(home.pixels.iter().all(|p| *p == [255, 0, 0, 255]));
    // Everything else comes from the program, also when a file is broken.
    fs::write(folder.path().join("icons/32/storage.svg"), "<svg").expect("written");
    assert!(covered(&icons.icon("trash", 32.0, 1.0, NORMAL)) > 0.2);
    assert_eq!(
        icons.icon("storage", 32.0, 1.0, NORMAL),
        icons.icon("file", 32.0, 1.0, NORMAL)
    );
}

#[test]
fn wallpapers_fill_any_screen() {
    for name in WALLPAPERS {
        for (width, height) in [(1440, 900), (640, 270), (400, 640)] {
            let picture = PLACE.wallpaper(name, width, height).expect("a wallpaper");
            assert_eq!((picture.width, picture.height), (width, height));
            assert!(
                picture.pixels.iter().all(|p| p[3] == 255),
                "{name} at {width} × {height} has holes"
            );
        }
    }
    assert!(PLACE.wallpaper("nothing", 100, 100).is_none());
    assert!(PLACE.wallpaper("harbor", 0, 100).is_none());
}

/// The computer in System Properties. Its case is made of straight lines, and none of them is a mixture of two pixels.
#[test]
fn the_large_computer_is_sharp_at_every_scale() {
    let mut icons = icons();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let picture = icons.icon("computer", 112.0, scale, NORMAL);
        assert_eq!(picture.width, (112.0 * scale) as u32);
        let line: BTreeSet<[u8; 4]> = (0..picture.width)
            .map(|x| picture.pixel(x, picture.height / 3))
            .filter(|p| p[0] == 0x1f && p[3] == 255)
            .collect();
        assert_eq!(line, [[0x1f, 0x1d, 0x17, 255]].into(), "{scale}");
        let (left, top) = ((6.0 * scale) as u32, (4.0 * scale) as u32);
        let above = picture.pixel(left + 20, top - 1);
        assert_eq!(above, [0; 4], "nothing is above the case at {scale}");
        let edge = picture.pixel(left + 20, top + 1 - (scale == 1.0) as u32);
        assert_eq!(edge[3], 255, "{scale}");
    }
}
