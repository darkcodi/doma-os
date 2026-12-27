//! The boot menu of an image as a theme for GRUB: the dialog of the sign-in, twice as large, with the choices as a list.

use std::path::Path;

use crate::Result;
use crate::assets::Assets;
use crate::pen::{BOLD, PLAIN, Pen, Style, Way};

/// GRUB doesn't know how large a display is, and at this size everybody can read it.
const ZOOM: i32 = 2;
const WIDTH: i32 = 404;
const HEIGHT: i32 = 301;
const ROW: i32 = 18;
const ROWS: i32 = 6;
const LIST: [i32; 4] = [20, 153, 364, ROWS * ROW + 4];

pub fn draw(assets: &Path, out: &Path) -> Result {
    let assets = &Assets::read(assets)?;
    let color = |name| assets.color(name);
    let mut pen = Pen::new(assets, (WIDTH, HEIGHT), ZOOM.into());
    pen.dialog();
    pen.text(8, 17, "Doma", color("title-ink"), BOLD);
    pen.fill([4, 23, WIDTH - 8, 91], color("light"));
    pen.put((13, 39, 64), &assets.icon("64/doma")?, 32);
    pen.text(
        96,
        76,
        "Doma",
        color("ink"),
        Style {
            size: 34,
            bold: true,
        },
    );
    pen.fade(
        [4, 114, WIDTH - 8, 4],
        &[color("title-from"), color("light")],
        Way::Right,
    );
    pen.text(
        21,
        144,
        "Choose with the arrow keys and press Return.",
        color("ink"),
        PLAIN,
    );
    pen.fill(LIST, color("light"));
    pen.edge(
        LIST,
        [
            (color("shadow"), color("light")),
            (color("dark"), color("face")),
        ],
    );
    pen.save(&out.join("dialog.png"))?;

    // The marked line has a middle and two ends. The ends also keep the words away from the edge.
    for (name, ink) in [
        ("mark_w", "select"),
        ("mark_c", "select"),
        ("mark_e", "select"),
        ("ground", "desk"),
    ] {
        let mut pen = Pen::new(assets, (3 * ZOOM, 8), 1.0);
        pen.fill([0, 0, 3 * ZOOM, 8], color(ink));
        pen.save(&out.join(format!("{name}.png")))?;
    }

    std::fs::write(
        out.join("doma.bdf"),
        assets.letters(false).as_bdf("doma", PLAIN.size, ZOOM),
    )?;
    std::fs::write(out.join("theme.txt"), theme(assets))?;
    Ok(())
}

fn theme(assets: &Assets) -> String {
    let color = |name| assets.color(name);
    let [x, y, width, height] = LIST;
    format!(
        r##"title-text: ""
desktop-color: "{desk}"
terminal-font: "Doma Regular 24"
+ boot_menu {{
  {list}
  item_font = "Doma Regular 24"
  item_color = "{ink}"
  selected_item_color = "{selected}"
  selected_item_pixmap_style = "mark_*.png"
  item_height = {row}
  item_padding = 0
  item_spacing = 0
  icon_width = 0
  item_icon_space = 0
  scrollbar = false
}}
+ label {{
  id = "__timeout__"
  {seconds}
  font = "Doma Regular 24"
  color = "{ink}"
  text = "The marked one starts in %d seconds."
}}
# What comes last in this file is drawn first.
+ image {{ {whole} file = "dialog.png" }}
"##,
        desk = color("desk"),
        ink = color("ink"),
        selected = color("select-ink"),
        row = ROW * ZOOM,
        list = place([x + 2, y + 2, width - 4, height - 4]),
        seconds = place([21, 272, 363, 16]),
        whole = place([0, 0, WIDTH, HEIGHT]),
    )
}

/// From the middle of the display.
fn place([x, y, width, height]: [i32; 4]) -> String {
    let (left, top) = ((x - WIDTH / 2) * ZOOM, y * ZOOM - HEIGHT * ZOOM / 2);
    let (width, height) = (width * ZOOM, height * ZOOM);
    format!("left = 50%{left:+} top = 50%{top:+} width = {width} height = {height}")
}
