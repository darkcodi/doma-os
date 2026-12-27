//! What real programs have written, and what the screen shows of it.
//!
//! `tests/recordings/*.raw` is all that a program has sent to a terminal of 80 columns and 24 rows. The text beside it is what
//! `tmux`, another terminal, made of the same bytes. Record more with `tmux pipe-pane -O` and `tmux capture-pane -p`.

use std::{fs, path::Path, sync::Arc};

use alacritty_terminal::{
    Term,
    grid::{Dimensions, Scroll},
    index::Line,
    term::cell::Cell,
    vte::ansi::{Processor, StdSyncHandler},
};
use doma_toolkit::{CellRow, Look, text_of};

use crate::{
    colors::{Ground, Palette},
    feed::Ear,
    guard::Guard,
    reader::Reader,
    screen::{self, Light, Over},
    settings::Settings,
    shell::Room,
};

struct Screen {
    term: Term<Ear>,
    reader: Reader,
    palette: Palette,
    rows: Vec<Arc<CellRow>>,
}

fn room(columns: usize, rows: usize) -> Room {
    Room {
        columns,
        rows,
        cell: (8, 17),
    }
}

impl Screen {
    fn new() -> Screen {
        let settings = Settings::default().for_emulation();
        Screen {
            term: Term::new(settings, &room(80, 24), Ear::new(|_| ())),
            reader: Reader::default(),
            palette: Palette::new(Ground::White, Look::built_in()),
            rows: Vec::new(),
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.reader.read(bytes, &mut self.term);
    }

    /// Draws everything that is in sight, as the window does.
    fn look(&mut self) -> String {
        let first = self.term.history_size() - self.term.grid().display_offset();
        let lines = first..first + self.term.screen_lines();
        let light = Light {
            front: true,
            lit: true,
        };
        let (rows, _) = screen::rows(
            &self.term,
            lines,
            &self.palette,
            &Over::default(),
            light,
            &self.rows,
        );
        self.rows = rows;
        text_of(&self.rows)
    }
}

#[test]
fn programs_look_as_in_other_terminals() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings");
    let mut count = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|end| end != "raw") {
            continue;
        }
        let expected = fs::read_to_string(path.with_extension("txt")).unwrap();
        let bytes = fs::read(&path).unwrap();
        // However the bytes arrive, the screen is the same.
        for at_once in [bytes.len(), 1, 7, 100] {
            let mut screen = Screen::new();
            for part in bytes.chunks(at_once) {
                screen.write(part);
                if at_once > 1 {
                    screen.look();
                }
            }
            assert_eq!(
                screen.look(),
                expected.trim_end(),
                "{} in parts of {at_once}",
                path.display()
            );
        }
        count += 1;
    }
    assert_eq!(count, 6);
}

/// The same numbers each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }
}

