"""Doma's pointers as a theme, for apps that load the pictures themselves: those for X11, and others that are older than the
protocol for asking the compositor. The compositor has the drawings, so they are taken from there.

pointers.py ART.RS OUT      The folder for the theme, such as share/icons/doma
"""

import re
import struct
import sys
from pathlib import Path

rows = {
    name: re.findall(r'"([.#w]+)"', body)
    for name, body in re.findall(r"const (\w+): Rows = &\[(.*?)\];", Path(sys.argv[1]).read_text(), re.S)
}
theme = Path(sys.argv[2])

Rows = list[str]
turned = lambda art: ["".join(line) for line in zip(*art)]
mirrored = lambda art: [line[::-1] for line in art]


def beside(sign: Rows, left: int, top: int) -> Rows:
    """The arrow with a small sign."""
    arrow = rows["ARROW"]
    width, height = max(len(arrow[0]), left + len(sign[0])), max(len(arrow), top + len(sign))
    made = [list(line.ljust(width, ".")) for line in arrow] + [["."] * width for _ in range(height - len(arrow))]
    for y, line in enumerate(sign):
        for x, letter in enumerate(line):
            made[top + y][left + x] = letter if letter != "." else made[top + y][left + x]
    return ["".join(line) for line in made]


def doubled(art: Rows) -> Rows:
    """Twice as large, with steps half as high along slants, as the compositor does it."""
    at = lambda x, y: art[y][x] if 0 <= y < len(art) and 0 <= x < len(art[0]) else "."

    def quarter(x: int, y: int) -> str:
        left, top, dx, dy = x // 2, y // 2, x % 2 * 2 - 1, y % 2 * 2 - 1
        side, above = at(left + dx, top), at(left, top + dy)
        if side == above and side != at(left - dx, top) and above != at(left, top - dy):
            return side
        return at(left, top)

    return ["".join(quarter(x, y) for x in range(2 * len(art[0]))) for y in range(2 * len(art))]


COLORS = {".": 0, "#": 0xFF000000, "w": 0xFFFFFFFF}


def image(size: int, art: Rows, tip: tuple[int, int]) -> bytes:
    header = struct.pack("<9I", 36, 0xFFFD0002, size, 1, len(art[0]), len(art), *tip, 0)
    return header + struct.pack(f"<{len(art) * len(art[0])}I", *(COLORS[letter] for line in art for letter in line))


def write(names: str, art: Rows, tip: tuple[int, int] | None = None) -> None:
    x, y = tip or (len(art[0]) // 2, len(art) // 2)
    images = [image(24, art, (x, y)), image(48, doubled(art), (2 * x, 2 * y))]
    parts, at = [], 16 + 12 * len(images)
    for size, one in zip((24, 48), images):
        parts.append(struct.pack("<3I", 0xFFFD0002, size, at))
        at += len(one)
    first, *others = names.split()
    (theme / "cursors" / first).write_bytes(b"".join([b"Xcur", struct.pack("<3I", 16, 0x10000, len(images)), *parts, *images]))
    for name in others:
        (theme / "cursors" / name).symlink_to(first)


(theme / "cursors").mkdir(parents=True)
(theme / "index.theme").write_text("[Icon Theme]\nName=Doma\nComment=White with a dark line, as on the desktop\n")

ARROW, TIP = rows["ARROW"], (0, 0)
write("default left_ptr arrow top_left_arrow left_arrow context-menu zoom-in zoom-out", ARROW, TIP)
write("progress left_ptr_watch half-busy", beside(rows["SMALL_HOURGLASS"], 12, 12), TIP)
write("copy dnd-ask", beside(rows["PLUS"], 11, 12), TIP)
write("alias link", beside(rows["LINK"], 11, 12), TIP)
write("help question_arrow whats_this", beside(rows["QUESTION"], 11, 1), TIP)
write("pointer hand2 hand1 hand pointing_hand", rows["HAND"], (5, 0))
write("wait watch", rows["HOURGLASS"])
write("text xterm ibeam", rows["BEAM"])
write("vertical-text", turned(rows["BEAM"]))
write("crosshair cross cell plus", rows["CROSS"])
write("grab openhand", rows["OPEN"])
write("grabbing closedhand", rows["CLOSED"])
write("not-allowed crossed_circle forbidden no-drop circle", rows["NO"])
write("move fleur all-scroll size_all all-resize", rows["ALL_WAYS"])
write("ew-resize e-resize w-resize col-resize h_double_arrow sb_h_double_arrow left_side right_side size_hor split_h", rows["SIDEWAYS"])
write("ns-resize n-resize s-resize row-resize v_double_arrow sb_v_double_arrow top_side bottom_side size_ver split_v", turned(rows["SIDEWAYS"]))
write("nwse-resize nw-resize se-resize bd_double_arrow top_left_corner bottom_right_corner size_fdiag", rows["SLANTED"])
write("nesw-resize ne-resize sw-resize fd_double_arrow top_right_corner bottom_left_corner size_bdiag", mirrored(rows["SLANTED"]))
