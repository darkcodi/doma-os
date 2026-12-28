//! Draws everything with the look as it is, and looks at what counts. Otherwise a mistake would only show when a computer
//! starts.

use std::fs;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::Pixmap;

use crate::steps::Steps;
use crate::words::Keyboard;
use crate::{SIZES, menu, theme, words};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn assets() -> PathBuf {
    repository().join("crates/look/assets")
}

fn steps() -> PathBuf {
    repository().join("nix/splash/steps.toml")
}

/// How many colors a picture has.
fn colors(picture: &Pixmap) -> usize {
    let color = |pixel: &[u8]| u32::from_be_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
    let mut colors: Vec<u32> = picture.data().chunks(4).map(color).collect();
    colors.sort_unstable();
    colors.dedup();
    colors.len()
}

#[test]
fn the_script_finds_its_pictures_in_every_size() {
    let out = tempfile::tempdir().unwrap();
    let script = repository().join("nix/splash/doma.script");
    theme::draw(&assets(), &script, &steps(), out.path()).unwrap();
    let steps = Steps::read(&steps()).unwrap();
    let script = fs::read_to_string(out.path().join("doma.script")).unwrap();
    assert!(
        script.contains("Color(0.") && !script.contains("(@"),
        "the color of the ground"
    );

    // A sprite without a picture takes the global one of this name, and shows it in the corner.
    assert!(
        !script
            .lines()
            .any(|line| line.trim_start().starts_with("image ="))
    );

    let loads = script.split("load(\"").skip(1);
    let mut names: Vec<String> = loads
        .filter_map(|rest| Some(rest.split_once("\")")?.0.into()))
        .collect();
    assert!(names.len() > 12, "{names:?}");
    names.extend((0..8).map(|number| format!("lamp-{number}")));
    names.extend(["dialog", "shutting-down", "restarting"].map(String::from));
    for (kind, steps) in [("start", &steps.starting), ("down", &steps.going_down)] {
        for (number, step) in (1..).zip(steps) {
            let known = format!("begins[\"{}\"] = {number};", step.after);
            assert!(script.contains(&known), "{known}");
            names.push(format!("{kind}-{number}"));
        }
    }
    for name in names {
        for size in SIZES {
            let picture = Pixmap::load_png(out.path().join(format!("{size}/{name}.png")));
            let picture = picture.unwrap_or_else(|e| panic!("{name} at {size}%: {e}"));
            assert!(
                colors(&picture) > 1 || name == "caret",
                "{name} at {size}% is empty"
            );
        }
    }
    // The letters are pixel by pixel as on the desktop. Only between whole sizes they are smooth.
    let line = |size: u32| Pixmap::load_png(out.path().join(format!("{size}/ask.png"))).unwrap();
    assert_eq!([100, 200, 300].map(|size| colors(&line(size))), [2; 3]);
    assert!(colors(&line(150)) > 2);
}

#[test]
fn each_step_begins_with_a_unit_and_has_words_that_fit() {
    let steps = Steps::read(&steps()).unwrap();
    for steps in [steps.starting, steps.going_down] {
        let mut names: Vec<&str> = steps.iter().map(|step| &*step.after).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), steps.len(), "a unit begins two steps");
        for step in steps {
            let words = &step.words;
            // systemd says nothing about targets that people could read in time.
            assert!(!step.after.ends_with(".target"), "{words}");
            assert!((8..50).contains(&words.len()), "{words}");
            assert!(!words.ends_with(['.', '…']), "{words}");
            assert!(words.starts_with(|first: char| first.is_uppercase()));
        }
    }
}

#[test]
fn a_keyboard_has_the_name_of_its_variant() {
    let rules = tempfile::tempdir().unwrap();
    let list = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xkbConfigRegistry SYSTEM "xkb.dtd">
<xkbConfigRegistry version="1.1"><layoutList>
<layout><configItem><name>us</name><shortDescription>en</shortDescription><description>English (US)</description></configItem></layout>
<layout>
  <configItem><name>ch</name><shortDescription>de</shortDescription><description>German (Switzerland)</description></configItem>
  <variantList>
    <variant><configItem><name>fr</name><shortDescription>fr</shortDescription><description>French &amp; more</description></configItem></variant>
    <variant><configItem><name>legacy</name><description>German (legacy)</description></configItem></variant>
  </variantList>
</layout></layoutList></xkbConfigRegistry>"#;
    fs::write(rules.path().join("base.xml"), list).unwrap();
    let found = |layout, variant| Keyboard::find(layout, variant, rules.path()).unwrap();
    for (layout, variant, short, name) in [
        ("us", "", "en", "English (US)"),
        ("ch", "fr", "fr", "French & more"),
        ("ch", "legacy", "de", "German (legacy)"),
        ("ch", "unheard-of", "de", "German (Switzerland)"),
        ("xyz", "own", "xy", "xyz own"),
    ] {
        let (name, short) = (name.into(), short.into());
        assert_eq!(found(layout, variant), Keyboard { name, short });
    }

    let out = tempfile::tempdir().unwrap();
    words::draw(&assets(), out.path(), "studio", &found("ch", "fr")).unwrap();
    for (name, wide) in [("keyboard", 364), ("computer", 288)] {
        let picture = Pixmap::load_png(out.path().join(format!("200/{name}.png"))).unwrap();
        assert_eq!(picture.width(), 2 * wide, "{name}");
        assert!(colors(&picture) > 1, "{name} is empty");
    }
}

#[test]
fn the_boot_menu_has_its_files() {
    let out = tempfile::tempdir().unwrap();
    menu::draw(&assets(), out.path()).unwrap();
    let dialog = Pixmap::load_png(out.path().join("dialog.png")).unwrap();
    assert_eq!((dialog.width(), dialog.height()), (808, 602));
    let theme = fs::read_to_string(out.path().join("theme.txt")).unwrap();
    assert!(
        theme.contains("left = 50%-360 top = 50%+9 width = 720 height = 216"),
        "{theme}"
    );
    // The letter l is a line, one pixel wide and ten high. Here it is twice as large.
    let font = fs::read_to_string(out.path().join("doma.bdf")).unwrap();
    let line = format!("BBX 2 20 0 0\nBITMAP\n{}ENDCHAR\n", "C0\n".repeat(20));
    assert!(font.contains(&format!(
        "STARTCHAR U006C\nENCODING 108\nSWIDTH 166 0\nDWIDTH 4 0\n{line}"
    )));
}

#[test]
fn main_screen_behind_a_closed_lid_is_marked_for_plymouth() {
    let root = tempfile::tempdir().unwrap();
    let drm = root.path().join("drm");
    let out = root.path().join("out");
    let lids = root.path().join("lid");
    let panel = drm.join("card1-eDP-1");
    fs::create_dir_all(&panel).unwrap();
    fs::create_dir_all(lids.join("LID0")).unwrap();
    fs::write(panel.join("modes"), "2560x1440\n1920x1080\n").unwrap();
    fs::write(panel.join("edid"), [0; 128]).unwrap();
    fs::write(panel.join("status"), "connected\n").unwrap();
    for state in ["closed", "open"] {
        fs::write(lids.join("LID0/state"), format!("state: {state}\n")).unwrap();
        let status = std::process::Command::new("bash")
            .arg(repository().join("nix/splash/size.sh"))
            .args([&drm, &out, &lids])
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            out.join("closed-2560x1440.png").is_symlink(),
            state == "closed"
        );
        assert!(out.join("100.png").is_symlink());
    }
}