fn pieces() -> Vec<Vec<u8>> {
    [
        "\x1b[",
        "\x1b]",
        "\x1b]8;;http://a.b/",
        "\x1b\\",
        "\x07",
        "\x1bP",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b[2J",
        "\x1b[3J",
        "\x1b[?2026h",
        "\x1b[?2026l",
        "\x1b[5;10r",
        "\x1b[r",
        "\x1b[999;999H",
        "\x1b[H",
        "\x1bM",
        "\x1b[99L",
        "\x1b[99M",
        "\x1b[99P",
        "\x1b[99@",
        "\x1b[99X",
        "\x1bc",
        "\x1b7",
        "\x1b8",
        "\x1b[?7l",
        "\x1b[?7h",
        "\x1b[4h",
        "\x1b[4l",
        "\x1b[>31u",
        "\x1b[<99u",
        "\x1b[38;2;1;2;3m",
        "\x1b[48;5;200m",
        "\x1b[7m",
        "\x1b[4:3m",
        "\x1b[0m",
        "\x1b#8",
        "\t",
        "\r",
        "\n",
        "\r\n",
        "日本",
        "👨‍👩‍👧",
        "e\u{301}\u{302}\u{303}",
        "\u{200d}\u{fe0f}",
        "\u{202e}abc",
        "\x1b(0qqq\x1b(B",
        "the quick brown fox ",
        "\x1b]0;a title\x07",
        "\x1b]52;c;aGVsbG8=\x07",
        "\x1b]4;1;?\x07",
        "\x1b]4;7;#123456\x07",
        "\x1b[6n",
        "\x1b[99b",
        "\x1b[2 q",
        "\x1b[99999999999999S",
        "\x1b[-1;-1H",
        "\x1b[;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;m",
    ]
    .iter()
    .map(|piece| piece.as_bytes().to_vec())
    .chain([
        vec![0xff, 0xfe],
        vec![0xc3],
        vec![0xe2, 0x82],
        vec![0x9b],
        vec![0; 9],
    ])
    .collect()
}

#[test]
fn nothing_that_a_program_writes_or_a_person_does_breaks_the_screen() {
    let mut dice = Dice(0x0d0a_2026);
    let pieces = pieces();
    for _ in 0..25 {
        let mut screen = Screen::new();
        for _ in 0..200 {
            for _ in 0..dice.roll(12) {
                let piece = &pieces[dice.roll(pieces.len())];
                screen.write(piece);
                if dice.roll(6) == 0 {
                    screen.write(&[dice.roll(256) as u8]);
                }
            }
            match dice.roll(8) {
                0 => screen
                    .term
                    .resize(room(2 + dice.roll(150), 1 + dice.roll(60))),
                1 => screen
                    .term
                    .scroll_display(Scroll::Delta(dice.roll(40) as i32 - 20)),
                _ => {}
            }
            let height = screen.term.screen_lines();
            screen.look();
            assert_eq!(screen.rows.len(), height);
            let columns = screen.term.columns();
            assert!(screen.rows.iter().all(|row| row.cells.len() <= columns));
        }
    }
}

#[test]
fn letters_with_thousands_of_accents_stay_small() {
    let mut screen = Screen::new();
    screen.write("e".as_bytes());
    for _ in 0..10_000 {
        screen.write("\u{301}".as_bytes());
    }
    screen.write(b"nd");
    let text = screen.look();
    assert!(text.starts_with('e') && text.ends_with("nd"));
    assert!(text.len() < 200, "{} bytes", text.len());
}

/// `cargo test -p doma-terminal --release -- --ignored --nocapture speed`
#[test]
fn a_letter_repeats_as_often_as_there_is_room() {
    let mut screen = Screen::new();
    screen.write(b"-\x1b[79b=\x1b[9b\r\n");
    assert_eq!(
        screen.look(),
        format!("{}\n{}", "-".repeat(80), "=".repeat(10))
    );
    // 130 million letters from 16 kilobytes, and what comes after them is still there.
    for picture in [&b""[..], b"\x1b[?2026h"] {
        let mut screen = Screen::new();
        screen.write(picture);
        screen.write(&b"\x1b[65535b".repeat(2000));
        screen.write(b"a");
        screen.write(&b"\x1b[65535b".repeat(2000));
        screen.write(b"\x1b[?2026l\r\nthe end");
        assert!(screen.look().ends_with("a\nthe end"));
        assert!(screen.term.history_size() < 1000);
    }
    // Real letters are never too many.
    let mut screen = Screen::new();
    screen.write(&b"a".repeat(80 * 1000));
    assert_eq!(screen.term.history_size(), 1000 - 24);
}

#[test]
#[ignore = "measures, and proves nothing"]
fn speed_of_reading() {
    let line = "The quick brown fox jumps over the lazy dog, and 0123456789 more words follow it to the end.\r\n";
    let plain = line.repeat(100_000_000 / line.len());
    let colored = "\x1b[1;32mgreen\x1b[0m and \x1b[38;5;200mpink\x1b[0m and \x1b[4mline\x1b[0m\r\n"
        .repeat(300_000);
    for (name, text) in [("plain", plain), ("colored", colored)] {
        for is_short in [false, true, false, true] {
            let mut screen = Screen::new();
            let mut parser = Processor::<StdSyncHandler>::new();
            let start = std::time::Instant::now();
            for part in text.as_bytes().chunks(4096) {
                match is_short {
                    true => screen.write(part),
                    false => parser.advance(&mut Guard::new(&mut screen.term, part.len()), part),
                }
            }
            let speed = text.len() as f64 / 1e6 / start.elapsed().as_secs_f64();
            println!("{name}, short way {is_short}: {speed:.0} MB/s");
        }
    }
}

/// All cells, where the cursor is, how it writes, and what is switched on. Links without a name get a number that counts on
/// for all terminals, so only their address counts.
fn everything(term: &Term<Ear>) -> impl PartialEq + use<> {
    let grid = term.grid();
    let of = |cell: &Cell| {
        let address = cell.hyperlink().map(|link| link.uri().to_string());
        let accents = cell.zerowidth().map(<[char]>::to_vec);
        (cell.c, cell.fg, cell.bg, cell.flags, accents, address)
    };
    let lines = term.topmost_line().0..=term.bottommost_line().0;
    let cells = lines.map(|line| grid[Line(line)].into_iter().map(of).collect::<Vec<_>>());
    let cursor = &grid.cursor;
    let cursor = (cursor.point, of(&cursor.template), cursor.input_needs_wrap);
    (cells.collect::<Vec<_>>(), cursor, *term.mode())
}

/// The shortcut for plain letters must not be told from the long way.
#[test]
fn the_short_way_leads_to_the_same_cells() {
    let mut dice = Dice(0x2026_1227);
    let mut pieces = pieces();
    // What becomes of a broken letter depends on where a part ends, also without the shortcut.
    pieces.retain(|piece| std::str::from_utf8(piece).is_ok());
    for run in [
        "plain letters ",
        "a much longer run of plain letters that goes on and on, over the end of a row ",
        "\r\n",
        "\n",
    ] {
        pieces.extend(std::iter::repeat_n(run.as_bytes().to_vec(), 25));
    }
    for round in 0..400 {
        let mut short = Screen::new();
        let mut long = Screen::new();
        let mut parser = Processor::<StdSyncHandler>::new();
        let columns = 2 + dice.roll(100);
        short.term.resize(room(columns, 10));
        long.term.resize(room(columns, 10));
        for _ in 0..40 {
            let mut text = Vec::new();
            for _ in 0..dice.roll(12) {
                text.extend(&pieces[dice.roll(pieces.len())]);
            }
            let cut = dice.roll(text.len() + 1);
            for part in [&text[..cut], &text[cut..]] {
                short.write(part);
                let bytes = part.len() + parser.sync_bytes_count();
                parser.advance(&mut Guard::new(&mut long.term, bytes), part);
            }
            let same = everything(&short.term) == everything(&long.term);
            assert!(same, "round {round}: {:?}", String::from_utf8_lossy(&text));
        }
    }
}
