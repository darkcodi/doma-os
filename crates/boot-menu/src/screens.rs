//! What the display shows. The first and the last thing is the dialog with the houses at night, exactly where the screen for
//! the passphrase has it a moment later (`nix/splash/doma.script`).

use crate::canvas::{Area, Canvas, Kit};
use crate::colors::*;
use crate::menu::{Focus, Menu, Sentence};

/// A picture and its place on the display.
pub struct Drawn<'a> {
    pub canvas: Canvas<'a>,
    pub left: i32,
    pub top: i32,
}

type Size = (i32, i32);

/// The dialog of the splash.
const WIDTH: i32 = 404;
const HEIGHT: i32 = 279;

fn middle(whole: i32, part: i32) -> i32 {
    (whole - part + 1).div_euclid(2)
}

/// The title and the houses.
fn banner(canvas: &mut Canvas, title: &str, height: i32) {
    canvas.window([0, 0, WIDTH, height], title);
    let kit = canvas.kit;
    canvas.put(4, 23, &kit.banner);
    canvas.fade([4, 114, WIDTH - 8, 4], TITLE_FROM, LIGHT);
    canvas.fill([4, 118, WIDTH - 8, 1], SHADOW);
}

/// Doma starts. `key` says whether somebody can still open the menu.
pub fn quiet(kit: &Kit, (width, height): Size, key: bool) -> Drawn<'_> {
    let size = (kit.px(WIDTH), kit.px(HEIGHT));
    let mut canvas = Canvas::new(kit, size, FACE);
    banner(&mut canvas, "Doma", HEIGHT);
    canvas.text(21, 163, "Starting Doma", INK);
    canvas.groove(20, 227, 364);
    if key {
        canvas.text(21, 254, "Press Space for other versions.", INK);
    }
    Drawn {
        canvas,
        left: middle(width, size.0),
        top: middle(height, size.1),
    }
}

/// How many versions there is room for.
pub const ROWS: usize = 7;
const ROW: i32 = 18;
/// The widths of the first two columns. A time always fits into the second one.
const WORDS: i32 = 174;
pub const MADE: i32 = 96;

const QUESTION: &str = "Which version do you want to start?";
const WHAT_STAYS: &str = "Your files stay as they are.";

/// The versions, below the houses, which stay where they are.
pub fn menu<'a>(kit: &'a Kit, (width, height): Size, menu: &Menu) -> Drawn<'a> {
    const TALL: i32 = 379;
    let size = (kit.px(WIDTH), kit.px(TALL));
    let mut canvas = Canvas::new(kit, size, FACE);
    banner(&mut canvas, "Choose a version", TALL);
    let said = |sentence: Option<&Sentence>| Some(kit.sentence(sentence?, 362));
    let trouble = said(menu.trouble.as_ref());
    canvas.text(21, 143, trouble.as_deref().unwrap_or(QUESTION), INK);
    list(&mut canvas, [20, 153, 364, 148], menu);
    let countdown = said(menu.countdown().as_ref());
    canvas.text(21, 319, countdown.as_deref().unwrap_or(WHAT_STAYS), INK);
    canvas.groove(20, 331, 364);
    buttons(&mut canvas, 385, 343, menu);
    let top = middle(height, kit.px(HEIGHT));
    Drawn {
        canvas,
        left: middle(width, size.0),
        top: if top + size.1 + kit.px(8) > height {
            middle(height, size.1)
        } else {
            top
        },
    }
}

/// The versions.
fn list(canvas: &mut Canvas, area: Area, menu: &Menu) {
    let (words, made) = (WORDS, MADE);
    let kit = canvas.kit;
    canvas.sunk(area);
    let [x, y, width, height] = [area[0] + 2, area[1] + 2, area[2] - 4, area[3] - 4];
    canvas.head([x, y, words, ROW], "Version");
    canvas.head([x + words, y, made, ROW], "Day and time");
    canvas.head([x + words + made, y, width - words - made, ROW], "");
    let scrolls = menu.versions.len() > menu.rows;
    let inside = if scrolls { width - 16 } else { width };
    for (place, version) in menu
        .versions
        .iter()
        .enumerate()
        .skip(menu.top)
        .take(menu.rows)
    {
        let y = y + ROW + (place - menu.top) as i32 * ROW;
        let mut ink = INK;
        if place == menu.chosen {
            canvas.fill([x, y, inside, ROW], SELECT);
            if menu.focus == Focus::List {
                canvas.dots([x, y, inside, ROW], SELECT_INK);
            }
            ink = SELECT_INK;
        }
        canvas.text(x + 6, y + 13, &kit.cut(&version.words, words - 10), ink);
        canvas.text(
            x + words + 6,
            y + 13,
            &kit.cut(&version.made, made - 8),
            ink,
        );
        canvas.text(x + words + made + 6, y + 13, version.state, ink);
    }
    if scrolls {
        scroll_bar(canvas, [x + width - 16, y + ROW, 16, height - ROW], menu);
    }
}

/// With an arrow at each end, and a checker of single pixels behind the thumb.
fn scroll_bar(canvas: &mut Canvas, area: Area, menu: &Menu) {
    let [x, y, width, height] = area;
    canvas.checker(area, FACE, LIGHT);
    let raised = |canvas: &mut Canvas, area: Area| {
        canvas.fill(area, FACE);
        canvas.edge(area, &[(FACE, DARK), (LIGHT, SHADOW)]);
    };
    for (y, down) in [(y, false), (y + height - 16, true)] {
        raised(canvas, [x, y, width, 16]);
        for row in 0..4 {
            let line = if down { y + 9 - row } else { y + 6 + row };
            canvas.fill([x + 7 - row, line, 2 * row + 1, 1], INK);
        }
    }
    let (all, room) = (menu.versions.len() as i32, menu.rows as i32);
    let track = height - 32;
    let part = (track * room / all).max(10);
    let place = (track - part) * menu.top as i32 / (all - room).max(1);
    raised(canvas, [x, y + 16 + place, width, part]);
}

/// From the right.
fn buttons(canvas: &mut Canvas, right: i32, y: i32, menu: &Menu) {
    let mut right = right;
    for (label, width, focus) in [
        ("&Firmware settings", 114, Focus::Firmware),
        ("&Other systems", 96, Focus::Others),
        ("&Start", 75, Focus::Start),
    ] {
        if focus == Focus::Firmware && !menu.has_firmware {
            continue;
        }
        right -= width;
        let first = match menu.focus {
            Focus::List => focus == Focus::Start,
            here => here == focus,
        };
        canvas.button([right, y, width, 23], label, first, menu.focus == focus);
        right -= 6;
    }
}
