//! What each set plays for each event. The table in the crate's description says which shape an event has.

use crate::{
    Event, Set, Sound,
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
            },
        ),
        Set::MusicBox => (
            music_box(event),
            Room {
                seconds: 0.5,
                share: 0.16,
            },
        ),
        Set::Wood => (
            wood(event),
            Room {
                seconds: 0.22,
                share: 0.12,
            },
        ),
    };
    room.around(&mut piece.sound);
    finish(piece.sound)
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
            piece.pad(&["D4", "A4", "E5", "F#5"], 0.0, [1.0, 0.7, 1.7], 0.10);
            piece.chord(&bell, &["D4", "A4"], at(0.02).strength(0.8));
            piece.chord(&bell, &["E5", "B5"], at(0.46).strength(0.42));
            piece.chord(&bell, &["F#5", "C#6"], at(1.02).strength(0.46));
        }
        Event::Leave => {
            piece = Piece::new(1.9);
            piece.pad(&["D4", "A4", "E5"], 0.0, [0.35, 0.3, 1.2], 0.09);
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
        // Paper, and what was in it.
        Event::Trash => {
            piece = Piece::new(0.75);
            piece.rustle(0.0, 0.42, [3800.0, 1100.0], 0.30, 0.0);
            for (i, name) in ["A6", "F#6", "E6", "B5", "A5", "E5"]
                .into_iter()
                .enumerate()
            {
                let when = 0.05 + 0.055 * i as f32 + 0.02 * piece.dice();
                let place = piece.dice() * 1.4 - 0.7;
                let stroke = at(when).strength(0.22).place(place);
                piece.strike(&bell, note(name), stroke.until(when + 0.12));
            }
            piece.knock(300.0, 0.44, 0.5);
        }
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

fn music_box(event: Event) -> Piece {
    let tooth = Body::tooth();
    let at = Stroke::at;
    let mut piece;
    match event {
        // It has been wound up, says where it is, and comes to rest.
        Event::Start => {
            piece = Piece::new(3.2);
            let tune = [
                ("D5", 0.0, 0.9),
                ("D4", 0.0, 0.5),
                ("A5", 0.27, 0.8),
                ("G5", 0.54, 0.6),
                ("B5", 0.68, 0.7),
                ("E6", 0.96, 0.7),
                ("D6", 1.29, 0.7),
                ("F#5", 1.31, 0.5),
                ("A4", 1.33, 0.6),
            ];
            for (name, when, strength) in tune {
                let place = (note(name) / 700.0).log2() * 0.5;
                piece.strike(&tooth, note(name), at(when).strength(strength).place(place));
            }
        }
        Event::Leave => {
            piece = Piece::new(1.95);
            for (name, when, strength) in [
                ("B5", 0.0, 0.7),
                ("A5", 0.19, 0.7),
                ("E5", 0.43, 0.6),
                ("D5", 0.76, 0.7),
                ("D4", 0.78, 0.5),
            ] {
                let place = (note(name) / 700.0).log2() * 0.5;
                piece.strike(&tooth, note(name), at(when).strength(strength).place(place));
            }
        }
        Event::Question => {
            piece = Piece::new(0.7);
            piece.strike(
                &tooth,
                note("A5"),
                at(0.0).strength(0.7).place(-0.2).until(0.14),
            );
            piece.chord(&tooth, &["E6", "B6"], at(0.13).strength(0.5));
        }
        Event::Warning => {
            piece = Piece::new(0.7);
            piece.chord(&tooth, &["D6", "F6"], at(0.0).strength(0.7).until(0.14));
            piece.chord(&tooth, &["D6", "F6"], at(0.16).strength(0.8));
        }
        // The comb gets stuck.
        Event::Wrong => {
            piece = Piece::new(0.8);
            piece.chord(&tooth, &["F5", "B5"], at(0.0).strength(0.7).until(0.12));
            piece.chord(
                &tooth,
                &["Bb4", "E5", "F5"],
                at(0.15).strength(0.8).until(0.5),
            );
            piece.knock(300.0, 0.15, 0.5);
        }
        Event::Notification => {
            piece = Piece::new(0.6);
            piece.strike(
                &tooth,
                note("F#6"),
                at(0.0).strength(0.35).place(0.3).until(0.08),
            );
            piece.strike(&tooth, note("D6"), at(0.065).strength(0.7));
        }
        // Two teeth of the key that winds it up.
        Event::Plugged => {
            piece = Piece::new(0.45);
            piece.knock(900.0, 0.0, 0.5);
            piece.knock(900.0, 0.05, 0.6);
            piece.strike(&tooth, note("A5"), at(0.10).strength(0.6));
        }
        Event::Unplugged => {
            piece = Piece::new(0.30);
            piece.strike(&tooth, note("A5"), at(0.0).strength(0.6).until(0.09));
            piece.knock(700.0, 0.12, 0.6);
        }
        Event::BatteryLow => {
            piece = Piece::new(1.25);
            for (name, when, strength) in RUNS_DOWN {
                piece.strike(&tooth, note(name) * 2.0, at(when * 1.2).strength(strength));
            }
        }
        // A finger along the comb.
        Event::Trash => {
            piece = Piece::new(0.65);
            let comb = ["A6", "F#6", "E6", "D6", "B5", "A5", "F#5", "E5", "D5"];
            for (i, name) in comb.into_iter().enumerate() {
                let i = i as f32;
                let when = 0.055 * i - 0.0022 * i * i;
                let stroke = at(when).strength(0.45).place(0.6 - 0.15 * i);
                piece.strike(&tooth, note(name), stroke.until(when + 0.16));
            }
            piece.knock(320.0, 0.36, 0.5);
        }
        // The lid.
        Event::Locked => {
            piece = Piece::new(0.36);
            let stroke = at(0.0).strength(0.5).until(0.14);
            piece.roll(&tooth, &["A5", "F#5", "D5"], stroke, 0.03);
            piece.knock(300.0, 0.15, 0.9);
        }
        Event::Unlocked => {
            piece = Piece::new(0.55);
            piece.knock(520.0, 0.0, 0.6);
            piece.roll(&tooth, &["D5", "F#5", "A5"], at(0.07).strength(0.5), 0.03);
        }
    }
    piece
}

fn wood(event: Event) -> Piece {
    let string = Body::string(0.32);
    let at = Stroke::at;
    let mut piece;
    match event {
        // Somebody knocks and comes in.
        Event::Start => {
            piece = Piece::new(2.1);
            piece.knock(392.0, 0.0, 0.8);
            piece.knock(440.0, 0.19, 0.7);
            let open = Body::string(2.6);
            piece.roll(
                &open,
                &["D4", "A4", "E5", "A5"],
                at(0.52).strength(0.6),
                0.045,
            );
        }
        Event::Leave => {
            piece = Piece::new(1.1);
            let open = Body::string(1.2);
            piece.roll(&open, &["A4", "D4"], at(0.0).strength(0.7), 0.16);
            piece.knock(392.0, 0.62, 0.8);
        }
        Event::Question => {
            piece = Piece::new(0.42);
            piece.strike(&string, note("A4"), at(0.0).strength(0.7).until(0.12));
            piece.strike(&string, note("E5"), at(0.12).strength(0.9));
        }
        Event::Warning => {
            piece = Piece::new(0.40);
            for when in [0.0, 0.14] {
                piece.knock(note("D5"), when, 0.5);
                piece.strike(
                    &string,
                    note("F5"),
                    at(when).strength(0.5).until(when + 0.12),
                );
            }
        }
        Event::Wrong => {
            piece = Piece::new(0.56);
            piece.knock(420.0, 0.0, 0.5);
            piece.knock(250.0, 0.13, 0.5);
            let long = Body::string(0.5);
            piece.roll(&long, &["Bb3", "E4", "F4"], at(0.13).strength(0.9), 0.014);
        }
        Event::Notification => {
            piece = Piece::new(0.32);
            piece.knock(1175.0, 0.0, 0.3);
            piece.strike(&string, note("A5"), at(0.05).strength(0.8));
        }
        Event::Plugged => {
            piece = Piece::new(0.24);
            piece.knock(392.0, 0.0, 0.7);
            piece.strike(&string, note("A4"), at(0.06).strength(0.7));
        }
        Event::Unplugged => {
            piece = Piece::new(0.20);
            piece.strike(&string, note("A4"), at(0.0).strength(0.7).until(0.05));
            piece.knock(330.0, 0.08, 0.8);
        }
        Event::BatteryLow => {
            piece = Piece::new(0.95);
            for (name, when, strength) in RUNS_DOWN {
                piece.strike(&string, note(name), at(when).strength(strength));
                piece.knock(note(name) * 2.0, when, strength * 0.3);
            }
        }
        // A handful of sticks into a box.
        Event::Trash => {
            piece = Piece::new(0.5);
            for i in 0..9 {
                let when = 0.034 * i as f32 + 0.02 * piece.dice();
                let high = 1500.0 * 0.86f32.powi(i) * (0.9 + 0.2 * piece.dice());
                let place = piece.dice() * 1.4 - 0.7;
                let strength = 0.35 + 0.3 * piece.dice();
                let stroke = at(when).strength(strength).place(place);
                piece.strike(&Body::wood(), high, stroke);
            }
        }
        Event::Locked => {
            piece = Piece::new(0.19);
            piece.knock(620.0, 0.0, 0.6);
            piece.knock(392.0, 0.07, 0.9);
        }
        Event::Unlocked => {
            piece = Piece::new(0.24);
            piece.knock(392.0, 0.0, 0.7);
            piece.knock(620.0, 0.07, 0.7);
            piece.strike(&string, note("D5"), at(0.07).strength(0.4));
        }
    }
    piece
}
