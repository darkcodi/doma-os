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
    MouseButton, Part, Point, Rect, Refusal, Size, Space, TextSpec, Value, View, What, middle,
};

const DOT: &str = "•";
/// How high the line is where the next letter goes.
const CARET: f32 = 13.0;

/// See the [module](self).
#[derive(Debug, Clone, PartialEq)]
struct Field {
    /// The text itself where everybody may read it, such as the name of an account. Otherwise as many dots.
    shown: Shown,
    /// Nothing can be typed, because it only says who signs in.
    fixed: bool,
    pastes: Pastes,
}

/// Whether the clipboard can be put in. Only in a window of the session, where everybody can see it anyway.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pastes {
    /// Nothing happens.
    Never,
    /// Whoever tries is told why not, see [`wants_paste`].
    SaysNo,
    Yes,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Dots(usize),
    Text(String),
}

/// A field that shows dots. `question` is what it asks for, and what screen readers say.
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

/// The same field for something that is known already.
#[track_caller]
pub fn fixed_field(id: impl Into<String>, what: &str, text: &str) -> View {
    let field = Field {
        shown: Shown::Text(text.to_owned()),
        fixed: true,
        pastes: Pastes::Never,
    };
    View::of(id, Kit::TextInput, field).name(what).value(text)
}

/// The one of these two that somebody has chosen, in a window of the session. What is on the clipboard can be put in: that is
/// where a program for passwords leaves them.
#[track_caller]
pub fn new_field(
    id: impl Into<String>,
    question: &str,
    typed: &Secret,
    shows: bool,
    pastes: Pastes,
) -> View {
    let (role, shown) = match shows {
        true => (Kit::TextInput, Shown::Text(typed.expose().to_owned())),
        false => (Kit::PasswordInput, Shown::Dots(typed.letters())),
    };
    let field = Field {
        shown,
        fixed: false,
        pastes,
    };
    let view = View::of(id, role, field).name(question);
    match shows {
        true => view.value(typed.expose()),
        false => view,
    }
}

#[track_caller]
fn field(id: impl Into<String>, role: Kit, question: &str, shown: Shown) -> View {
    let field = Field {
        shown,
        fixed: false,
        pastes: Pastes::Never,
    };
    View::of(id, role, field).name(question)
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

/// Whether somebody wanted to put the clipboard into a field that takes nothing from there.
pub fn wants_paste(what: &What) -> bool {
    matches!(what, What::Part(PASTE))
}

const BACKSPACE: usize = 1;
const CLEAR: usize = 2;
const PASTE: usize = 3;

impl Field {
    fn paste(&self, cx: &mut InputCx) -> bool {
        match self.pastes {
            Pastes::Never => return false,
            Pastes::SaysNo => cx.tell(What::Part(PASTE)),
            Pastes::Yes => cx.paste(),
        }
        true
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        match press.key {
            Key::Backspace if press.mods.is_command() => cx.tell(What::Part(CLEAR)),
            Key::Backspace => cx.tell(What::Part(BACKSPACE)),
            Key::Char('v') if press.mods.ctrl => return self.paste(cx),
            Key::Insert if press.mods.shift => return self.paste(cx),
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
            height: Some(Len::Px(look.size.field.height)),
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
        let line = cx.px(1.0);
        let room = place.width - line * 2;
        let text = match &self.shown {
            Shown::Dots(count) => {
                let dot = cx.lay_out(DOT).size().width.max(1);
                DOT.repeat((*count).min((room / dot).max(1) as usize))
            }
            // Nobody types here, so the beginning shows.
            Shown::Text(text) if self.fixed => text.clone(),
            Shown::Text(text) => {
                // The end shows, because that is where typing goes on.
                let mut letters = text.chars();
                while cx.lay_out(letters.as_str()).size().width > room {
                    letters.next();
                }
                letters.as_str().to_owned()
            }
        };
        let mut end = place.x + line;
        if !text.is_empty() {
            let text = cx.lay_out_as(&TextSpec::new(text, cx.text_style()).within(room));
            cx.text(&text, Point::new(place.x, cx.middle(place, &text)));
            end += text.size().width;
        }
        if cx.mood().focused && !cx.mood().disabled {
            let height = cx.px(CARET);
            let ink = cx.ink();
            let top = place.y + middle(place.height, height, cx.scale());
            cx.fill(Rect::new(end, top, line, height), ink);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if cx.is_disabled() || self.fixed {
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
            Input::Paste(text) if self.pastes == Pastes::Yes => {
                // A line break behind it isn't a part of it.
                let text: String = text.trim_end_matches(['\r', '\n']).into();
                let fits = !text.is_empty() && !text.contains(char::is_control);
                if fits {
                    cx.tell(What::Change(Value::Text(text)));
                }
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        !self.fixed
    }

    // The line where the next letter goes says it.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        if self.fixed {
            Cursor::Default
        } else {
            Cursor::Text
        }
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.fixed { &[] } else { &["set-value"] }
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
