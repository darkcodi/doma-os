"""Draws the screen that asks for the passphrase of the disk, from Doma's own logo, colors and font. See default.nix.

draw.py theme ASSETS OUT                               What is the same on every computer
draw.py words ASSETS OUT COMPUTER LAYOUT VARIANT RULES The two lines that are not: its name, and its keyboard
"""

import re
import sys
import tomllib
from pathlib import Path

from pen import Pen

job, assets, out = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
Pen.use(assets / "fonts")

color = tomllib.loads((assets / "look.toml").read_text())["color"]
FACE, LIGHT, SHADOW, DARK = color["face"], color["light"], color["shadow"], color["dark"]
NAVY, INK = color["title-from"], color["ink"]

# How large things are, in hundredths. doma.script takes the one that suits the display.
SIZES = 100, 150, 175, 200


def everywhere(name: str, width: float, height: float, draw) -> None:
    for size in SIZES:
        pen = Pen(width, height, size / 100)
        draw(pen)
        pen.save(out / str(size) / f"{name}.png")


def words(name: str, text: str, ink: str = INK, bold: bool = False, width: int = 364) -> None:
    """A line of 14 pixels. Its letters stand on the eleventh."""
    everywhere(name, width, 14, lambda pen: pen.text(1, 11, text, ink, bold=bold))


# ---------------------------------------------------------------- one computer

