//! What each set plays for each event. The table in the crate's description says which shape an event has.

use crate::{
    Event, Paper, Set, Sound,
    room::{Filter, Room},
    synth::{Body, Piece, Stroke, note},
};

/// One sound, before it is made as loud as the others.
pub fn play(set: Set, event: Event) -> Sound {
    let (mut piece, room) = match set {
        Set::Bells => (
            bells(event),
            Room {
                seconds: 1.3,
                share: 0.22,
                size: 1.0,
            },
        ),
        Set::Piano => (
            piano(event),
            Room {
                seconds: 1.9,
                share: 0.26,
                size: 1.7,
            },
        ),
        Set::Glass => (
            glass(event),
            Room {
                seconds: 0.4,
                share: 0.12,
                size: 1.0,
            },
        ),
    };
    let room = if event == Event::Trash { DRY } else { room };
    room.around(&mut piece.sound);
    finish(piece.sound)
}

/// Paper sounds like paper only if nothing rings after it.
const DRY: Room = Room {
    seconds: 0.2,
    share: 0.07,
    size: 1.0,
};

/// What the Trash is in every set.
const PAPER: Paper = Paper::Basket;

/// One way to empty the Trash, before it is made as loud as the others.
pub fn paper(paper: Paper) -> Sound {
    let mut piece = trash(paper);
    DRY.around(&mut piece.sound);
    finish(piece.sound)
}

fn trash(paper: Paper) -> Piece {
    let mut piece;
    match paper {
        Paper::Crumple => {
            piece = Piece::new(0.6);
            piece.crumple(0.0, 0.32, 44, 0.5);
            piece.crumple(0.28, 0.22, 11, 0.25);
        }
        Paper::Basket => {
            piece = Piece::new(1.0);
            piece.crumple(0.0, 0.34, 36, 0.45);
            piece.crumple(0.28, 0.26, 26, 0.5);
            piece.crumple(0.52, 0.16, 7, 0.2);
            // It hits the bottom, and once more.
            piece.rustle(0.77, 0.08, [420.0, 240.0], 0.55, 0.0);
            piece.crumple(0.77, 0.06, 5, 0.12);
            piece.rustle(0.88, 0.06, [460.0, 280.0], 0.22, 0.1);
        }
        Paper::Slide => {
            piece = Piece::new(0.9);
            piece.slide(0.0, 0.44, [1700.0, 4200.0], 0.3, -0.35);
            piece.slide(0.2, 0.42, [2000.0, 4800.0], 0.35, 0.0);
            piece.slide(0.42, 0.46, [3800.0, 1500.0], 0.3, 0.35);
        }
    }
    piece
}

/// Takes away what a laptop can't play, and lets the end fade to nothing.
fn finish(mut sound: Sound) -> Sound {
    let length = sound.len();
    let fade = (length / 3).min(crate::samples(0.5));
    for side in &mut sound.sides {
        *side = Filter::above(170.0).all(side);
        for (i, value) in side.iter_mut().rev().take(fade).enumerate() {
            let part = i as f32 / fade as f32;
            *value *= part * part * (3.0 - 2.0 * part);
        }
        // Twenty samples are less than half a thousandth of a second.
        for (i, value) in side.iter_mut().take(20).enumerate() {
            *value *= i as f32 / 20.0;
        }
        debug_assert_eq!(side.len(), length);
    }
    sound
}

impl Piece {
    /// Strikes these notes together, from the left to the right.
    fn chord(&mut self, body: &Body, notes: &[&str], stroke: Stroke) {
        self.roll(body, notes, stroke, 0.0);
    }

    /// Strikes them one after the other, `apart` seconds from each other.
    fn roll(&mut self, body: &Body, notes: &[&str], stroke: Stroke, apart: f32) {
        let last = (notes.len() as f32 - 1.0).max(1.0);
        for (i, name) in notes.iter().enumerate() {
            let i = i as f32;
            let place = stroke.place + 0.35 * (i / last * 2.0 - 1.0) * f32::from(notes.len() > 1);
            let stroke = Stroke {
                at: stroke.at + i * apart,
                ..stroke
            };
            self.strike(body, note(name), stroke.place(place));
        }
    }

