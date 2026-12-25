//! The field for a password on a screen that anybody can reach.
//!
//! It is smaller than the text field of the toolkit on purpose. Whoever stands in front of a locked computer must not get at
//! the clipboard of the session, and a field that shows its text would show that too. So there is no paste, no copy, no menu,
//! no selection and nothing that is saved. The text stays with the app, in a [`Secret`], and this control only knows how many
//! dots to draw.

use crate::card::Edit;
use crate::secret::Secret;
use doma_toolkit::{
    Control, Cursor, DrawCx, Input, InputCx, Key, KeyPress, Kit, Lay, Len, Look, MeasureCx,
    MouseButton, Paint, Part, Point, Rect, Refusal, Size, Space, TextSpec, Value, View, What,
};

const DOT: &str = "•";

/// See the [module](self).
#[derive(Debug, Clone, PartialEq)]
struct Field {
    /// The text itself where everybody may read it, such as the name of an account. Otherwise as many dots.
    shown: Shown,
    /// What an empty field asks for.
    hint: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Dots(usize),
    Text(String),
}

/// A field that shows dots. `question` is what it asks for.
#[track_caller]
pub fn hidden_field(id: impl Into<String>, question: &str, typed: &Secret) -> View {
    let shown = Shown::Dots(typed.letters());
    field(id, Kit::PasswordInput, question, shown)
}

/// A field that shows what was typed.
#[track_caller]
pub fn open_field(id: impl Into<String>, question: &str, typed: &str) -> View {
    field(id, Kit::TextInput, question, Shown::Text(typed.to_owned())).value(typed)
}

#[track_caller]
fn field(id: impl Into<String>, role: Kit, question: &str, shown: Shown) -> View {
    let hint = question.to_owned();
    View::of(id, role, Field { shown, hint }).name(question)
}

/// What an event of a field does to its text.
pub fn edit(what: What) -> Option<Edit> {
    match what {
        What::Change(Value::Text(text)) => Some(Edit::Insert(Secret::new(text))),
        What::Part(BACKSPACE) => Some(Edit::Backspace),
        What::Part(CLEAR) => Some(Edit::Clear),
        _ => None,
    }
}

const BACKSPACE: usize = 1;
const CLEAR: usize = 2;

impl Field {
    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        match press.key {
            Key::Backspace if press.mods.is_command() => cx.tell(What::Part(CLEAR)),
            Key::Backspace => cx.tell(What::Part(BACKSPACE)),
            // As in terminals, for those who know that they mistyped somewhere.
            Key::Char('u') if press.mods.ctrl => cx.tell(What::Part(CLEAR)),
            _ if press.mods.ctrl || press.mods.logo => return false,
            _ => {
                let text = press.text.as_deref().unwrap_or_default();
                if text.is_empty() || text.chars().any(char::is_control) {
                    return false;
                }
                cx.tell(What::Change(Value::Text(text.to_owned())));
            }
        }
        true
    }
}

impl Control for Field {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let side = Some(Len::Px(look.size.field.padding));
        Lay {
            height: Some(Len::Px(look.size.control)),
            padding: [Some(Len::Px(0.0)), side, Some(Len::Px(0.0)), side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Field)
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        Size::new(cx.px(80.0), cx.px(16.0))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        // Letters stand a little below the middle, as in the design.
        let below = cx.px(1.0);
        let middle = |size: Size| place.y + (place.height - size.height).div_euclid(2) + below;
        let line = cx.px(1.0);
        let room = place.width - line * 2;
        let text = match &self.shown {
            Shown::Dots(count) => {
                let dot = cx.lay_out(DOT).size().width.max(1);
                DOT.repeat((*count).min((room / dot).max(1) as usize))
            }
            Shown::Text(text) => {
                // The end shows, because that is where typing goes on.
                let mut letters = text.chars();
                while cx.lay_out(letters.as_str()).size().width > room {
                    letters.next();
                }
                letters.as_str().to_owned()
            }
        };
        // Before the first letter of the hint, and not on it.
        let mut end = place.x - line;
        if text.is_empty() {
            let hint =
                cx.lay_out_as(&TextSpec::new(self.hint.as_str(), cx.text_style()).within(room));
            let ink = cx.color(Paint::InkHint);
            cx.text_in(&hint, Point::new(place.x, middle(hint.size())), ink);
        } else {
            let text = cx.lay_out(&text);
            cx.text(&text, Point::new(place.x, middle(text.size())));
            end = place.x + text.size().width;
        }
        if cx.mood().focused && !cx.mood().disabled {
            let height = cx.px(16.0);
            let top = middle(Size::new(line, height)) - below;
            let ink = cx.ink();
            cx.fill(Rect::new(end, top, line, height), ink);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if cx.is_disabled() {
            return false;
        }
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => {
                cx.focus();
                true
            }
            Input::Key(press) => self.key(press, cx),
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn always_shows_focus(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        Cursor::Text
    }

    fn actions(&self) -> &'static [&'static str] {
        &["set-value"]
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        match action {
            "set-value" if cx.is_disabled() => {
                Err(Refusal::new("disabled", "Nothing can be typed now."))
            }
            "set-value" => {
                cx.tell(What::Part(CLEAR));
                cx.tell(What::Change(Value::Text(value.unwrap_or_default().into())));
                Ok(())
            }
            "click" => {
                cx.focus();
                Ok(())
            }
            _ => Err(Refusal::unsupported(action)),
        }
    }
}