if job == "words":
    computer, layout, variant, rules = sys.argv[4:]
    # The name of a keyboard, and the short one that is on the sign for it.
    parts = re.findall(r"<layout>(.*?)</layout>", (Path(rules) / "base.xml").read_text(), re.S)
    item = r"<configItem[^>]*>\s*<name>{}</name>(.*?)</configItem>"
    name, short = f"{layout} {variant}".strip(), layout[:2]
    for part in parts:
        if not (found := re.match(r"\s*" + item.format(re.escape(layout)), part, re.S)):
            continue
        items = [found[1]]
        if variant and (found := re.search(r"<variant>\s*" + item.format(re.escape(variant)), part, re.S)):
            items.insert(0, found[1])
        for tag in "description", "shortDescription":
            said = next((said[1] for text in items if (said := re.search(f"<{tag}>(.*?)</{tag}>", text))), None)
            said = said and said.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
            name, short = (said or name, short) if tag == "description" else (name, said or short)

    def sign(pen: Pen) -> None:
        text = short[:3].upper()
        pen.box(0, 0, 20, 16, NAVY)
        pen.text((21 - pen.wide(text, 11)) // 2, 11, text, LIGHT, 11)
        pen.text(27, 12, name, INK)

    everywhere("keyboard", 364, 18, sign)
    words("computer", computer, width=288)
    sys.exit()

# ---------------------------------------------------------------- the houses

large = re.search(r"<svg[^>]*>(.*)</svg>", (assets / "icons/64/doma.svg").read_text(), re.S)[1]
PANE = re.compile(r'<(?:path|rect)[^>]*fill="#fff3c4"[^>]*/>')
panes = list(PANE.finditer(large))
assert len(panes) == 8, f"the logo has {len(panes)} windows"
# What the night makes of their colors.
DUSK = (12, 22, 48)
dark_pane = "#26344f"


def at_night(match: re.Match[str]) -> str:
    day = (int(match[1][at : at + 2], 16) for at in (0, 2, 4))
    return "#" + "".join(f"{round(a * 0.32 + b * 0.68):02x}" for a, b in zip(day, DUSK))


asleep = re.sub(r"#([0-9a-f]{6})\b", at_night, large.replace("#fff3c4", "#ff00ff")).replace(
    at_night(re.match(r"#(.*)", "#ff00ff")), dark_pane
)


def lamp(number: int) -> str:
    """One window with the light on, and nothing else: groups and their places, without anything that is drawn."""
    text = "".join(
        large[last.end() if last else 0 : pane.start() if pane else None]
        + (pane[0].replace("#fff3c4", "#ffdf70") if pane and index == number else "")
        for index, (last, pane) in enumerate(zip([None, *panes], [*panes, None]))
    )
    return re.sub(r"<(use|path|rect|polygon|circle)\b(?![^>]*#ffdf70)[^>]*/>", "", text)


HOUSES = 9, 16, 64


def houses(drawing: str):
    return lambda pen: pen.put(*HOUSES, drawing, "0 0 32 32")


# ---------------------------------------------------------------- the banner, from night to day

BANNER = 396, 91


def banner(sky, ground: str, drawing: str, ink: str):
    def draw(pen: Pen) -> None:
        sky(pen)
        if ground:
            pen.shape(f'<path d="M0 66C40 57 90 54 150 60S300 74 396 63V92H0Z" fill="{ground}"/>')
        houses(drawing)(pen)
        pen.text(92, 53, "Doma", ink, 34, bold=True)

    return draw


STARS = "28,9 61,5 104,20 131,8 152,33 178,14 203,27 226,7 239,40 262,18 281,33 297,6 322,45 377,12 385,38 214,47 118,41"


def night(pen: Pen) -> None:
    pen.fade(0, 0, *BANNER, "#040917", "#0a1a44", "#1d3f7c", down=True)
    for number, star in enumerate(STARS.split()):
        x, y = map(int, star.split(","))
        pen.box(x, y, 1, 1, ("#ffffff", "#8fb4e8", "#c9d8f2")[number % 3])
        if number % 5 == 0:
            for left, up in (-1, 0), (1, 0), (0, -1), (0, 1):
                pen.box(x + left, y + up, 1, 1, "#33528f")
    pen.shape('<path d="M349 13a12 12 0 1 0 9 19a10 10 0 0 1-9-19z" fill="#fff3b0"/>')


def dawn(pen: Pen) -> None:
    pen.fade(0, 0, *BANNER, "#6f97cf", "#c9c7cf", "#ffdc73", "#ffc04a", down=True)
    pen.shape('<circle cx="338" cy="62" r="17" fill="#fff3b0"/><circle cx="338" cy="62" r="14" fill="#fff"/>')


everywhere("night", *BANNER, banner(night, color["night"], asleep, LIGHT))
everywhere("dawn", *BANNER, banner(dawn, "#5d7f8c", large, INK))
everywhere("day", *BANNER, banner(lambda pen: pen.box(0, 0, *BANNER, LIGHT), "", large, INK))
for number in range(len(panes)):
    everywhere(f"lamp-{number}", 80, 91, houses(lamp(number)))
# The line below the banner. The script shows one half of it, and moves that while something is going on.
everywhere("line", 2 * BANNER[0], 4, lambda pen: pen.fade(0, 0, 2 * BANNER[0], 4, NAVY, LIGHT, NAVY))

# ---------------------------------------------------------------- the dialog

WIDTH = 404


def dialog(height: int, more):
    def draw(pen: Pen) -> None:
        pen.box(0, 0, WIDTH, height, FACE)
        pen.edge(0, 0, WIDTH, height, (FACE, DARK), (LIGHT, SHADOW))
        pen.fade(4, 4, WIDTH - 8, 18, color["title-from"], color["title-to"])
        pen.box(4, 118, WIDTH - 8, 1, SHADOW)
        more(pen)

    return draw


def rows(pen: Pen) -> None:
    pen.text(21, 207, "Computer", INK)
    pen.box(20, 227, 364, 1, SHADOW)
    pen.box(20, 228, 364, 1, LIGHT)


def field(pen: Pen) -> None:
    pen.text(1, 14, "Passphrase", INK)
    pen.box(76, 0, 288, 21, LIGHT)
    pen.edge(76, 0, 288, 21, (SHADOW, LIGHT), (DARK, FACE))


def note(pen: Pen) -> None:
    """A balloon below the field, with its tail at the first letter."""
    pen.box(0, 13, 288, 46, INK)
    pen.box(1, 14, 286, 44, color["tip"])
    for row in range(1, 14):
        pen.box(14, row, row, 1, INK)
        if row > 2:
            pen.box(15, row, row - 2, 1, color["tip"])
    pen.put(10, 19, 16, WARNING, "0 0 16 16")
    pen.text(34, 30, "That isn’t the passphrase", INK, bold=True)
    pen.text(34, 47, "Try again. Capital and small letters matter.", INK)


WARNING = re.search(r"<svg[^>]*>(.*)</svg>", (assets / "icons/16/warning.svg").read_text(), re.S)[1]

def farewell(title: str, said: str):
    def draw(pen: Pen) -> None:
        pen.text(8, 17, title, LIGHT, bold=True)
        pen.text(21, 149, said, INK)

    return draw


everywhere("dialog", WIDTH, 279, dialog(279, rows))
everywhere("shutting-down", WIDTH, 175, dialog(175, farewell("Shut down", "Shutting down")))
everywhere("restarting", WIDTH, 175, dialog(175, farewell("Restart", "Restarting")))
words("title-doma", "Doma", LIGHT, bold=True)
words("title-unlock", "Unlock the disk", LIGHT, bold=True)
everywhere("field", 364, 21, field)
everywhere("note", 288, 59, note)
words("ask", "The disk is encrypted. Type its passphrase to open it.")
words("opening", "Opening the disk")
words("starting", "Starting Doma")
dot = Pen(1, 1, 1).wide("•")
everywhere("dot", dot, 14, lambda pen: pen.text(0, 11, "•", INK))
everywhere("caret", 1, 13, lambda pen: pen.box(0, 0, 1, 13, INK))

# ---------------------------------------------------------------- the script, with the color of the desktop in it


def parts_of(match: re.Match[str]) -> str:
    value = color[match[1]]
    return ", ".join(str(round(int(value[at : at + 2], 16) / 255, 4)) for at in (1, 3, 5))


script = (Path(__file__).parent / "doma.script").read_text()
(out / "doma.script").write_text(re.sub(r"@([a-z-]+)@", parts_of, script))