    /// Notes with their moments and their strengths. High ones are on the right, as on a piano.
    fn tune(&mut self, body: &Body, notes: &[(&str, f32, f32)]) {
        for (name, when, strength) in notes {
            let place = (note(name) / 600.0).log2() * 0.3;
            let stroke = Stroke::at(*when).strength(*strength).place(place);
            self.strike(body, note(name), stroke);
        }
    }

    /// A knock with something soft, of this height.
    fn knock(&mut self, hertz: f32, at: f32, strength: f32) {
        self.strike(&Body::wood(), hertz, Stroke::at(at).strength(strength));
    }
}

fn bells(event: Event) -> Piece {
    let bell = Body::bell();
    let at = Stroke::at;
    let mut piece;
    match event {
        // Fifths on top of each other, over a chord that opens like a door with light behind it.
        Event::Start => {
            piece = Piece::new(3.4);
            piece.strings(&["D4", "A4", "E5", "F#5"], 0.0, [1.0, 0.7, 1.7], 0.10);
            piece.chord(&bell, &["D4", "A4"], at(0.02).strength(0.8));
            piece.chord(&bell, &["E5", "B5"], at(0.46).strength(0.42));
            piece.chord(&bell, &["F#5", "C#6"], at(1.02).strength(0.46));
        }
        Event::Leave => {
            piece = Piece::new(1.9);
            piece.strings(&["D4", "A4", "E5"], 0.0, [0.35, 0.3, 1.2], 0.09);
            piece.chord(&bell, &["E5", "B5"], at(0.02).strength(0.5));
            piece.chord(&bell, &["D4", "A4"], at(0.42).strength(0.8));
        }
        Event::Question => {
            piece = Piece::new(0.85);
            piece.strike(
                &bell,
                note("A4"),
                at(0.0).strength(0.8).place(-0.2).until(0.15),
            );
            piece.chord(&bell, &["E5", "B5"], at(0.14).strength(0.7));
        }
        Event::Warning => {
            piece = Piece::new(0.85);
            piece.chord(&bell, &["D5", "F5"], at(0.0).strength(0.7).until(0.17));
            piece.chord(&bell, &["D5", "F5"], at(0.19).strength(0.9));
        }
        Event::Wrong => {
            piece = Piece::new(1.1);
            piece.chord(&bell, &["F4", "B4"], at(0.0).strength(0.7).until(0.15));
            piece.chord(&bell, &["Bb3", "E4", "F4"], at(0.17).strength(0.9));
        }
        Event::Notification => {
            piece = Piece::new(0.75);
            piece.strike(
                &bell,
                note("D6"),
                at(0.0).strength(0.35).place(0.3).until(0.09),
            );
            piece.strike(&bell, note("A5"), at(0.075).strength(0.8));
        }
        Event::Plugged => {
            piece = Piece::new(0.55);
            piece.knock(330.0, 0.0, 0.8);
            piece.strike(&bell, note("D5"), at(0.07).strength(0.6));
        }
        Event::Unplugged => {
            piece = Piece::new(0.34);
            piece.strike(&bell, note("D5"), at(0.0).strength(0.6).until(0.10));
            piece.knock(280.0, 0.13, 0.8);
        }
        Event::BatteryLow => {
            piece = Piece::new(1.25);
            for (name, when, strength) in RUNS_DOWN {
                piece.strike(&bell, note(name), at(when).strength(strength));
            }
        }
        Event::Trash => piece = trash(PAPER),
        Event::Locked => {
            piece = Piece::new(0.42);
            let stroke = at(0.0).strength(0.5).until(0.17);
            piece.roll(&bell, &["A5", "F#5", "D5"], stroke, 0.035);
            piece.knock(420.0, 0.19, 0.6);
            piece.knock(330.0, 0.25, 0.7);
        }
        Event::Unlocked => {
            piece = Piece::new(0.62);
            piece.knock(330.0, 0.0, 0.7);
            piece.knock(420.0, 0.06, 0.6);
            piece.roll(&bell, &["D5", "F#5", "A5"], at(0.12).strength(0.5), 0.035);
        }
    }
    piece
}

/// Each comes later than one expects, and is softer.
const RUNS_DOWN: [(&str, f32, f32); 3] = [("A4", 0.0, 0.8), ("F4", 0.2, 0.62), ("D4", 0.47, 0.5)];

