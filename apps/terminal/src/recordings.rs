//! What real programs have written, and what the screen shows of it.
//!
//! `tests/recordings/*.raw` is all that a program has sent to a terminal of 80 columns and 24 rows. The text beside it is what
//! `tmux`, another terminal, made of the same bytes. Record more with `tmux pipe-pane -O` and `tmux capture-pane -p`.

use std::{fs, path::Path, sync::Arc};

use alacritty_terminal::{
    Term,
    grid::{Dimensions, Scroll},
    vte::ansi::{Processor, StdSyncHandler},
};
use doma_toolkit::{CellRow, Look, text_of};

use crate::{
    colors::{Ground, Palette},
    feed::Ear,
    screen::{self, Light, Over},
    settings::Settings,
    shell::Room,
};

struct Screen {
    term: Term<Ear>,
    reader: Processor<StdSyncHandler>,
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
            reader: Processor::new(),
            palette: Palette::new(Ground::White, Look::built_in()),
            rows: Vec::new(),
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.reader.advance(&mut self.term, bytes);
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

#[test]
fn nothing_that_a_program_writes_or_a_person_does_breaks_the_screen() {
    let mut dice = Dice(0x0d0a_2026);
    let pieces: Vec<Vec<u8>> = [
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
    .collect();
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
#[ignore = "measures, and proves nothing"]
fn speed_of_reading() {
    let line = "The quick brown fox jumps over the lazy dog, and 0123456789 more words follow it to the end.\r\n";
    let plain = line.repeat(100_000_000 / line.len());
    let colored = "\x1b[1;32mgreen\x1b[0m and \x1b[38;5;200mpink\x1b[0m and \x1b[4mline\x1b[0m\r\n"
        .repeat(300_000);
    for (name, text) in [("plain", plain), ("colored", colored)] {
        let mut screen = Screen::new();
        let start = std::time::Instant::now();
        for part in text.as_bytes().chunks(65536) {
            screen.write(part);
        }
        let took = start.elapsed();
        println!(
            "{name}: {:.0} MB/s",
            text.len() as f64 / 1e6 / took.as_secs_f64()
        );
    }
}
