"""Draws the pictures of this folder: straight edges and letters on whole pixels, at every size of a display."""

import struct
import subprocess
from pathlib import Path


class Letters:
    """The pixel letters that are stored inside a font file, for some sizes (the tables EBLC and EBDT)."""

    def __init__(self, file: Path) -> None:
        data = self.data = file.read_bytes()
        count = struct.unpack(">H", data[4:6])[0]
        records = (struct.unpack(">4sIII", data[at : at + 16]) for at in range(12, 12 + 16 * count, 16))
        self.tables = {tag.decode(): offset for tag, _, offset, _ in records}
        self.numbers = self._numbers()
        self.sizes: dict[int, list[tuple[int, int, int]]] = {}
        start = self.tables["EBLC"]
        for index in range(struct.unpack(">I", data[start + 4 : start + 8])[0]):
            at = start + 8 + 48 * index
            lists, _, count, _ = struct.unpack(">IIII", data[at : at + 16])
            some = (struct.unpack(">HHI", data[start + lists + 8 * i : start + lists + 8 * i + 8]) for i in range(count))
            self.sizes[data[at + 45]] = [(first, last, start + lists + offset) for first, last, offset in some]

    def _numbers(self) -> dict[int, int]:
        """Which picture a character has. The table is in format 4, as in every font with letters of Europe."""
        data, start = self.data, self.tables["cmap"]
        for index in range(struct.unpack(">H", data[start + 2 : start + 4])[0]):
            at = start + struct.unpack(">I", data[start + 8 + 8 * index : start + 12 + 8 * index])[0]
            if data[at : at + 2] == b"\0\4":
                break
        else:
            raise ValueError("the font has no table of characters")
        parts = struct.unpack(">H", data[at + 6 : at + 8])[0] // 2

        def column(number: int, kind: str) -> tuple[int, ...]:
            begin = at + 14 + number * 2 * parts + (2 if number else 0)
            return struct.unpack(f">{parts}{kind}", data[begin : begin + 2 * parts])

        found = {}
        for i, (end, begin, delta, far) in enumerate(zip(column(0, "H"), column(1, "H"), column(2, "h"), column(3, "H"))):
            for character in range(begin, min(end, 0xFFFE) + 1):
                number = character
                if far:
                    where = at + 16 + 6 * parts + 2 * i + far + 2 * (character - begin)
                    number = struct.unpack(">H", data[where : where + 2])[0]
                    if not number:
                        continue
                found[character] = (number + delta) & 0xFFFF
        return found

    def as_bdf(self, name: str, size: int, zoom: int) -> str:
        """The letters of Europe as a font of pixels only, `zoom` times as large."""
        texts = []
        for character in sorted(number for number in self.numbers if 32 <= number < 0x180 or 0x2010 <= number < 0x2030):
            advance, runs = self.picture(chr(character), size)
            left, right = min((x for x, _, _ in runs), default=0), max((x + run for x, _, run in runs), default=1)
            top, bottom = min((y for _, y, _ in runs), default=0), max((y + 1 for _, y, _ in runs), default=1)
            wide, rows = (right - left) * zoom, [0] * (bottom - top)
            for x, y, run in runs:
                rows[y - top] |= (1 << run * zoom) - 1 << wide - (x - left + run) * zoom
            digits = (wide + 7) // 8 * 2
            texts += [
                f"STARTCHAR U{character:04X}",
                f"ENCODING {character}",
                f"SWIDTH {advance * 1000 // size} 0",
                f"DWIDTH {advance * zoom} 0",
                f"BBX {wide} {len(rows) * zoom} {left * zoom} {-bottom * zoom}",
                "BITMAP",
                *(f"{row << digits * 4 - wide:0{digits}X}" for row in rows for _ in range(zoom)),
                "ENDCHAR",
            ]
        large, up, down = size * zoom, 10 * zoom, 3 * zoom
        head = [
            "STARTFONT 2.1",
            f"FONT -doma-{name}-medium-r-normal--{large}-{large * 10}-72-72-p-0-iso10646-1",
            f"SIZE {large} 72 72",
            f"FONTBOUNDINGBOX {large * 2} {up + down} 0 {-down}",
            "STARTPROPERTIES 5",
            f"PIXEL_SIZE {large}",
            f"FONT_ASCENT {up}",
            f"FONT_DESCENT {down}",
            'CHARSET_REGISTRY "ISO10646"',
            'CHARSET_ENCODING "1"',
            "ENDPROPERTIES",
            f"CHARS {texts.count('ENDCHAR')}",
        ]
        return "\n".join([*head, *texts, "ENDFONT", ""])

    def _advance(self, number: int, size: int) -> int:
        """What the outline says about the room of a letter."""
        data = self.data
        units = struct.unpack(">H", data[self.tables["head"] + 18 : self.tables["head"] + 20])[0]
        long = struct.unpack(">H", data[self.tables["hhea"] + 34 : self.tables["hhea"] + 36])[0]
        at = self.tables["hmtx"] + 4 * min(number, long - 1)
        return int(struct.unpack(">H", data[at : at + 2])[0] * size / units + 0.5)

    def picture(self, character: str, size: int) -> tuple[int, list[tuple[int, int, int]]]:
        """How far it is to the next letter, and the dark pixels in runs: x, y from the line they stand on, and length."""
        data, number = self.data, self.numbers.get(ord(character), 0)
        for first, last, at in self.sizes[size]:
            if first <= number <= last:
                break
        else:
            # Not every character is there in pixels, and the space is one of them.
            return (self._advance(number, size), []) if character.isspace() else self.picture("?", size)
        _, _, pictures = struct.unpack(">HHI", data[at : at + 8])
        offset = struct.unpack(">I", data[at + 8 + 4 * (number - first) : at + 12 + 4 * (number - first)])[0]
        at = self.tables["EBDT"] + pictures + offset
        height, width, left, top, advance = struct.unpack(">BBbbB", data[at : at + 5])
        bits = int.from_bytes(data[at + 5 : at + 5 + (width * height + 7) // 8], "big") << 1
        bits >>= 1 + -(width * height) % 8
        runs = []
        for y in range(height):
            row = f"{bits >> (height - 1 - y) * width & (1 << width) - 1:0{width}b}" if width else ""
            x = 0
            while (x := row.find("1", x)) >= 0:
                end = row.find("0", x) if "0" in row[x:] else width
                runs.append((left + x, y - top, end - x))
                x = end
        return advance, runs


class Pen:
    """Draws one picture. Everything is in the pixels of the design, and lands on whole pixels of the display."""

    fonts: Path
    letters: dict[bool, Letters]

    def __init__(self, width: float, height: float, scale: float) -> None:
        self.scale = scale
        self.width, self.height = self.px(width), self.px(height)
        self.parts: list[str] = []
        # A fine line
        self.line = max(1, self.px(1))

    @classmethod
    def use(cls, fonts: Path) -> None:
        cls.fonts = fonts
        cls.letters = {bold: Letters(fonts / name) for bold, name in ((False, "tahoma.ttf"), (True, "tahomabd.ttf"))}

    def px(self, length: float) -> int:
        return int(length * self.scale + 0.5)

    def _box(self, left: int, top: int, right: int, bottom: int, color: str) -> None:
        box = f'x="{left}" y="{top}" width="{right - left}" height="{bottom - top}"'
        self.parts.append(f'<rect {box} fill="{color}" shape-rendering="crispEdges"/>')

    def box(self, x: float, y: float, width: float, height: float, color: str) -> None:
        self._box(self.px(x), self.px(y), self.px(x + width), self.px(y + height), color)

    def edge(self, x: float, y: float, width: float, height: float, *lines: tuple[str, str]) -> None:
        """Lines around a box, from the outer one to the inner one: the color at the top and left, then the other one."""
        left, top, right, bottom = self.px(x), self.px(y), self.px(x + width), self.px(y + height)
        for lit, dark in lines:
            self._box(left, top, right, top + self.line, lit)
            self._box(left, top, left + self.line, bottom, lit)
            self._box(left, bottom - self.line, right, bottom, dark)
            self._box(right - self.line, top, right, bottom, dark)
            left, top, right, bottom = left + self.line, top + self.line, right - self.line, bottom - self.line

    def fade(self, x: float, y: float, width: float, height: float, *colors: str, down: bool = False) -> None:
        name = f"f{len(self.parts)}"
        stops = "".join(f'<stop offset="{i / (len(colors) - 1)}" stop-color="{c}"/>' for i, c in enumerate(colors))
        way = 'x1="0" y1="0" x2="0" y2="1"' if down else ""
        self.parts.append(f'<linearGradient id="{name}" {way}>{stops}</linearGradient>')
        self.box(x, y, width, height, f"url(#{name})")

    def dialog(self, color: dict[str, str]) -> None:
        """The whole picture as a window with a banner. The line below that is there, but no title and no banner."""
        width, height = self.width / self.scale, self.height / self.scale
        self.box(0, 0, width, height, color["face"])
        self.edge(0, 0, width, height, (color["face"], color["dark"]), (color["light"], color["shadow"]))
        self.fade(4, 4, width - 8, 18, color["title-from"], color["title-to"])
        self.box(4, 118, width - 8, 1, color["shadow"])

    def put(self, x: float, y: float, width: float, drawing: str, view: str) -> None:
        """A drawing with a grid of its own, such as an icon."""
        place = f'x="{self.px(x)}" y="{self.px(y)}" width="{self.px(width)}" height="{self.px(width)}"'
        self.parts.append(f'<svg {place} viewBox="{view}">{drawing}</svg>')

    def shape(self, drawing: str) -> None:
        self.parts.append(f'<g transform="scale({self.scale})">{drawing}</g>')

    def text(self, x: float, line: float, text: str, color: str, size: int = 12, bold: bool = False) -> None:
        """`line` is what the letters stand on. Small ones are pixel by pixel as the font has them, if the display allows it."""
        letters = self.letters[bold]
        if self.scale == int(self.scale) and size in letters.sizes:
            path, zoom = [], int(self.scale)
            for character in text:
                advance, runs = letters.picture(character, size)
                path += (f"M{(x + left) * zoom} {(line + top) * zoom}h{run * zoom}v{zoom}h{-run * zoom}z" for left, top, run in runs)
                x += advance
            self.parts.append(f'<path fill="{color}" shape-rendering="crispEdges" d="{"".join(path)}"/>')
            return
        safe = text.replace("&", "&amp;").replace("<", "&lt;")
        style = f'font-family="Tahoma" font-size="{size * self.scale}" font-weight="{700 if bold else 400}"'
        self.parts.append(f'<text x="{self.px(x)}" y="{self.px(line)}" {style} fill="{color}">{safe}</text>')

    def wide(self, text: str, size: int = 12, bold: bool = False) -> int:
        return sum(self.letters[bold].picture(character, size)[0] for character in text)

    def save(self, to: Path) -> None:
        to.parent.mkdir(parents=True, exist_ok=True)
        size = f'width="{self.width}" height="{self.height}"'
        names = 'xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"'
        fonts = ["--skip-system-fonts", "--use-fonts-dir", str(self.fonts)]
        drawing = f"<svg {names} {size}>{''.join(self.parts)}</svg>".encode()
        subprocess.run(["resvg", "--resources-dir", str(self.fonts), *fonts, "-", str(to)], input=drawing, check=True)
