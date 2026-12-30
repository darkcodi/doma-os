//! A field of one line, in all its kinds.

use std::ops::{Range, RangeInclusive};

use accesskit::Role as Kit;

use super::{
    edit::{self, Edit, Rules},
    keys,
    number::{self, Number},
    paint::{self, Ground},
    sheet::{Hand, Written},
};
use crate::{
    control::{Control, Cursor, Input, InputCx, MeasureCx, Refusal, Space, middle},
    draw::DrawCx,
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Part},
    style::{Lay, Len},
    text::TextSpec,
    view::{View, Words},
};

/// One line to type into. The app keeps the text and hears about every change.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Field {
    pub text: Words,
    /// What stands there while it is empty.
    pub hint: Words,
    pub kind: FieldKind,
    /// What is selected when it gets the keyboard for the first time, in bytes. Otherwise all of it.
    pub select: Option<Range<usize>>,
    /// The click that brings the keyboard leaves all of it selected.
    pub whole: bool,
    /// The text can be selected and copied, not changed.
    pub fixed: bool,
    /// What is in it can't be used.
    pub invalid: bool,
    /// It holds a number, and the text is only how that is written.
    pub number: Option<Number>,
    /// Whether the app hears that the keyboard went elsewhere.
    pub tells_leave: bool,
    pub tells_tab: bool,
    pub guesses: bool,
}

/// What a field is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldKind {
    #[default]
    Text,
    /// Shows dots instead of letters, and never gives the text to the clipboard, to tests or to screen readers.
    Password,
    /// Records a key combination that is pressed.
    Keys,
}

/// A field for one line of text. Every change arrives as `What::Change(Value::Text(…))`: put the text into your state, or
/// the field shows the old one again. `Return` tells [`What::Submit`](crate::What::Submit) if the window has no default
/// button, and `Esc` [`What::Cancel`](crate::What::Cancel) if it has none for that.
///
/// ```
/// # use doma_toolkit::*;
/// # let message = String::new();
/// text_field("changes.message", message.as_str()).name("Message").hint("What did you change?").grow();
/// ```
#[track_caller]
pub fn text_field(id: impl Into<String>, text: impl Into<Words>) -> View {
    make(id, Kit::TextInput, text, FieldKind::Text)
}

/// A field for a password. It shows dots, can't be copied from, and has no steps to undo. The app gets the text with
/// [`What::Change`](crate::What::Change) and should keep it in a type that forgets it.
#[track_caller]
pub fn password_field(id: impl Into<String>, text: impl Into<Words>) -> View {
    make(id, Kit::PasswordInput, text, FieldKind::Password)
}

/// A field that finds something while one types. It leaves `Up`, `Down`, `Page Up` and `Page Down` to the control around
/// it, which can lead them through the results.
#[track_caller]
pub fn search_field(id: impl Into<String>, text: impl Into<Words>) -> View {
    make(id, Kit::SearchInput, text, FieldKind::Text)
}

/// A field that records a key combination. While it has the keyboard, a combination with `Ctrl`, `Alt` or `Super`, or a key
/// such as `F5`, arrives as [`What::Custom`](crate::What::Custom) with the keys as a JSON string, in the form the
/// profile uses: `Ctrl+Alt+Delete`, `Super+Page_Up`. It doesn't do what it usually does, not even if it belongs to the
/// desktop. Everything else is typed as in any field and arrives as `What::Change`.
#[track_caller]
pub fn keys_field(id: impl Into<String>, keys: impl Into<Words>) -> View {
    make(id, Kit::TextInput, keys, FieldKind::Keys)
}

/// A field for a number from `range`. `Up` and `Down` go one `.step(…)` further, `Page Up` and `Page Down` ten. The app hears
/// `What::Change(Value::Number(…))` as soon as what is typed is such a number. Anything else is marked and changes
/// nothing: the app has the number from before again, and so does the field when the keyboard leaves it.
#[track_caller]
pub fn number_field(id: impl Into<String>, value: f64, range: RangeInclusive<f64>) -> View {
    let number = Number {
        value,
        least: *range.start(),
        most: *range.end(),
        step: 1.0,
    };
    let text = number.written();
    let field = Field {
        text: text.as_str().into(),
        number: Some(number),
        ..Field::default()
    };
    View::of(id, Kit::SpinButton, field)
        .value(text)
        .text(crate::look::Type::Number)
}

#[track_caller]
fn make(id: impl Into<String>, role: Kit, text: impl Into<Words>, kind: FieldKind) -> View {
    let text = text.into();
    let value = match kind {
        // Whether there is something is no secret.
        FieldKind::Password if !text.is_empty() => "hidden".to_string(),
        _ => text.to_string(),
    };
    let field = Field {
        text,
        kind,
        ..Field::default()
    };
    View::of(id, role, field).value(value)
}