fn piano(event: Event) -> Piece {
    let piano = Body::piano();
    let glass = Body::glass();
    let pluck = Body::pluck(0.5);
    let at = Stroke::at;
    let mut piece;
    match event {
        // Only upwards, faster and faster, to the one note that doesn't belong to D. Then it settles, and light falls in.
        Event::Start => {
            piece = Piece::new(3.8);
            piece.strings(&["D4", "E4", "B4"], 0.0, [0.9, 0.3, 0.9], 0.10);
            piece.strings(&["D4", "F#4", "A4", "E5"], 1.1, [0.8, 0.6, 1.3], 0.11);
            piece.tune(
                &piano,
                &[
                    ("D4", 0.02, 0.8),
                    ("A4", 0.38, 0.6),
                    ("B4", 0.66, 0.55),
                    ("E5", 0.84, 0.6),
                    ("G#5", 1.12, 0.45),
                    ("D4", 1.64, 0.5),
                    ("F#5", 1.66, 0.4),
                    ("A5", 1.68, 0.55),
                ],
            );
            piece.tune(&glass, &[("E6", 2.08, 0.2), ("A6", 2.4, 0.12)]);
        }
        // The same way back.
        Event::Leave => {
            piece = Piece::new(2.0);
            piece.strings(&["D4", "A4", "E5"], 0.0, [0.4, 0.3, 1.3], 0.08);
            piece.tune(
                &piano,
                &[
                    ("A5", 0.02, 0.45),
                    ("G#5", 0.19, 0.35),
                    ("E5", 0.33, 0.45),
                    ("B4", 0.47, 0.4),
                    ("A4", 0.68, 0.5),
                    ("D4", 1.0, 0.65),
                ],
            );
        }
        Event::Question => {
            piece = Piece::new(0.9);
            piece.strike(&piano, note("F#4"), at(0.0).strength(0.7).until(0.17));
            piece.strike(&piano, note("B4"), at(0.13).strength(0.6).until(0.36));
            piece.strike(&piano, note("E5"), at(0.27).strength(0.8));
            piece.strike(&glass, note("E6"), at(0.27).strength(0.12));
        }
        Event::Warning => {
            piece = Piece::new(0.9);
            piece.chord(&piano, &["B4", "D5"], at(0.0).strength(0.7).until(0.18));
            piece.chord(&piano, &["B4", "D5"], at(0.21).strength(0.85));
        }
        Event::Wrong => {
            piece = Piece::new(1.0);
            piece.chord(&piano, &["F#4", "C5"], at(0.0).strength(0.45).until(0.12));
            piece.chord(&piano, &["A3", "Eb4", "E4"], at(0.12).strength(0.9));
            piece.knock(260.0, 0.12, 0.45);
        }
        Event::Notification => {
            piece = Piece::new(0.8);
            piece.strike(
                &pluck,
                note("F#5"),
                at(0.0).strength(0.4).place(-0.2).until(0.1),
            );
            piece.strike(&glass, note("D6"), at(0.08).strength(0.7).place(0.1));
        }
        Event::Plugged => {
            piece = Piece::new(0.5);
            piece.strike(&pluck, note("A5"), at(0.0).strength(0.5).until(0.07));
            piece.strike(&pluck, note("B5"), at(0.08).strength(0.7));
            piece.strike(&piano, note("E5"), at(0.08).strength(0.3));
        }
        Event::Unplugged => {
            piece = Piece::new(0.4);
            piece.strike(&pluck, note("B5"), at(0.0).strength(0.6).until(0.08));
            piece.strike(&pluck, note("A5"), at(0.09).strength(0.5).until(0.22));
            piece.knock(300.0, 0.09, 0.3);
        }
        Event::BatteryLow => {
            piece = Piece::new(1.3);
            piece.tune(&piano, &RUNS_DOWN);
        }
        Event::Trash => piece = trash(PAPER),
        Event::Locked => {
            piece = Piece::new(0.5);
            let stroke = at(0.0).strength(0.5).until(0.2);
            piece.roll(&piano, &["A5", "F#5", "D5"], stroke, 0.045);
            piece.knock(420.0, 0.22, 0.35);
            piece.knock(330.0, 0.28, 0.45);
        }
        Event::Unlocked => {
            piece = Piece::new(0.75);
            piece.knock(330.0, 0.0, 0.45);
            piece.knock(420.0, 0.06, 0.35);
            piece.roll(&piano, &["D5", "F#5", "A5"], at(0.12).strength(0.5), 0.045);
        }
    }
    piece
}

