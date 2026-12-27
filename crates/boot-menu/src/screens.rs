//! What the display shows. The first and the last thing is the dialog with the houses at night, exactly where the screen for
//! the passphrase has it a moment later (`nix/splash/doma.script`).

use crate::canvas::{Area, Canvas, Kit};
use crate::colors::*;
use crate::menu::{Focus, Menu};
use crate::names::{Look, Notes};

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

fn banner(canvas: &mut Canvas, title: &str, height: i32) {
    canvas.window([0, 0, WIDTH, height], title);
    let kit = canvas.kit;
    canvas.put(4, 23, &kit.pictures.banner);
    canvas.fade([4, 114, WIDTH - 8, 4], TITLE_FROM, LIGHT);
    canvas.fill([4, 118, WIDTH - 8, 1], SHADOW);
}

/// Doma starts. `key` says whether somebody can still open the menu.
pub fn quiet<'a>(kit: &'a Kit, (width, height): Size, notes: &Notes, key: bool) -> Drawn<'a> {
    let size = (kit.px(WIDTH), kit.px(HEIGHT));
    let mut canvas = Canvas::new(kit, size, FACE);
    banner(&mut canvas, "Doma", HEIGHT);
    canvas.text(21, 163, "Starting Doma", INK);
    if let Some(computer) = &notes.computer {
        canvas.text(21, 207, "Computer", INK);
        canvas.text(97, 207, &kit.cut(computer, 286), INK);
    }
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
pub fn rows(look: Look, kit: &Kit, (_, height): Size) -> usize {
    match look {
        Look::Window => 8,
        Look::Houses => 7,
        Look::Whole => {
            ((height * 100 / kit.hundredths as i32 - 164 - 24 - 60) / ROW).clamp(4, 20) as usize
        }
    }
}

const ROW: i32 = 18;

pub fn menu<'a>(look: Look, kit: &'a Kit, size: Size, menu: &Menu) -> Drawn<'a> {
    match look {
        Look::Window => window(kit, size, menu),
        Look::Whole => whole(kit, size, menu),
        Look::Houses => houses(kit, size, menu),
    }
}

const QUESTION: &str = "Which version do you want to start?";
const WHAT_STAYS: &str = "Only the system changes. Your files stay as they are.";

/// The dialog with the houses, with a list below them. The houses stay where they are.
fn houses<'a>(kit: &'a Kit, (width, height): Size, menu: &Menu) -> Drawn<'a> {
    const TALL: i32 = 379;
    let size = (kit.px(WIDTH), kit.px(TALL));
    let mut canvas = Canvas::new(kit, size, FACE);
    banner(&mut canvas, "Choose a version", TALL);
    canvas.text(21, 143, menu.trouble.as_deref().unwrap_or(QUESTION), INK);
    list(&mut canvas, [20, 153, 364, 148], [184, 86], menu);
    let countdown = menu.countdown();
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

/// A window that asks, as the one for shutting down.
fn window<'a>(kit: &'a Kit, (width, height): Size, menu: &Menu) -> Drawn<'a> {
    let (wide, tall) = (480, 312);
    let size = (kit.px(wide), kit.px(tall));
    let mut canvas = Canvas::new(kit, size, FACE);
    canvas.window([0, 0, wide, tall], "Start Doma");
    canvas.put(16, 35, &kit.pictures.sign);
    canvas.text(62, 48, QUESTION, INK);
    canvas.text(62, 64, WHAT_STAYS, INK);
    list(&mut canvas, [14, 80, wide - 28, 166], [250, 96], menu);
    if let (Some(trouble), countdown) = (&menu.trouble, menu.countdown().unwrap_or_default()) {
        canvas.put(14, 252, &kit.pictures.warning);
        let said = alloc::format!("{trouble} {countdown}");
        canvas.text(36, 264, &kit.cut(&said, wide - 50), INK);
    }
    buttons(&mut canvas, wide - 14, 277, menu);
    Drawn {
        canvas,
        left: middle(width, size.0),
        top: middle(height, size.1),
    }
}

/// The whole display, as when Windows was installed, but in Doma's colors and letters.
fn whole<'a>(kit: &'a Kit, size: Size, menu: &Menu) -> Drawn<'a> {
    let wide = size.0 * 100 / kit.hundredths as i32;
    let tall = size.1 * 100 / kit.hundredths as i32;
    let mut canvas = Canvas::new(kit, size, DESK);
    canvas.put(40, 28, &kit.pictures.houses);
    canvas.bold(100, 66, "Doma", LIGHT, 34);
    canvas.fill([40, 92, wide - 80, 1], LIGHT);
    canvas.text(40, 122, menu.trouble.as_deref().unwrap_or(QUESTION), LIGHT);
    let countdown = menu.countdown();
    canvas.text(40, 140, countdown.as_deref().unwrap_or(WHAT_STAYS), LIGHT);
    let rows = menu.rows as i32;
    let area = [40, 160, wide - 80, rows * ROW + 12];
    canvas.edge(area, &[(LIGHT, LIGHT), (DESK, DESK), (LIGHT, LIGHT)]);
    for (place, version) in menu
        .versions
        .iter()
        .enumerate()
        .skip(menu.top)
        .take(menu.rows)
    {
        let y = area[1] + 6 + (place - menu.top) as i32 * ROW;
        let ink = if place == menu.chosen {
            canvas.fill([area[0] + 6, y, area[2] - 12, ROW], FACE);
            SELECT
        } else {
            LIGHT
        };
        let second = area[0] + area[2] * 6 / 10;
        let third = second + 120;
        let words = kit.cut(&version.words, second - area[0] - 24);
        canvas.text(area[0] + 14, y + 13, &words, ink);
        canvas.text(second, y + 13, &version.made, ink);
        canvas.text(third, y + 13, version.state, ink);
    }
    canvas.fill([0, tall - 24, wide + 1, 25], FACE);
    let mut x = 14;
    for (key, does) in [
        ("Return", "Start"),
        ("Arrow keys", "Choose"),
        ("Esc", "Start as usual"),
        ("O", "Other systems"),
        ("F", "Firmware settings"),
    ] {
        if key == "F" && !menu.has_firmware {
            continue;
        }
        canvas.bold(x, tall - 8, key, INK, 12);
        x += kit.fonts[1].width(key, 12, 100) + 8;
        canvas.text(x, tall - 8, does, INK);
        x += kit.fonts[0].width(does, 12, 100) + 26;
    }
    Drawn {
        canvas,
        left: 0,
        top: 0,
    }
}

/// The versions, with the widths of the first two columns.
fn list(canvas: &mut Canvas, area: Area, [words, made]: [i32; 2], menu: &Menu) {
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
        canvas.text(x + words + 6, y + 13, &version.made, ink);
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