impl View {
    /// Changes a control of this kind. Any other stays as it is.
    pub(super) fn with_control<T: Control + Clone>(mut self, change: impl FnOnce(&mut T)) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<T>());
        if let Some(own) = own {
            let mut own = own.clone();
            change(&mut own);
            self.control = Some(std::rc::Rc::new(own));
        }
        self
    }

    /// What stands in an empty field. Also its name, if it has no other.
    pub fn hint(mut self, hint: impl Into<Words>) -> View {
        let hint = hint.into();
        if self.name.is_empty() {
            self.name = hint.to_string();
        }
        self.with_control::<Field>(|field| field.hint = hint.clone())
            .with_control::<super::LongText>(|area| area.hint = hint)
    }

    /// What is selected when a field gets the keyboard for the first time, such as a file name without its ending.
    pub fn select(self, range: Range<usize>) -> View {
        self.with_control::<Field>(|field| field.select = Some(range))
    }

    /// The click that brings the keyboard selects the whole text, and only the next one puts the cursor somewhere. The same
    /// after `Return`, and when the app shows another text. For an address, which is mostly replaced.
    pub fn click_selects_all(self) -> View {
        self.with_control::<Field>(|field| field.whole = true)
            .with_control::<super::LongText>(|area| area.whole = true)
    }

    /// How far `Up` and `Down` go in a [`number_field`].
    pub fn step(self, step: f64) -> View {
        self.with_control::<Field>(|field| {
            if let Some(number) = &mut field.number {
                number.step = step;
            }
        })
    }

    /// Tells [`What::Leave`](crate::What::Leave) when the keyboard goes from this field to another control or window. For
    /// a form without a button to save it.
    pub fn tells_leave(self) -> View {
        self.with_control::<Field>(|field| field.tells_leave = true)
    }

    /// `Tab` and `Shift+Tab` in this field come to the app as [`What::Key`](crate::What::Key), instead of going on to the next
    /// control. For a field that is one of many in a list, such as a name.
    pub fn tells_tab(self) -> View {
        self.with_control::<Field>(|field| field.tells_tab = true)
    }

    /// While somebody types in this field, a list below it helps. [`App::menu`](crate::App::menu) says what is in it, for the ID
    /// `<id>.guess`, and is asked again whenever the app has changed. The field keeps the keyboard: the arrow keys choose,
    /// `Return` uses what is chosen, and `Tab` tells [`What::Complete`](crate::What::Complete). `Esc` closes the list.
    pub fn guesses(self) -> View {
        self.with_control::<Field>(|field| field.guesses = true)
    }

    /// The text of a field can be selected and copied, not changed.
    pub fn read_only(self) -> View {
        self.with_control::<Field>(|field| field.fixed = true)
            .with_control::<super::LongText>(|area| area.fixed = true)
    }

    /// Marks a field whose text can't be used. Say why with a [`field_note`](crate::field_note) below it.
    pub fn invalid(self, invalid: bool) -> View {
        self.with_control::<Field>(|field| field.invalid = invalid)
            .with_control::<super::LongText>(|area| area.invalid = invalid)
    }
}

impl Field {
    fn rules(&self) -> Rules {
        Rules {
            secret: self.kind == FieldKind::Password,
            fixed: self.fixed,
            lines: false,
            whole: self.whole,
            tabs: false,
        }
    }

    fn hand(&self, style: crate::look::Type) -> Hand {
        Hand {
            style,
            letters: None,
            wrap: None,
            diff: false,
        }
    }
}

