//! One line to type into. Only until the toolkit has its own fields: no input methods, no undo.

use doma_toolkit::*;

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    text: String,
    hint: String,
    /// So much of it is selected when the window opens.
    select: usize,
    hidden: bool,
}

/// Where the cursor is, and where the selection began. In bytes of the text.
struct Caret {
    fresh: bool,
    at: usize,
    from: usize,
}

impl Default for Caret {
    fn default() -> Self {
        Caret {
            fresh: true,
            at: 0,
            from: 0,
        }
    }
}

/// A field for a name. The first `select` bytes are selected at first.
pub fn field(id: &str, text: &str, select: usize) -> View {
    let entry = Entry {
        text: text.into(),
        hint: String::new(),
        select,
        hidden: false,
    };
    View::of(id, Kit::TextInput, entry)
        .name("Name")
        .value(text)
        .first_focus()
}

pub fn password(id: &str, text: &str, hint: &str) -> View {
    let entry = Entry {
        text: text.into(),
        hint: hint.into(),
        select: 0,
        hidden: true,
    };
    View::of(id, Kit::PasswordInput, entry)
        .name(hint)
        .first_focus()
}

impl Entry {
    fn shown(&self, text: &str) -> String {
        if self.hidden {
            "•".repeat(text.chars().count())
        } else {
            text.into()
        }
    }

    fn caret<'a>(&self, caret: &'a mut Caret) -> &'a mut Caret {
        if std::mem::take(&mut caret.fresh) {
            caret.from = 0;
            caret.at = if self.select > 0 {
                self.select.min(self.text.len())
            } else {
                self.text.len()
            };
        }
        let fit = |at: usize| {
            let mut at = at.min(self.text.len());
            while !self.text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        (caret.at, caret.from) = (fit(caret.at), fit(caret.from));
        caret
    }

    fn replace(&self, new: &str, cx: &mut InputCx) {
        let caret = self.caret(cx.state::<Caret>());
        let (start, end) = (caret.at.min(caret.from), caret.at.max(caret.from));
        let new: String = new.chars().filter(|letter| !letter.is_control()).collect();
        let text = format!("{}{new}{}", &self.text[..start], &self.text[end..]);
        caret.at = start + new.len();
        caret.from = caret.at;
        cx.tell(What::Change(Value::Text(text)));
    }

    fn go(&self, to: usize, extend: bool, cx: &mut InputCx) {
        let caret = self.caret(cx.state::<Caret>());
        caret.at = to;
        if !extend {
            caret.from = to;
        }
    }

    fn before(&self, at: usize, word: bool) -> usize {
        let text = &self.text[..at];
        if word {
            let trimmed = text.trim_end();
            return trimmed
                .rfind([' ', '-', '_', '.'])
                .map_or(0, |space| space + 1);
        }
        text.char_indices().next_back().map_or(0, |(at, _)| at)
    }

    fn after(&self, at: usize, word: bool) -> usize {
        let text = &self.text[at..];
        if word {
            let skip = text.len() - text.trim_start().len();
            return at
                + text[skip..]
                    .find([' ', '-', '_', '.'])
                    .map_or(text.len(), |space| skip + space + 1);
        }
        text.chars()
            .next()
            .map_or(at, |letter| at + letter.len_utf8())
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let (at, from) = {
            let caret = self.caret(cx.state::<Caret>());
            (caret.at, caret.from)
        };
        let (shift, ctrl) = (press.mods.shift, press.mods.ctrl);
        let selected = &self.text[at.min(from)..at.max(from)];
        match press.key {
            Key::Return if !press.mods.is_command() => cx.tell(What::Submit),
            Key::Left if at != from && !shift => self.go(at.min(from), false, cx),
            Key::Right if at != from && !shift => self.go(at.max(from), false, cx),
            Key::Left => self.go(self.before(at, ctrl), shift, cx),
            Key::Right => self.go(self.after(at, ctrl), shift, cx),
            Key::Home => self.go(0, shift, cx),
            Key::End => self.go(self.text.len(), shift, cx),
            Key::Backspace | Key::Delete if at != from => self.replace("", cx),
            Key::Backspace if at > 0 => {
                self.go(self.before(at, ctrl), true, cx);
                self.replace("", cx);
            }
            Key::Delete if at < self.text.len() => {
                self.go(self.after(at, ctrl), true, cx);
                self.replace("", cx);
            }
            Key::Backspace | Key::Delete => {}
            Key::Char('a') if press.mods == Mods::CTRL => {
                self.go(0, false, cx);
                self.go(self.text.len(), true, cx);
            }
            Key::Char('c' | 'x') if press.mods == Mods::CTRL => {
                if !self.hidden && !selected.is_empty() {
                    cx.copy(selected);
                    if press.key == Key::Char('x') {
                        self.replace("", cx);
                    }
                }
            }
            Key::Char('v') if press.mods == Mods::CTRL => cx.paste(),
            _ => match press.text.as_deref().filter(|_| !press.mods.is_command()) {
                Some(text) if !text.chars().any(char::is_control) => self.replace(text, cx),
                _ => return false,
            },
        }
        true
    }
}

