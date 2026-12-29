//! Texts of many lines: to write, or only to read.

use accesskit::Role as Kit;

use super::{
    edit::{self, Edit, Rules},
    field::describe,
    paint::{self, Ground},
    sheet::{Hand, Written, sheet_of},
};
use crate::{
    control::{Control, Cursor, Input, InputCx, MeasureCx, Refusal, Room, Space},
    draw::DrawCx,
    event::Key,
    geometry::{Point, Size},
    look::{Look, Part, Type},
    style::{Align, Lay, Len},
    view::{Scroll, View, Words},
};

/// A text of many lines that scrolls by itself.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LongText {
    pub text: Words,
    pub hint: Words,
    /// The text can be selected and copied, not changed.
    pub fixed: bool,
    /// The click that brings the keyboard leaves all of it selected.
    pub whole: bool,
    pub invalid: bool,
    /// Lines that are too long go on in the next one.
    pub wrap: bool,
    /// The lines are those of a unified diff.
    pub diff: bool,
}

/// Many lines to type into. `Return` begins a new line, everything else is as in a [`text_field`](crate::text_field).
/// It fills the room it gets and scrolls.
#[track_caller]
pub fn text_area(id: impl Into<String>, text: impl Into<Words>) -> View {
    let area = LongText {
        text: text.into(),
        wrap: true,
        ..LongText::default()
    };
    make(id, Kit::MultilineTextInput, area).surface(Part::Field)
}

/// A long text to read and copy from, such as a log or a script. Lines aren't broken unless you say `.wrapped()`.
#[track_caller]
pub fn long_text(id: impl Into<String>, text: impl Into<Words>) -> View {
    let area = LongText {
        text: text.into(),
        fixed: true,
        ..LongText::default()
    };
    make(id, Kit::Document, area)
        .surface(Part::Sunk)
        .text(Type::Mono)
}

/// A unified diff, as `git diff` writes it, with the colors of the design. It can be selected and copied.
///
/// Only the names of the files stay of the lines before a change: what else git says there is for programs.
#[track_caller]
pub fn diff_view(id: impl Into<String>, diff: &str) -> View {
    let area = LongText {
        text: readable(diff).into(),
        fixed: true,
        diff: true,
        ..LongText::default()
    };
    make(id, Kit::Document, area)
        .name("Changes")
        .surface(Part::Diff)
        .text(Type::Diff)
}

#[track_caller]
fn make(id: impl Into<String>, role: Kit, area: LongText) -> View {
    let extent = Extent(area.clone());
    // Whoever asks what is in a window doesn't want a whole book.
    let most = area.text.floor_char_boundary(20_000);
    let mut view = View::of(id, role, area.clone())
        .value(&area.text[..most])
        .grow();
    let mut inside = View::new();
    inside.control = Some(std::rc::Rc::new(extent));
    view.children = vec![inside];
    view.scroll = Some(Scroll {
        across: !area.wrap,
        down: true,
        ..Scroll::default()
    });
    view
}

/// Leaves out what only programs need, and says it in words: `index` lines, modes, and the names above a change.
fn readable(diff: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut inside = false;
    let mut name = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            inside = false;
            // "a/profile.toml b/profile.toml": the second one is the name it has now.
            let file = rest.split_once(" b/").map_or(rest, |(_, file)| file);
            name = Some(lines.len());
            lines.push(file.trim_matches('"').to_string());
        } else if line.starts_with("@@") {
            // The first change needs no mark of its own.
            if inside {
                lines.push("  ...".into());
            }
            inside = true;
        } else if line.starts_with('\\') {
            // "No newline at end of file" is nothing the owner has to know.
        } else if inside {
            let (sign, text) = line.split_at_checked(1).unwrap_or((" ", ""));
            lines.push(format!("{sign} {}", text.replace('\t', "    ")));
        } else if let Some(name) = name {
            let note = if line.starts_with("new file") {
                "   (new file)"
            } else if line.starts_with("deleted file") {
                "   (removed)"
            } else if line.starts_with("Binary files") {
                "   (not text)"
            } else {
                continue;
            };
            lines[name].push_str(note);
        } else if let Some(file) = line.strip_prefix("+++ ") {
            // Without the first line of git.
            lines.push(file.strip_prefix("b/").unwrap_or(file).to_string());
        } else if !line.starts_with("--- ") && !line.is_empty() {
            lines.push(line.to_string());
        }
    }
    lines.join("\n")
}

impl LongText {
    fn rules(&self) -> Rules {
        Rules {
            secret: false,
            fixed: self.fixed,
            lines: true,
            whole: self.whole,
            tabs: false,
        }
    }

    fn hand(&self, style: Type, width: i32) -> Hand {
        Hand {
            style,
            letters: None,
            wrap: self.wrap.then_some(width.max(1)),
            diff: self.diff,
        }
    }