impl Control for Field {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let (height, side) = (look.size.field.height, look.size.field.padding);
        let side = Some(Len::Px(side));
        Lay {
            height: Some(Len::Px(height)),
            min_width: Some(Len::Px(0.0)),
            padding: [None, side, None, side],
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Field)
    }

    /// As wide as a short sentence, if nobody says otherwise.
    fn measure(&self, _: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let line = cx.text(&TextSpec::new("0", cx.text_style())).size();
        let wide = line.width * 24;
        Size::new(
            space.width.limit().map_or(wide, |most| wide.min(most)),
            line.height,
        )
    }

    fn baseline(&self, _: &View, cx: &mut MeasureCx) -> Option<i32> {
        Some(cx.text(&TextSpec::new("0", cx.text_style())).baseline())
    }

    /// The text, above the box and cut off at its padding.
    fn draw_over(&self, cx: &mut DrawCx) {
        let port = cx.inner();
        let rules = self.rules();
        let hand = self.hand(cx.text_style());
        let mut edit = std::mem::take(cx.state::<Edit>());
        match self.number {
            // What is half typed stays, as long as it can become a number.
            Some(number) if cx.mood().focused && number.leaves(&edit.text) && edit.was_used() => {
                edit.stay(&self.text);
            }
            _ => edit.follow_first(&self.text, true, rules, self.select.as_ref()),
        }
        let refused = self.number.is_some_and(|number| number.refuses(&edit.text));
        let wide = cx.px(1.0);
        let caret = edit.caret(rules, hand, &mut cx.measure());
        let sheet = edit.sheet(rules, hand, &mut cx.measure());
        // As far to the left as the cursor allows. Without the keyboard, the beginning shows.
        let most = (sheet.width + wide - port.width).max(0);
        edit.scroll = if cx.mood().focused {
            edit.scroll
                .clamp(
                    caret.right() - port.width,
                    caret.x.max(caret.right() - port.width),
                )
                .clamp(0, most)
        } else {
            0
        };
        let whole = cx.rect();
        let top = whole.y + middle(whole.height, sheet.height, cx.scale());
        let corner = cx.rect().origin();
        edit.origin = Point::new(port.x - edit.scroll - corner.x, top - corner.y);
        edit.port = port.translate(-corner.x, -corner.y);
        let shown = edit.shown(rules);
        let lines = Written {
            text: &shown,
            sheet: &sheet,
        };
        let ground = Ground {
            selected: if cx.mood().focused {
                edit.selected_shown(rules)
            } else {
                0..0
            },
            unfinished: edit.unfinished(rules),
            origin: edit.origin,
            hint: &self.hint,
            invalid: self.invalid || refused,
            ink: refused.then_some(Paint::Warn),
            // The last letter may lean out of its place.
            port: Rect::from_edges(port.x - wide, port.y, port.right() + wide, port.bottom()),
            rules,
            hand,
            width: sheet.width,
            diff: None,
        };
        paint::text(&lines, caret, ground, cx);
        *cx.state::<Edit>() = edit;
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if self.tells_leave && matches!(input, Input::Blur) {
            cx.tell(crate::What::Leave);
        }
        if self.tells_tab
            && let Input::Key(press) = input
            && press.key == crate::Key::Tab
            && (press.mods.is_none() || press.mods == crate::Mods::SHIFT)
        {
            // What comes next is another name, however fast somebody types.
            cx.state::<Edit>().done();
            cx.tell(crate::What::Key(press.clone()));
            return true;
        }
        let hand = self.hand(cx.text_style);
        if let Input::Press { button, .. } = input {
            let first = std::mem::take(&mut cx.state::<Edit>().fresh);
            if self.whole && first && *button == crate::MouseButton::Left {
                return true;
            }
        }
        if self.kind == FieldKind::Keys && keys::input(input, cx) {
            return true;
        }
        let select = self.select.as_ref();
        match self.number {
            None => edit::input(
                &self.text,
                self.rules(),
                hand,
                select,
                input,
                cx,
                edit::tell_text,
            ),
            Some(number) => {
                if number::ends_typing(input) {
                    number.accept(cx);
                }
                if let Input::Key(press) = input
                    && !self.fixed
                {
                    if let Some(next) = number.step(press) {
                        // Whatever was typed, the field shows the number the app has now.
                        edit::set(&self.text, &next.written(), self.rules(), cx, |_, _| {});
                        number.tell_number(next.value, cx);
                        number.accept(cx);
                        return true;
                    }
                    if number::is_no_digit(press) {
                        return true;
                    }
                }
                let tell = |text: &str, cx: &mut InputCx| number.tell(text, cx);
                edit::input(&self.text, self.rules(), hand, select, input, cx, tell)
            }
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn always_shows_focus(&self) -> bool {
        true
    }

    /// The cursor in it says enough.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        Cursor::Text
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.fixed { &[] } else { &["set-value"] }
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "set-value" {
            return Err(Refusal::unsupported(action));
        }
        let value = value.unwrap_or_default();
        let Some(number) = self.number else {
            edit::set(&self.text, value, self.rules(), cx, edit::tell_text);
            return Ok(());
        };
        if number.read(value).is_none() {
            return Err(Refusal::new(
                "unsupported",
                format!(
                    "\"{value}\" is not a number from {} to {}.",
                    number.least, number.most
                ),
            ));
        }
        edit::set(&self.text, value, self.rules(), cx, |text, cx| {
            number.tell(text, cx)
        });
        number.accept(cx);
        Ok(())
    }

    fn describe(&self, node: &mut accesskit::Node) {
        describe(&self.hint, self.fixed, self.invalid, node);
        if let Some(number) = self.number {
            node.set_numeric_value(number.value);
            node.set_min_numeric_value(number.least);
            node.set_max_numeric_value(number.most);
            node.set_numeric_value_step(number.step);
        }
    }
}

pub(super) fn describe(hint: &str, fixed: bool, invalid: bool, node: &mut accesskit::Node) {
    if !hint.is_empty() {
        node.set_placeholder(hint);
    }
    if fixed {
        node.set_read_only();
    }
    if invalid {
        node.set_invalid(accesskit::Invalid::True);
    }
}
