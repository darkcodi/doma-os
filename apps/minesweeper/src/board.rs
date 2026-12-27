//! The board: what the mouse and the keyboard do to it, and how a field is drawn.

use crate::game::Shown;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

/// What the board tells the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Act {
    /// The mouse holds this field down, or with `around` also those that touch it. `None` is outside of the board.
    Hold { at: Option<usize>, around: bool },
    /// Nothing is held any more, and this is what comes of it.
    LetGo(Option<Done>),
    /// The right button went down on this field.
    Mark(usize),
    /// The keyboard goes to this field.
    Go(usize),
    /// The keyboard opens the field it is at, or what is around it.
    Use,
    /// It marks it.
    MarkHere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Done {
    Open(usize),
    Around(usize),
}

/// All fields. They are its children, and none of them hears the mouse itself, because it goes from one to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub wide: usize,
    pub high: usize,
    /// The game isn't over.
    pub is_on: bool,
    /// Which fields say how many mines are around them.
    pub numbers: Vec<bool>,
    /// The field that the keyboard is at.
    pub cursor: usize,
    /// Somebody uses the keyboard.
    pub shows_cursor: bool,
}

/// What the mouse is doing.
#[derive(Default)]
struct Hand {
    left: bool,
    right: bool,
    /// The field under it, as long as something comes of letting go.
    holds: Option<Holds>,
}

#[derive(Clone, Copy, PartialEq)]
struct Holds {
    at: Option<usize>,
    around: bool,
}

fn say(act: Act) -> What {
    What::Custom(serde_json::to_value(act).unwrap_or_default())
}

impl Board {
    /// The field at a place of the board.
    fn field_at(&self, at: Point, cx: &InputCx) -> Option<usize> {
        let size = cx.rect().size();
        let inside = Rect::new(0, 0, size.width, size.height).contains(at);
        inside.then(|| {
            let column = at.x as usize * self.wide / size.width as usize;
            let row = at.y as usize * self.high / size.height as usize;
            row * self.wide + column
        })
    }

    fn hold(&self, holds: Holds, cx: &mut InputCx) {
        let hand: &mut Hand = cx.state();
        if hand.holds.replace(holds) != Some(holds) {
            let Holds { at, around } = holds;
            cx.tell(say(Act::Hold { at, around }));
        }
    }

    fn press(&self, button: MouseButton, at: Option<usize>, count: u32, cx: &mut InputCx) {
        let hand: &mut Hand = cx.state();
        let around = match button {
            MouseButton::Left => {
                hand.left = true;
                // Two buttons at once are hard to press on a touchpad.
                hand.right || count > 1 && at.is_some_and(|at| self.numbers[at])
            }
            MouseButton::Right => {
                hand.right = true;
                if !hand.left {
                    if let Some(at) = at.filter(|_| self.is_on) {
                        cx.tell(say(Act::Mark(at)));
                    }
                    return;
                }
                true
            }
            _ => true,
        };
        if self.is_on {
            self.hold(Holds { at, around }, cx);
        }
    }

    /// The first button that is let go decides, also if another one is still down.
    fn release(&self, button: MouseButton, inside: bool, cx: &mut InputCx) {
        let hand: &mut Hand = cx.state();
        match button {
            MouseButton::Left => hand.left = false,
            MouseButton::Right => hand.right = false,
            _ => {}
        }
        if let Some(Holds { at, around }) = hand.holds.take() {
            let done = at.filter(|_| inside).map(match around {
                true => Done::Around,
                false => Done::Open,
            });
            cx.tell(say(Act::LetGo(done)));
        }
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let (row, column) = (self.cursor / self.wide, self.cursor % self.wide);
        let space = press.key == Key::Char(' ');
        let marks = press.is(Key::Char('f')) || press.mods.is_none() && press.latin == Some('f');
        let act = match press.key {
            Key::Up if press.mods.is_none() => Act::Go(row.saturating_sub(1) * self.wide + column),
            Key::Down if press.mods.is_none() => {
                Act::Go((row + 1).min(self.high - 1) * self.wide + column)
            }
            Key::Left if press.mods.is_none() => {
                Act::Go(row * self.wide + column.saturating_sub(1))
            }
            Key::Right if press.mods.is_none() => {
                Act::Go(row * self.wide + (column + 1).min(self.wide - 1))
            }
            Key::Home if press.mods.is_none() => Act::Go(row * self.wide),
            Key::End if press.mods.is_none() => Act::Go((row + 1) * self.wide - 1),
            _ if marks || space && press.mods == Mods::CTRL => Act::MarkHere,
            _ if space && press.mods.is_none() => Act::Use,
            _ => return false,
        };
        let again = press.repeat && matches!(act, Act::Use | Act::MarkHere);
        if !again {
            // Nobody opens a field without having seen which one it is.
            let act = if self.shows_cursor {
                act
            } else {
                Act::Go(self.cursor)
            };
            cx.tell(say(act));
        }
        true
    }
}

