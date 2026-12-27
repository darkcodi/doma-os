//! What is the same on every computer, for the program that shows it, Plymouth. nix/splash/doma.script puts it together.

use std::path::Path;

use crate::assets::Assets;
use crate::logo::{Logo, PANES};
use crate::pen::{BOLD, PLAIN, Pen, Style, Way};
use crate::steps::{Steps, for_script};
use crate::{Everywhere, Result};

pub(crate) const BANNER: (i32, i32) = (396, 91);
/// Where the houses are in the banner, and how large.
const HOUSES: (i32, i32, i32) = (9, 16, 64);
const WIDTH: i32 = 404;
const STARS: [(i32, i32); 17] = [
    (28, 9),
    (61, 5),
    (104, 20),
    (131, 8),
    (152, 33),
    (178, 14),
    (203, 27),
    (226, 7),
    (239, 40),
    (262, 18),
    (281, 33),
    (297, 6),
    (322, 45),
    (377, 12),
    (385, 38),
    (214, 47),
    (118, 41),
];

pub fn draw(assets: &Path, script: &Path, steps: &Path, out: &Path) -> Result {
    let steps = Steps::read(steps)?;
    let assets = &Assets::read(assets)?;
    let everywhere = Everywhere::new(assets, out);
    let color = |name| assets.color(name);
    let (ink, light) = (color("ink"), color("light"));
    let line = |name, text, color, style| everywhere.line(name, 364, text, color, style);

    // The banner, from night to day.
    let logo = Logo::new(assets.icon("64/doma")?);
    let asleep = logo.night();
    everywhere.draw("night", BANNER, |pen| {
        night(pen);
        banner(pen, Some(color("night")), &asleep, light);
    })?;
    everywhere.draw("dawn", BANNER, |pen| {
        dawn(pen);
        banner(pen, Some("#5d7f8c"), &logo.day, ink);
    })?;
    everywhere.draw("day", BANNER, |pen| {
        pen.fill([0, 0, BANNER.0, BANNER.1], light);
        banner(pen, None, &logo.day, ink);
    })?;
    for number in 0..PANES {
        let lamp = logo.lamp(number);
        everywhere.draw(&format!("lamp-{number}"), (80, 91), |pen| {
            pen.put(HOUSES, &lamp, 32)
        })?;
    }
    // The line below the banner. The script shows one half of it, and moves that while something is going on.
    let navy = color("title-from");
    everywhere.draw("line", (2 * BANNER.0, 4), |pen| {
        pen.fade([0, 0, 2 * BANNER.0, 4], &[navy, light, navy], Way::Right);
    })?;

    // The dialog.
    everywhere.draw("dialog", (WIDTH, 279), |pen| {
        pen.dialog();
        pen.text(21, 207, "Computer", ink, PLAIN);
        pen.fill([20, 227, 364, 1], color("shadow"));
        pen.fill([20, 228, 364, 1], light);
    })?;
    for (name, title, said) in [
        ("shutting-down", "Shut down", "Shutting down"),
        ("restarting", "Restart", "Restarting"),
    ] {
        everywhere.draw(name, (WIDTH, 175), |pen| {
            pen.dialog();
            pen.text(8, 17, title, light, BOLD);
            pen.text(21, 143, said, ink, PLAIN);
        })?;
    }
    line("title-doma", "Doma", light, BOLD)?;
    line("title-unlock", "Unlock the disk", light, BOLD)?;
    everywhere.draw("field", (364, 21), |pen| {
        let field = [76, 0, 288, 21];
        pen.text(1, 14, "Passphrase", ink, PLAIN);
        pen.fill(field, light);
        pen.edge(
            field,
            [(color("shadow"), light), (color("dark"), color("face"))],
        );
    })?;
    let warning = assets.icon("16/warning")?;
    everywhere.draw("note", (288, 59), |pen| note(pen, assets, &warning))?;
    line(
        "ask",
        "The disk is encrypted. Type its passphrase to open it.",
        ink,
        PLAIN,
    )?;
    line("opening", "Opening the disk", ink, PLAIN)?;
    line("starting", "Starting Doma", ink, PLAIN)?;
    // What goes on meanwhile. Each picture is as wide as its words, because something may follow.
    for (name, steps) in [("start", &steps.starting), ("down", &steps.going_down)] {
        for (number, step) in (1..).zip(steps) {
            let wide = assets.letters(PLAIN.bold).wide(&step.words, PLAIN.size) + 2;
            let name = format!("{name}-{number}");
            everywhere.line(&name, wide, &step.words, ink, PLAIN)?;
        }
    }
    let dot = assets.letters(false).wide("•", PLAIN.size);
    everywhere.draw("dot", (dot, 14), |pen| pen.text(0, 11, "•", ink, PLAIN))?;
    everywhere.draw("caret", (1, 13), |pen| pen.fill([0, 0, 1, 13], ink))?;

    let script = std::fs::read_to_string(script)?
        .replace("@starting@", &for_script(&steps.starting))
        .replace("@going-down@", &for_script(&steps.going_down));
    let script = with_colors(&script, assets);
    std::fs::write(out.join("doma.script"), script)?;
    Ok(())
}

