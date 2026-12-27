//! The control with the picture. The wheel and two fingers that move apart make it larger, and a hand or two fingers move it.

use std::{cell::Cell, fmt, rc::Rc, sync::Arc};

use doma_pictures::{Shown, Small};
use doma_toolkit::*;
use serde_json::json;

use crate::sight::{self, Copy, Sight, Squares};

/// Pixels to show. Two of them are the same as long as they are the same ones in memory.
#[derive(Clone)]
pub enum Pixels {
    Whole(Arc<Shown>),
    Frame(Arc<Small>),
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Pixels) -> bool {
        match (self, other) {
            (Pixels::Whole(one), Pixels::Whole(other)) => Arc::ptr_eq(one, other),
            (Pixels::Frame(one), Pixels::Frame(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

impl fmt::Debug for Pixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pixels::Whole(shown) => shown.fmt(f),
            Pixels::Frame(frame) => frame.fmt(f),
        }
    }
}

impl Pixels {
    /// The smallest copy that is at least this wide, or the largest there is.
    fn copy(&self, width: f64) -> Copy<'_> {
        match self {
            Pixels::Whole(shown) => {
                let fits = |level: &&doma_pictures::Level| f64::from(level.width) >= width * 0.99;
                let level = shown.levels.iter().rfind(fits).unwrap_or(&shown.levels[0]);
                Copy {
                    width: level.width,
                    height: level.height,
                    pixels: shown.pixels(level),
                }
            }
            Pixels::Frame(frame) => Copy {
                width: frame.width,
                height: frame.height,
                pixels: &frame.pixels,
            },
        }
    }

    fn is_clear(&self) -> bool {
        match self {
            Pixels::Whole(shown) => shown.is_clear,
            Pixels::Frame(_) => true,
        }
    }
}

/// What shows, and how large the picture is that it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub pixels: Pixels,
    pub own: (u32, u32),
}

/// Tells the app [`What::Custom`]: `zoom` with a factor and `at` a place, `move`, or `other` for a double-click. A place is
/// how far from the middle it is.
#[derive(Debug, Clone)]
pub struct Canvas {
    pub shown: Option<Held>,
    pub sight: Sight,
    /// What is beside the picture.
    pub ground: Paint,
    /// Where it is clear, squares show through, and not the ground.
    pub squares: bool,
    /// There is more of it than shows.
    pub can_move: bool,
    /// Set when it is drawn.
    pub seen: Rc<Cell<bool>>,
}

impl PartialEq for Canvas {
    fn eq(&self, other: &Canvas) -> bool {
        let all = |own: &Canvas| (own.sight, own.ground, own.squares, own.can_move);
        self.shown == other.shown && all(self) == all(other)
    }
}

/// So much larger is a picture after one pixel of the wheel. A notch is one step of the button.
const WHEEL: f64 = 0.0027;
/// The side of the squares behind a clear picture.
const SQUARE: f32 = 8.0;

#[derive(Default)]
struct Last {
    /// The place of the hand while it holds the picture.
    hand: Option<Point>,
    drawn: Option<Drawn>,
}

struct Drawn {
    shown: Held,
    sight: Sight,
    part: Rect,
    picture: Arc<Picture>,
}

impl Canvas {
    fn from_middle(at: Point, cx: &InputCx) -> (f64, f64) {
        let rect = cx.rect();
        let far = |at: i32, long: i32| f64::from(at) - f64::from(long) / 2.0;
        (far(at.x, rect.width), far(at.y, rect.height))
    }

    fn zoom(by: f64, at: Point, cx: &mut InputCx) {
        let at = Canvas::from_middle(at, cx);
        cx.tell(What::Custom(json!({ "zoom": by, "at": at })));
    }
}

impl Control for Canvas {
    fn draw(&self, cx: &mut DrawCx) {
        self.seen.set(true);
        let room = cx.inner();
        let ground = cx.color(self.ground);
        cx.fill(room, ground);
        let Some(shown) = &self.shown else { return };
        let whole = self.sight.place(shown.own, room.size());
        let part = whole.intersect(Rect::from_size(room.size()));
        if part.is_empty() {
            return;
        }
        let behind = shown.pixels.is_clear().then(|| Squares {
            side: cx.px(SQUARE),
            colors: match self.squares {
                true => [Paint::Doc, Paint::Face].map(|paint| cx.color(paint).premultiplied()),
                false => [ground.premultiplied(); 2],
            },
        });
        let last = &mut cx.state::<Last>().drawn;
        let same = last
            .as_ref()
            .filter(|last| (&last.shown, last.sight, last.part) == (shown, self.sight, part));
        let picture = match same {
            Some(last) => last.picture.clone(),
            None => {
                let across = if self.sight.turns.is_multiple_of(2) {
                    whole.width
                } else {
                    whole.height
                };
                let copy = shown.pixels.copy(f64::from(across));
                let picture = sight::draw(copy, self.sight.turns, whole, part, behind);
                let picture = Arc::new(picture);
                *last = Some(Drawn {
                    shown: shown.clone(),
                    sight: self.sight,
                    part,
                    picture: picture.clone(),
                });
                picture
            }
        };
        cx.clip(room);
        cx.push(Op::Picture {
            picture,
            rect: part.translate(room.x, room.y),
            opacity: 1.0,
        });
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if self.shown.is_none() {
            return false;
        }
        match input {
            Input::Pinch { by, at } => Canvas::zoom(*by, *at, cx),
            // Two fingers push the picture around, as they do with a page.
            Input::Wheel {
                dx,
                dy,
                fingers: true,
                ..
            } if !cx.mods().ctrl => {
                cx.tell(What::Custom(json!({ "move": [-dx, -dy] })));
            }
            Input::Wheel { dy, at, .. } => {
                let by = (-f64::from(*dy) / f64::from(cx.scale()) * WHEEL).exp();
                Canvas::zoom(by, *at, cx);
            }
            Input::Press {
                button: MouseButton::Left,
                at,
                count,
            } => {
                cx.state::<Last>().hand = Some(*at);
                if *count == 2 {
                    let at = Canvas::from_middle(*at, cx);
                    cx.tell(What::Custom(json!({ "other": true, "at": at })));
                }
            }
            Input::Move { at } => {
                let Some(hand) = &mut cx.state::<Last>().hand else {
                    return false;
                };
                let before = std::mem::replace(hand, *at);
                cx.tell(What::Custom(
                    json!({ "move": [at.x - before.x, at.y - before.y] }),
                ));
            }
            Input::Release {
                button: MouseButton::Left,
                ..
            }
            | Input::Lost => cx.state::<Last>().hand = None,
            _ => return false,
        }
        true
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        if self.can_move {
            Cursor::Move
        } else {
            Cursor::Default
        }
    }
}