impl Control for Entry {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let side = Some(Len::Px(look.size.field.padding));
        Lay {
            height: Some(Len::Px(look.size.control)),
            padding: [None, side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Field)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        cx.clip(place.inset_by(-1, 0, -1, 0));
        let focused = cx.mood().focused;
        let (at, from) = {
            let caret = self.caret(cx.state::<Caret>());
            (caret.at, caret.from)
        };
        let width = |to: usize, cx: &mut DrawCx| {
            let before = self.shown(&self.text[..to]);
            if before.is_empty() {
                0
            } else {
                cx.lay_out(&before).size().width
            }
        };
        let (at_x, from_x) = (width(at, cx), width(from, cx));
        // The cursor always shows.
        let left = (at_x - place.width + cx.px(1.0)).max(0);
        let text = cx.lay_out(&self.shown(&self.text));
        let y = place.y + (place.height - text.size().height) / 2;
        let x = place.x - left;
        if focused && at != from {
            let band = Rect::from_edges(
                x + at_x.min(from_x),
                y,
                x + at_x.max(from_x),
                y + text.size().height,
            );
            cx.fill(band, cx.look.color(Paint::SelectSoft));
        }
        if self.text.is_empty() {
            let hint = cx.lay_out(&self.hint);
            let y = place.y + (place.height - hint.size().height) / 2;
            let ink = cx.look.color(Paint::InkHint);
            cx.text_in(&hint, Point::new(place.x, y), ink);
        } else {
            cx.text(&text, Point::new(x, y));
        }
        if focused {
            let high = cx.px(16.0);
            let top = place.y + (place.height - high) / 2;
            cx.fill(
                Rect::new(x + at_x, top, cx.px(1.0), high),
                cx.look.color(Paint::Ink),
            );
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press { at, count, .. } => {
                let x = at.x - cx.px(cx.look().size.field.padding);
                let style = cx.measure().text_style();
                let near = |to: &usize, cx: &mut InputCx| {
                    let before = TextSpec::new(self.shown(&self.text[..*to]), style);
                    (cx.measure().text(&before).size().width - x).abs()
                };
                let mut places: Vec<usize> = self.text.char_indices().map(|(at, _)| at).collect();
                places.push(self.text.len());
                let to = places
                    .into_iter()
                    .min_by_key(|to| near(to, cx))
                    .unwrap_or(0);
                let shift = cx.mods().shift;
                self.go(to, shift, cx);
                if *count > 1 {
                    self.go(0, false, cx);
                    self.go(self.text.len(), true, cx);
                }
                true
            }
            Input::Release { .. } => true,
            Input::Key(press) => self.key(press, cx),
            Input::Paste(text) => {
                self.replace(text, cx);
                true
            }
            Input::Commit { text, .. } => {
                self.replace(text, cx);
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn always_shows_focus(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        Cursor::Text
    }
}
