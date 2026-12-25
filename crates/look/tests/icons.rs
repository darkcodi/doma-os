//! Icons, glyphs and wallpapers: all there, drawn sharply at every size, kept and forgotten.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;

use doma_look::{
    Color, IconState, Icons, Light, Look, LookPlace, Paint, Picture, WALLPAPERS, glyph_names,
    icon_names,
};

const PLACE: LookPlace = LookPlace::built_in();
const SIZES: [f32; 7] = [16.0, 20.0, 24.0, 32.0, 40.0, 48.0, 64.0];
const TEMPORARY: IconState = IconState {
    temporary: true,
    light: Light::Normal,
};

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
    let there: BTreeSet<&str> = icon_names().collect();
    let look = Look::built_in();
    let wanted = "folder folder-open file text document table slides pdf image video audio code toml key archive \
        model font web mail calendar book program disk-image bundle home disk trash trash-full network doma files \
        settings software updates history share editor viewer terminal git window search notifications installer wifi \
        bluetooth displays appearance shortcuts services storage computers display laptop computer drive usb sd-card \
        disc phone tablet headphones speaker microphone keyboard mouse gamepad printer camera battery warn error info \
        question lock restart shutdown sleep sign-out sum person app package about changes cleared preview sound";
    for name in wanted.split_whitespace() {
        let shown = look.icon.same.get(name).map_or(name, String::as_str);
        assert!(there.contains(shown), "no icon for {name}");
    }
    for (other, name) in &look.icon.same {
        assert!(
            there.contains(name.as_str()),
            "{other} is the same as {name}, which doesn't exist"
        );
        assert!(
            !there.contains(other.as_str()),
            "{other} has a drawing of its own that nobody sees"
        );
    }
}