/// The ground, the houses and the name, in front of a sky.
pub(crate) fn banner(pen: &mut Pen, ground: Option<&str>, houses: &str, ink: &str) {
    if let Some(ground) = ground {
        pen.shape(&format!(
            r#"<path d="M0 66C40 57 90 54 150 60S300 74 396 63V92H0Z" fill="{ground}"/>"#
        ));
    }
    pen.put(HOUSES, houses, 32);
    pen.text(
        92,
        53,
        "Doma",
        ink,
        Style {
            size: 34,
            bold: true,
        },
    );
}

pub(crate) fn night(pen: &mut Pen) {
    pen.fade(
        [0, 0, BANNER.0, BANNER.1],
        &["#040917", "#0a1a44", "#1d3f7c"],
        Way::Down,
    );
    for (number, (x, y)) in STARS.into_iter().enumerate() {
        pen.fill([x, y, 1, 1], ["#ffffff", "#8fb4e8", "#c9d8f2"][number % 3]);
        if number % 5 == 0 {
            for (left, up) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                pen.fill([x + left, y + up, 1, 1], "#33528f");
            }
        }
    }
    pen.shape(r##"<path d="M349 13a12 12 0 1 0 9 19a10 10 0 0 1-9-19z" fill="#fff3b0"/>"##);
}

fn dawn(pen: &mut Pen) {
    let sky = ["#6f97cf", "#c9c7cf", "#ffdc73", "#ffc04a"];
    pen.fade([0, 0, BANNER.0, BANNER.1], &sky, Way::Down);
    pen.shape(
        r##"<circle cx="338" cy="62" r="17" fill="#fff3b0"/><circle cx="338" cy="62" r="14" fill="#fff"/>"##,
    );
}

/// A balloon below the field, with its tail at the first letter.
fn note(pen: &mut Pen, assets: &Assets, warning: &str) {
    let (ink, tip) = (assets.color("ink"), assets.color("tip"));
    pen.fill([0, 13, 288, 46], ink);
    pen.fill([1, 14, 286, 44], tip);
    for row in 1..14 {
        pen.fill([14, row, row, 1], ink);
        if row > 2 {
            pen.fill([15, row, row - 2, 1], tip);
        }
    }
    pen.put((10, 19, 16), warning, 16);
    pen.text(34, 30, "That isn’t the passphrase", ink, BOLD);
    pen.text(
        34,
        47,
        "Try again. Capital and small letters matter.",
        ink,
        PLAIN,
    );
}

/// The script has names such as `@desk@`. Plymouth wants red, green and blue between 0 and 1.
fn with_colors(script: &str, assets: &Assets) -> String {
    let (mut done, mut rest) = (String::new(), script);
    while let Some((before, after)) = rest.split_once('@') {
        done += before;
        let is_name = |name: &str| {
            name.chars()
                .all(|letter| letter.is_ascii_lowercase() || letter == '-')
        };
        rest = match after.split_once('@') {
            Some((name, after)) if is_name(name) => {
                done += &parts_of(assets.color(name));
                after
            }
            _ => {
                done.push('@');
                after
            }
        };
    }
    done + rest
}

fn parts_of(color: &str) -> String {
    let color = u32::from_str_radix(&color[1..], 16).expect("a color such as #d4d0c8");
    let [_, parts @ ..] = color.to_be_bytes();
    let part = |part: u8| format!("{:?}", (f64::from(part) / 255.0 * 1e4).round() / 1e4);
    parts.map(part).join(", ")
}
