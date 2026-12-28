//! What Doma plays for each event: warm bells over soft strings, as an office computer of 2001. The table in the crate's
//! description says which shape an event has.

use crate::{
    Event, Sound,
    room::{Filter, Room},
    synth::{Body, Piece, Stroke, note},
};

/// One sound, before it is made as loud as the others.
pub fn play(event: Event) -> Sound {
    let mut piece = notes(event);
    let room = if event == Event::Trash { DRY } else { ROOM };
    room.around(&mut piece.sound);
    finish(piece.sound)
}

const ROOM: Room = Room {
    seconds: 1.3,
    share: 0.22,
};

/// Paper sounds like paper only if nothing rings after it.
const DRY: Room = Room {
    seconds: 0.2,
    share: 0.07,
};

/// A hand crumples a sheet, quickly.
fn trash() -> Piece {
    let mut piece = Piece::new(0.6);
    piece.crumple(0.0, 0.32, 44, 0.5);
    piece.crumple(0.28, 0.22, 11, 0.25);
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

    /// A knock with something soft, of this height.
    fn knock(&mut self, hertz: f32, at: f32, strength: f32) {
        self.strike(&Body::wood(), hertz, Stroke::at(at).strength(strength));
    }
}

fn notes(event: Event) -> Piece {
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
        Event::Trash => piece = trash(),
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