impl Control for Board {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            ..Lay::default()
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if !self.shows_cursor || !cx.mood().focused || !cx.mood().active {
            return;
        }
        let place = cx.rect();
        let (wide, high) = (self.wide as i32, self.high as i32);
        let (column, row) = (self.cursor as i32 % wide, self.cursor as i32 / wide);
        let edge = |at: i32, all: i32, count: i32| at * all / count;
        let field = Rect::from_edges(
            place.x + edge(column, place.width, wide),
            place.y + edge(row, place.height, high),
            place.x + edge(column + 1, place.width, wide),
            place.y + edge(row + 1, place.height, high),
        );
        cx.focus_ring(Part::MinesField, field);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press { button, at, count } => {
                self.press(*button, self.field_at(*at, cx), *count, cx);
                true
            }
            Input::Move { at } => {
                let at = self.field_at(*at, cx);
                let hand: &mut Hand = cx.state();
                let Some(holds) = hand.holds else {
                    return false;
                };
                self.hold(Holds { at, ..holds }, cx);
                true
            }
            Input::Release { button, inside, .. } => {
                self.release(*button, *inside, cx);
                true
            }
            Input::Lost => {
                *cx.state() = Hand::default();
                cx.tell(say(Act::LetGo(None)));
                true
            }
            Input::Key(press) => self.key(press, cx),
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn hears_all_buttons(&self) -> bool {
        true
    }
}

/// One field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub shown: Shown,
    /// The mouse holds it down. Then it looks open.
    pub held: bool,
}

const NUMBERS: [(&str, Paint); 8] = [
    ("mines-1", Paint::Mines1),
    ("mines-2", Paint::Mines2),
    ("mines-3", Paint::Mines3),
    ("mines-4", Paint::Mines4),
    ("mines-5", Paint::Mines5),
    ("mines-6", Paint::Mines6),
    ("mines-7", Paint::Mines7),
    ("mines-8", Paint::Mines8),
];

impl Control for Field {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let part = match self.shown {
            Shown::Hit => Part::MinesHit,
            Shown::Closed | Shown::Question if self.held => Part::MinesOpen,
            Shown::Closed | Shown::Question | Shown::Flag => Part::MinesField,
            _ => Part::MinesOpen,
        };
        cx.surface_as(part, State::Rest, place);
        let (name, paint) = match self.shown {
            Shown::Closed | Shown::Open(0) => return,
            Shown::Open(mines) => NUMBERS[usize::from(mines) - 1],
            Shown::Flag => ("mines-flag", Paint::Ink),
            Shown::Question => ("mines-question", Paint::Ink),
            Shown::Mine | Shown::Hit => ("mines-mine", Paint::Ink),
            Shown::WrongFlag => ("mines-wrong", Paint::Ink),
        };
        let ink = cx.look.color(paint);
        drawing(name, SIGNS, place.width, place, ink, cx);
    }
}

/// How large the drawings of a sign on the board are.
const SIGNS: [i32; 3] = [16, 24, 32];

/// Draws a sign in the middle of a place, in whole pixels at every scale. There are drawings of it in three sizes, and the one
/// that fills the room best is taken, as large as it is or a whole number of times.
pub fn drawing(name: &str, sizes: [i32; 3], room: i32, place: Rect, ink: Color, cx: &mut DrawCx) {
    let fits = |size: i32| (size * (room / size).max(1), size);
    let best = sizes.map(fits).into_iter();
    let small = best.clone().filter(|(across, _)| *across <= room).max();
    if let Some((across, size)) = small.or(best.min()) {
        cx.glyph(
            &format!("{name}-{size}"),
            across as f32 / cx.scale(),
            ink,
            place,
        );
    }
}
