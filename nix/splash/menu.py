"""Draws the boot menu of an image as a theme for GRUB: the dialog of the sign-in, twice as large, with the choices as a list.

menu.py ASSETS OUT      See default.nix
"""

import re
import sys
import tomllib
from pathlib import Path

from pen import Letters, Pen

assets, out = Path(sys.argv[1]), Path(sys.argv[2])
Pen.use(assets / "fonts")
color = tomllib.loads((assets / "look.toml").read_text())["color"]
LIGHT, SHADOW, INK = color["light"], color["shadow"], color["ink"]
# GRUB doesn't know how large a display is, and at this size everybody can read it.
ZOOM = 2
WIDTH, HEIGHT = 404, 301
ROW, ROWS = 18, 6
LIST = 20, 153, 364, ROWS * ROW + 4

logo = re.search(r"<svg[^>]*>(.*)</svg>", (assets / "icons/64/doma.svg").read_text(), re.S)[1]

pen = Pen(WIDTH, HEIGHT, ZOOM)
pen.dialog(color)
pen.text(8, 17, "Doma", color["title-ink"], bold=True)
pen.box(4, 23, WIDTH - 8, 91, LIGHT)
pen.put(13, 39, 64, logo, "0 0 32 32")
pen.text(96, 76, "Doma", INK, 34, bold=True)
pen.fade(4, 114, WIDTH - 8, 4, color["title-from"], LIGHT)
pen.text(21, 144, "Choose with the arrow keys and press Return.", INK)
pen.box(*LIST, LIGHT)
pen.edge(*LIST, (SHADOW, LIGHT), (color["dark"], color["face"]))
pen.save(out / "dialog.png")

# The marked line has a middle and two ends. The ends also keep the words away from the edge.
for name, ink in ("mark_w", "select"), ("mark_c", "select"), ("mark_e", "select"), ("ground", "desk"):
    pen = Pen(3 * ZOOM, 8, 1)
    pen.box(0, 0, 3 * ZOOM, 8, color[ink])
    pen.save(out / f"{name}.png")

(out / "doma.bdf").write_text(Letters(assets / "fonts/tahoma.ttf").as_bdf("doma", 12, ZOOM))


def place(x: int, y: int, width: int, height: int) -> str:
    """From the middle of the display."""
    left, top = (x - WIDTH // 2) * ZOOM, y * ZOOM - HEIGHT * ZOOM // 2
    return f"left = 50%{left:+d} top = 50%{top:+d} width = {width * ZOOM} height = {height * ZOOM}"


x, y, width, height = LIST
(out / "theme.txt").write_text(f"""title-text: ""
desktop-color: "{color["desk"]}"
terminal-font: "Doma Regular 24"
+ boot_menu {{
  {place(x + 2, y + 2, width - 4, height - 4)}
  item_font = "Doma Regular 24"
  item_color = "{INK}"
  selected_item_color = "{color["select-ink"]}"
  selected_item_pixmap_style = "mark_*.png"
  item_height = {ROW * ZOOM}
  item_padding = 0
  item_spacing = 0
  icon_width = 0
  item_icon_space = 0
  scrollbar = false
}}
+ label {{
  id = "__timeout__"
  {place(21, 272, 363, 16)}
  font = "Doma Regular 24"
  color = "{INK}"
  text = "The marked one starts in %d seconds."
}}
# What comes last in this file is drawn first.
+ image {{ {place(0, 0, WIDTH, HEIGHT)} file = "dialog.png" }}
""")