#[test]
fn every_icon_can_be_drawn_at_every_size() {
    let mut icons = icons();
    for name in icon_names() {
        for scale in [1.0, 1.5, 2.0] {
            for size in SIZES {
                for state in [IconState::default(), TEMPORARY] {
                    let picture = icons.icon(name, size, scale, state);
                    let pixels = (size * scale).round() as u32;
                    assert_eq!((picture.width, picture.height), (pixels, pixels));
                    let covered = covered(&picture);
                    assert!(
                        (0.15..0.95).contains(&covered),
                        "{name} at {size} × {scale}: {covered}"
                    );
                    // The colors are never brighter than the opacity they were multiplied with.
                    assert!(
                        picture
                            .pixels
                            .iter()
                            .all(|p| p[..3].iter().all(|c| *c <= p[3])),
                        "{name}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_unknown_icon_is_an_unknown_file() {
    let mut icons = icons();
    let file = icons.icon("file", 32.0, 1.0, IconState::default());
    assert_eq!(
        icons.icon("no-such-thing", 32.0, 1.0, IconState::default()),
        file
    );
    // A name comes from a program, but it must not lead out of the folder by accident either.
    assert_eq!(icons.icon("", 32.0, 1.0, IconState::default()), file);
    assert_eq!(
        covered(&icons.glyph("no-such-thing", 14.0, 1.0, Color::new(0, 0, 0, 255))),
        0.0
    );
}

#[test]
fn small_icons_have_no_shadow_and_a_wider_outline() {
    let mut icons = icons();
    // The house ends at 29.5 of 32 units, its shadow goes to the edge.
    let edge = |p: &Picture| {
        (0..p.height)
            .map(|y| p.pixel(p.width - 1, y)[3] as u32)
            .sum::<u32>()
    };
    assert_eq!(
        edge(&icons.icon("home", 24.0, 2.0, IconState::default())),
        0
    );
    assert!(edge(&icons.icon("home", 32.0, 2.0, IconState::default())) > 0);
    assert_eq!(edge(&icons.icon("home", 32.0, 2.0, TEMPORARY)), 0);
    // In both, the shape is 128 pixels wide, so more dark means a wider outline.
    let dark = |p: &Picture| {
        p.pixels
            .iter()
            .filter(|p| p[3] == 255 && p[0] < 50 && p[1] < 50)
            .count()
    };
    let (small, large) = (
        icons.icon("home", 16.0, 8.0, IconState::default()),
        icons.icon("home", 64.0, 2.0, IconState::default()),
    );
    assert!(
        dark(&small) > dark(&large) * 5 / 4,
        "{} {}",
        dark(&small),
        dark(&large)
    );
}

#[test]
fn the_logo_has_windows_only_where_they_can_be_seen() {
    let mut icons = icons();
    let mut has = |size: f32, color: [i32; 3]| {
        let picture = icons.icon("doma", size, 2.0, IconState::default());
        picture
            .pixels
            .iter()
            .any(|p| p[3] == 255 && (0..3).all(|i| (p[i] as i32 - color[i]).abs() < 8))
    };
    for size in [16.0, 20.0, 24.0, 32.0, 64.0] {
        for (house, front) in [
            ("blue", [0x4a, 0x84, 0xbd]),
            ("yellow", [0xff, 0xc8, 0x1f]),
            ("red", [0xd9, 0x55, 0x3a]),
        ] {
            assert!(has(size, front), "no {house} house at {size}");
        }
        assert_eq!(has(size, [0xff, 0xf3, 0xc4]), size >= 32.0, "at {size}");
    }
}

#[test]
fn folders_and_files_are_sharp_in_a_list() {
    let mut icons = icons();
    for name in [
        "folder",
        "folder-open",
        "file",
        "text",
        "image",
        "toml",
        "key",
        "pdf",
    ] {
        for state in [IconState::default(), TEMPORARY] {
            let picture = icons.icon(name, 16.0, 1.0, state);
            assert!(
                picture.pixels.iter().all(|p| matches!(p[3], 0 | 255)),
                "{name} is blurred"
            );
        }
    }
}

#[test]
fn what_will_not_last_looks_pale() {
    let mut icons = icons();
    let color = |p: &Picture| {
        let far = |p: &[u8; 4]| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
        p.pixels.iter().map(|p| far(p) as u32).sum::<u32>()
    };
    for name in icon_names().filter(|n| !n.ends_with("-temporary")) {
        let (stays, goes) = (
            icons.icon(name, 32.0, 1.0, IconState::default()),
            icons.icon(name, 32.0, 1.0, TEMPORARY),
        );
        assert!(stays != goes && color(&goes) <= color(&stays), "{name}");
    }
}

#[test]
fn selected_icons_are_darker() {
    let mut icons = icons();
    let mut brightness = |light| {
        let picture = icons.icon(
            "folder",
            32.0,
            1.0,
            IconState {
                light,
                temporary: false,
            },
        );
        picture.pixels.iter().map(|p| p[0] as f32).sum::<f32>()
    };
    let (normal, selected, on_desk) = (
        brightness(Light::Normal),
        brightness(Light::Selected),
        brightness(Light::SelectedOnDesk),
    );
    assert!((selected / normal - 0.72).abs() < 0.01 && (on_desk / normal - 0.75).abs() < 0.01);
}

#[test]
fn glyphs_have_the_color_and_the_shape_they_are_asked_for() {
    let mut icons = icons();
    let ink = Look::built_in().color(Paint::InkStrip);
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
            assert!(covered(&glyph) > 0.05, "{name}");
            if name != "grip" {
                let mut solid = glyph.pixels.iter().filter(|p| p[3] == 255);
                assert!(
                    solid.all(|p| *p == ink.to_array()),
                    "{name} isn't in one color"
                );
            }
        }
    }
    let half = icons.glyph("stop", 14.0, 1.0, Color::new(255, 0, 0, 128));
    assert_eq!(half.pixel(7, 7), [128, 0, 0, 128]);
}

#[test]
fn an_icon_is_drawn_once_and_memory_goes_back() {
    let mut icons = icons();
    let first = icons.icon("home", 48.0, 2.0, IconState::default());
    assert!(Arc::ptr_eq(
        &first,
        &icons.icon("home", 48.0, 2.0, IconState::default())
    ));
    let gone = Arc::downgrade(&first);
    drop(first);
    // One that is asked for all the time stays, whatever else is drawn.
    let used = icons.icon("trash", 16.0, 2.0, IconState::default());
    for size in 100..200 {
        icons.icon("disk", size as f32, 1.0, IconState::default());
        let same = icons.icon("trash", 16.0, 2.0, IconState::default());
        assert!(Arc::ptr_eq(&used, &same));
    }
    assert!(
        gone.upgrade().is_none(),
        "an icon nobody uses is still in memory"
    );
}

#[test]
fn pictures_repeat() {
    for name in icon_names() {
        let draw = || icons().icon(name, 48.0, 1.5, IconState::default());
        assert_eq!(draw(), draw());
    }
}

#[test]
fn a_drawing_in_the_folder_wins() {
    let folder = tempfile::tempdir().expect("a folder");
    fs::create_dir_all(folder.path().join("icons")).expect("a folder");
    let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#f00"/></svg>"##;
    fs::write(folder.path().join("icons/home.svg"), red).expect("written");
    let mut icons = Icons::new(Look::built_in(), &LookPlace::folder(folder.path()));
    let home = icons.icon("home", 32.0, 1.0, IconState::default());
    assert!(home.pixels.iter().all(|p| *p == [255, 0, 0, 255]));
    // Everything else comes from the program, also when a file is broken.
    fs::write(folder.path().join("icons/disk.svg"), "<svg").expect("written");
    assert!(covered(&icons.icon("trash", 32.0, 1.0, IconState::default())) > 0.2);
    assert_eq!(
        icons.icon("disk", 32.0, 1.0, IconState::default()),
        icons.icon("file", 32.0, 1.0, IconState::default())
    );
}

#[test]
fn wallpapers_fill_any_screen() {
    for name in WALLPAPERS {
        for (width, height) in [(1440, 900), (1920, 1080), (640, 270), (400, 640)] {
            let picture = PLACE.wallpaper(name, width, height).expect("a wallpaper");
            assert_eq!((picture.width, picture.height), (width, height));
            assert!(
                picture.pixels.iter().all(|p| p[3] == 255),
                "{name} at {width} × {height} has holes"
            );
        }
    }
    assert!(PLACE.wallpaper("nothing", 100, 100).is_none());
    assert!(PLACE.wallpaper("default", 0, 100).is_none());
}