/// The piano's tunes, higher, quicker and without strings.
fn glass(event: Event) -> Piece {
    let glass = Body::glass();
    let pluck = Body::pluck(0.35);
    let at = Stroke::at;
    let mut piece;
    match event {
        Event::Start => {
            piece = Piece::new(1.9);
            let tune = [
                ("D5", 0.0, 0.7),
                ("A5", 0.17, 0.55),
                ("B5", 0.3, 0.45),
                ("E6", 0.39, 0.4),
            ];
            piece.tune(&Body::pluck(0.9), &tune);
            piece.tune(
                &glass,
                &[
                    ("D5", 0.0, 0.35),
                    ("D5", 0.64, 0.4),
                    ("A5", 0.655, 0.45),
                    ("F#6", 0.67, 0.35),
                ],
            );
        }
        Event::Leave => {
            piece = Piece::new(1.2);
            piece.tune(
                &pluck,
                &[("E6", 0.0, 0.35), ("B5", 0.09, 0.4), ("A5", 0.22, 0.45)],
            );
            piece.tune(&glass, &[("A5", 0.22, 0.3), ("D5", 0.42, 0.7)]);
        }
        Event::Question => {
            piece = Piece::new(0.65);
            piece.strike(&pluck, note("F#5"), at(0.0).strength(0.6).until(0.13));
            piece.strike(&pluck, note("B5"), at(0.1).strength(0.5).until(0.24));
            piece.strike(&glass, note("E6"), at(0.2).strength(0.7));
        }
        Event::Warning => {
            piece = Piece::new(0.6);
            for (when, until) in [(0.0, 0.14), (0.16, 0.6)] {
                piece.chord(&glass, &["B5", "D6"], at(when).strength(0.6).until(until));
                piece.strike(&pluck, note("B4"), at(when).strength(0.3).until(until));
            }
        }
        Event::Wrong => {
            piece = Piece::new(0.65);
            piece.chord(&pluck, &["F#5", "C6"], at(0.0).strength(0.4).until(0.1));
            piece.chord(
                &Body::pluck(0.7),
                &["D4", "Ab4", "A4"],
                at(0.1).strength(0.9),
            );
            piece.knock(300.0, 0.1, 0.4);
        }
        Event::Notification => {
            piece = Piece::new(0.5);
            piece.strike(&pluck, note("F#5"), at(0.0).strength(0.3).until(0.07));
            piece.strike(&glass, note("D6"), at(0.055).strength(0.7));
        }
        Event::Plugged => {
            piece = Piece::new(0.3);
            piece.strike(&pluck, note("A5"), at(0.0).strength(0.5).until(0.06));
            piece.strike(&pluck, note("B5"), at(0.065).strength(0.7));
        }
        Event::Unplugged => {
            piece = Piece::new(0.26);
            piece.strike(&pluck, note("B5"), at(0.0).strength(0.6).until(0.06));
            piece.strike(&pluck, note("A5"), at(0.07).strength(0.5).until(0.16));
        }
        Event::BatteryLow => {
            piece = Piece::new(1.05);
            for (name, when, strength) in RUNS_DOWN {
                piece.strike(&glass, note(name) * 2.0, at(when).strength(strength));
            }
        }
        Event::Trash => piece = trash(PAPER),
        Event::Locked => {
            piece = Piece::new(0.32);
            let stroke = at(0.0).strength(0.5).until(0.14);
            piece.roll(&pluck, &["A5", "D5"], stroke, 0.05);
            piece.knock(420.0, 0.14, 0.5);
        }
        Event::Unlocked => {
            piece = Piece::new(0.45);
            piece.knock(420.0, 0.0, 0.5);
            piece.roll(&glass, &["D5", "A5"], at(0.07).strength(0.5), 0.05);
        }
    }
    piece
}
