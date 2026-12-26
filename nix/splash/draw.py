"""Draws the screen that asks for the passphrase of the disk, from Doma's own logo, wallpaper and font.

draw.py ASSETS OUT      The folder `assets` of crates/look, and where the pictures go. See default.nix.
"""

import re
import subprocess
import sys
import tomllib
from pathlib import Path

assets, out = Path(sys.argv[1]), Path(sys.argv[2])

# As in the scene `unlock` of the design, in its pixels. The script takes the size that suits the display.
SIZES = {"1": 1, "15": 1.5, "2": 2, "3": 3}
HOUSES = 164
NIGHT = tomllib.loads((assets / "look.toml").read_text())["color"]["night"]
# What the night makes of the colors of the houses.
DUSK = (20, 34, 56)

FONT = 'font-family="IBM Plex Sans"'
SHADOW = """<filter id="s" x="-20%" y="-100%" width="140%" height="300%">
<feDropShadow dx="0" dy="1" stdDeviation="0" flood-color="#000" flood-opacity=".45"/>
<feDropShadow dx="0" dy="0" stdDeviation="5" flood-color="#000" flood-opacity=".25"/></filter>"""


def render(svg: str, to: Path, zoom: float) -> None:
    to.parent.mkdir(parents=True, exist_ok=True)
    fonts = ["--skip-system-fonts", "--use-fonts-dir", str(assets / "fonts")]
    subprocess.run(["resvg", *fonts, "--zoom", str(zoom), "-", str(to)], input=svg.encode(), check=True)


def everywhere(name: str, svg: str) -> None:
    for folder, zoom in SIZES.items():
        render(svg, out / folder / f"{name}.png", zoom)


def picture(width: int, height: int, body: str) -> str:
    size = f'width="{width}" height="{height}" viewBox="0 0 {width} {height}"'
    return f'<svg xmlns="http://www.w3.org/2000/svg" {size}>{body}</svg>'


def words(text: str) -> str:
    """A line above or below the field. The middle of the picture is the middle of the words."""
    style = f'{FONT} font-size="16" font-weight="600" fill="#fff" text-anchor="middle" filter="url(#s)"'
    return picture(360, 40, f'<defs>{SHADOW}</defs><text x="180" y="25" {style}>{text}</text>')


def badge(text: str, width: int) -> str:
    style = f'{FONT} font-size="14" fill="#1d1b18" text-anchor="middle"'
    box = f'<rect x=".5" y=".5" width="{width - 1}" height="21" fill="#ffca1c" stroke="#6b5312"/>'
    return picture(width, 22, f'{box}<text x="{width / 2}" y="16" {style}>{text}</text>')


# --- The houses

logo = (assets / "icons/doma.svg").read_text()
# The large drawing. The small one, for lists, has no windows.
start = logo.index('<g class="large">')
large = logo[start : logo.index('<g class="small">')] if '<g class="small">' in logo else logo[start : logo.rindex("</svg>")]
PANE = re.compile(r'<path[^>]*fill="#fff3c4"[^>]*/>|<rect[^>]*fill="#fff3c4"[^>]*/>')
panes = PANE.findall(large)
assert len(panes) == 8, f"the logo has {len(panes)} windows"
# Its shadow makes it wider on one side. This is the middle of the houses themselves.
MIDDLE = 17.32


def houses(body: str) -> str:
    size = f'width="{HOUSES}" height="{HOUSES}" viewBox="{MIDDLE - 16} 0 32 32"'
    return f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {size}>{body}</svg>'


def at_night(match: re.Match[str]) -> str:
    color = [int(match[1][at : at + 2], 16) for at in (0, 2, 4)]
    return "#" + "".join(f"{round(day * 0.3 + dusk * 0.7):02x}" for day, dusk in zip(color, DUSK))


unlit = large.replace("#fff3c4", "#34424d")
everywhere("houses", houses(unlit))
everywhere("houses-night", houses(re.sub(r"#([0-9a-f]{6})\b", at_night, unlit)))
# Each window with the light on, and nothing else. The order is the one in which they light up.
around = [found.span() for found in PANE.finditer(large)]
for number, pane in enumerate(panes):
    parts, last = [], 0
    for index, (begin, end) in enumerate(around):
        parts.append(large[last:begin])
        parts.append(pane.replace("#fff3c4", "#ffe58a") if index == number else "")
        last = end
    parts.append(large[last:])
    # What is left are groups and their places, without anything that is drawn.
    kept = re.sub(r"<(use|path|rect|polygon|circle)\b(?![^>]*#ffe58a)[^>]*/>", "", "".join(parts))
    everywhere(f"window-{number}", houses(kept))

# --- The field and the words

everywhere("ask", words("Passphrase of the disk"))
everywhere("opening", words("Opening the disk"))
everywhere("starting", words("Starting Doma"))
everywhere("shutting-down", words("Shutting down"))
everywhere("restarting", words("Restarting"))
everywhere("wrong", badge("That isn’t the passphrase. Try again.", 262))
field = """<rect width="286" height="28" fill="#fff"/><path d="M0 0H286L285 1H1V27L0 28z" fill="#8b867b"/>
<path d="M286 0V28H0L1 27H285V1z" fill="#fcfbf8"/>"""
everywhere("field", picture(286, 28, field))
everywhere("bullet", picture(12, 12, '<circle cx="6" cy="6" r="3.6" fill="#1d1b18"/>'))
everywhere("caret", picture(1, 18, '<rect width="1" height="18" fill="#1d1b18"/>'))

# --- What is behind them

wall = (assets / "wallpapers/default.svg").read_text()
# In the shape of most displays. The script cuts off what is too much, as the desktop does.
render(re.sub(r'<svg [^>]*>', '<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900">', wall, count=1), out / "wall.png", 16 / 9)
render(picture(4, 4, '<rect width="4" height="4" fill="%s"/>' % NIGHT), out / "night.png", 1)