    /// Between the edge and the text, sideways and above.
    fn room(&self, look: &Look, scale: f32) -> (i32, i32) {
        if self.diff {
            return (0, 0);
        }
        let px = |logical| crate::control::px(logical, scale);
        (px(look.size.field.padding), px(2.0))
    }
}

impl View {
    /// Lines of a long text that don't fit go on in the next line.
    pub(crate) fn wrap_area(self, wrap: bool) -> View {
        let mut view = self.with_control::<LongText>(|area| area.wrap = wrap);
        let area = view
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<LongText>())
            .cloned();
        if let (Some(area), Some(inside)) = (area, view.children.first_mut()) {
            inside.control = Some(std::rc::Rc::new(Extent(area)));
            if let Some(scroll) = &mut view.scroll {
                scroll.across = !wrap;
            }
        }
        view
    }
}

/// As large as the whole text, so that the area around it knows how far it can scroll.
#[derive(Debug, PartialEq)]
struct Extent(LongText);

impl Control for Extent {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            // As wide as its longest line, even if the area is narrower.
            align_self: Some(if self.0.wrap {
                Align::Stretch
            } else {
                Align::Start
            }),
            ..Lay::default()
        }
    }

    fn measure(&self, _: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let area = &self.0;
        let (side, above) = area.room(cx.look, cx.scale());
        let width = match space.width {
            Room::Exactly(px) | Room::AtMost(px) => px,
            Room::Any => i32::MAX / 4,
            Room::Least => 0,
        };
        let hand = area.hand(cx.text_style(), width - side * 2);
        let sheet = sheet_of(&area.text, hand, cx);
        let below = if area.diff { cx.px(8.0) } else { above };
        Size::new(sheet.width + side * 2, sheet.height + above + below)
    }
}

impl Control for LongText {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            min_width: Some(Len::Px(0.0)),
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        let Some(scrolled) = cx.scrolled else { return };
        let port = scrolled.port;
        let (side, above) = self.room(cx.look, cx.scale());
        let rules = self.rules();
        let hand = self.hand(cx.text_style(), port.width - side * 2);
        let mut edit = std::mem::take(cx.state::<Edit>());
        edit.follow(&self.text, true, rules);
        let caret = edit.caret(rules, hand, &mut cx.measure());
        let sheet = edit.sheet(rules, hand, &mut cx.measure());
        let corner = cx.rect().origin();
        edit.origin = Point::new(
            port.x + side - scrolled.at.x - corner.x,
            port.y + above - scrolled.at.y - corner.y,
        );
        edit.port = port.translate(-corner.x, -corner.y);
        edit.width = port.width - side * 2;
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
            invalid: self.invalid,
            ink: None,
            port,
            rules,
            hand,
            width: sheet.width,
            diff: self.diff.then_some(lines),
        };
        paint::text(&lines, caret, ground, cx);
        *cx.state::<Edit>() = edit;
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        // Beside the text is its scroll bar.
        if let Input::Press { at, .. } = input
            && cx.in_content(*at).is_none()
        {
            return false;
        }
        if let Input::Press { button, .. } = input {
            let first = std::mem::take(&mut cx.state::<Edit>().fresh);
            if self.whole && first && *button == crate::MouseButton::Left {
                return true;
            }
        }
        // Who only reads sees no cursor that keys could move. They scroll, and select together with `Shift`.
        if self.fixed
            && let Input::Key(press) = input
            && press.mods.is_none()
        {
            match press.key {
                Key::Left | Key::Right if !self.wrap => {
                    let step = cx.px(cx.look().size.scroll.step);
                    let left = press.key == Key::Left;
                    cx.scroll_by(if left { -step } else { step }, 0);
                    return true;
                }
                Key::Left | Key::Right | Key::Up | Key::Down => return false,
                Key::PageUp | Key::PageDown | Key::Home | Key::End => return false,
                _ => {}
            }
        }
        let hand = self.hand(cx.text_style, cx.state::<Edit>().width);
        edit::input(
            &self.text,
            self.rules(),
            hand,
            None,
            input,
            cx,
            edit::tell_text,
        )
    }

    fn focusable(&self) -> bool {
        true
    }

    /// Where one writes, the line around it shows that. A text to read only shows it after `Tab`.
    fn always_shows_focus(&self) -> bool {
        !self.fixed
    }

    fn cursor(&self) -> Cursor {
        Cursor::Text
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.fixed { &[] } else { &["set-value"] }
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "set-value" || self.fixed {
            return Err(Refusal::unsupported(action));
        }
        edit::set(
            &self.text,
            value.unwrap_or_default(),
            self.rules(),
            cx,
            edit::tell_text,
        );
        Ok(())
    }

    fn describe(&self, node: &mut accesskit::Node) {
        describe(&self.hint, self.fixed, self.invalid, node);
    }
}
