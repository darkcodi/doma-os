//! Small signs, pixel by pixel, as the design draws them. [`DrawCx::pixels`](crate::DrawCx::pixels) says what the letters
//! mean, and [`size`] how large one is.
//!
//! ```
//! use doma_toolkit::signs;
//! assert_eq!(signs::size(signs::DOWN), (7.0, 4.0));
//! ```

/// A row for each line of pixels.
pub type Sign = &'static [&'static str];

pub const MINIMIZE: Sign = &["######", "######"];
pub const MAXIMIZE: Sign = &[
    "#########",
    "#########",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#########",
];
pub const RESTORE: Sign = &[
    "..######", "..######", "..#....#", "######.#", "######.#", "#....###", "#....#..", "#....#..",
    "######..",
];
pub const CLOSE: Sign = &[
    "##....##", ".##..##.", "..####..", "...##...", "..####..", ".##..##.", "##....##",
];
/// The triangles of scroll bars and drop-downs.
pub const UP: Sign = &["...c", "..ccc", ".ccccc", "ccccccc"];
pub const DOWN: Sign = &["ccccccc", ".ccccc", "..ccc", "...c"];
/// Beside a tool that opens a menu.
pub const DROP: Sign = &["ccccc", ".ccc", "..c"];
/// Opens a menu beside it.
pub const RIGHT: Sign = &["c", "cc", "ccc", "cccc", "ccc", "cc", "c"];
pub const LEFT: Sign = &["...c", "..cc", ".ccc", "cccc", ".ccc", "..cc", "...c"];
pub const TICK: Sign = &[
    "......c", ".....cc", "c...ccc", "cc.ccc", "ccccc", ".ccc", "..c",
];
/// The one of several that is chosen, in a menu.
pub const DOT: Sign = &[".cccc", "cccccc", "cccccc", "cccccc", "cccccc", ".cccc"];
/// Sorted by this column, and the other way round.
pub const SORT_UP: Sign = &[
    "...gw", "..g.w", "..g..w", ".g...w", ".g....w", "g.....w", "wwwwwwww",
];
pub const SORT_DOWN: Sign = &[
    "gggggggw", "g.....w", ".g....w", ".g...w", "..g..w", "..g.w", "...gw",
];
/// The boxes of a tree.
pub const PLUS: Sign = &[
    "ggggggggg",
    "gwwwwwwwg",
    "gwww#wwwg",
    "gwww#wwwg",
    "gw#####wg",
    "gwww#wwwg",
    "gwww#wwwg",
    "gwwwwwwwg",
    "ggggggggg",
];
pub const MINUS: Sign = &[
    "ggggggggg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gw#####wg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "ggggggggg",
];
/// The corner that resizes the window.
pub const CORNER: Sign = &[
    "............w",
    "...........wg",
    "..........wgg",
    ".........wgg.",
    "........wgg.w",
    ".......wgg.wg",
    "......wgg.wgg",
    ".....wgg.wgg.",
    "....wgg.wgg.w",
    "...wgg.wgg.wg",
    "..wgg.wgg.wgg",
    ".wgg.wgg.wgg.",
    ".............",
];
/// Hangs on the pointer while something is dragged: it will also stay where it was.
pub const COPIES: Sign = &[
    "#########",
    "#wwwwwww#",
    "#www#www#",
    "#www#www#",
    "#w#####w#",
    "#www#www#",
    "#www#www#",
    "#wwwwwww#",
    "#########",
];
/// It can't be dropped here.
pub const REFUSED: Sign = &[
    "...#####...",
    ".##wwwww##.",
    ".#wwwww###.",
    "#wwwww###w#",
    "#wwww###ww#",
    "#www###www#",
    "#ww###wwww#",
    "#w###wwwww#",
    ".###wwwww#.",
    ".##wwwww##.",
    "...#####...",
];
/// Closes a pane.
pub const SHUT: Sign = &["c....c", ".c..c.", "..cc..", "..cc..", ".c..c.", "c....c"];
/// The version you are at, in History.
pub const HERE: Sign = &["n", "nn", "nnn", "nnnn", "nnn", "nn", "n"];
/// A round choice.
pub const ROUND: Sign = &[
    "....gggg",
    "..ggddddgg",
    ".gddwwwwddw",
    ".gdwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    ".gdwwwwwwfw",
    ".gffwwwwffw",
    "..wwffffww",
    "....wwww",
];
/// What is white in it, for while it is pressed.
pub const ROUND_INSIDE: Sign = &[
    "",
    "",
    "....cccc",
    "...cccccc",
    "..cccccccc",
    "..cccccccc",
    "..cccccccc",
    "..cccccccc",
    "...cccccc",
    "....cccc",
];
/// The point in the middle of the chosen one.
pub const POINT: Sign = &[".cc.", "cccc", "cccc", ".cc."];

/// How wide and high a sign is, in logical pixels.
pub fn size(sign: Sign) -> (f32, f32) {
    let wide = sign.iter().map(|row| row.len()).max().unwrap_or(0);
    (wide as f32, sign.len() as f32)
}
