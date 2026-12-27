//! A field in the place of a name, in a list, an icon view or a tree.

use std::rc::Rc;

use crate::{
    app::ViewCx,
    control::{Control, Cursor, Input, InputCx, MeasureCx, Refusal, Space},
    draw::DrawCx,
    event::{Key, What},
    geometry::Size,
    look::{Look, Part},
    style::Lay,
    text::TextSpec,
    text_input::text_field,
    view::{View, Words},
};

/// Beside the name there is room for the next letter, and an empty field is still a field.
const MORE: f32 = 9.0;
const LEAST: f32 = 40.0;

/// A field that stands where the name of a row or an icon is, while it is changed. Put it into the row instead of the
/// text, and give it the keyboard with [`Cx::focus`](crate::Cx::focus). The name without its ending is selected.
///
/// The app hears [`What::Change`] as from any field, [`What::Submit`] for `Return` and when the keyboard goes elsewhere,
/// for example with a click beside it, [`What::Cancel`] for `Esc`, and [`What::Key`] for `Tab`, which is a good way to the
/// name of the next file. Then stop showing it, and give the keyboard back
/// to the list. A name that is taken: keep showing it, with [`View::invalid`] before [`in_place`].
#[track_caller]
pub fn rename_field(id: impl Into<String>, text: impl Into<Words>, cx: &ViewCx) -> View {
    let text = text.into();
    let stem = stem(&text);
    let field = text_field(id, text).name("New name").select(0..stem);
    in_place(field.tells_tab(), cx)
}

/// Makes a field ready to stand in a row: as low as the row, and done as soon as the keyboard goes elsewhere.
pub fn in_place(field: View, cx: &ViewCx) -> View {
    let height = cx.look().size.list.name + 1.0;
    let mut field = field
        .height(height)
        .surface(Part::Naming)
        .paddings(0.0, 3.0, 0.0, 3.0);
    if let Some(control) = field.control.take() {
        field.control = Some(Rc::new(InPlace(control, MORE)));
    }
    field
}

/// The same field with its words in the middle, for below an icon.
pub(super) fn in_middle(field: View) -> View {
    let own = field.control.as_ref();
    let own = own.and_then(|control| control.as_any().downcast_ref::<InPlace>());
    let Some(InPlace(control, _)) = own else {
        return field;
    };
    // The room for the next letter is on both sides.
    let before = (MORE / 2.0).ceil();
    let control = InPlace(control.clone(), MORE - before);
    let mut field = field.paddings(0.0, 3.0, 0.0, 3.0 + before);
    field.control = Some(Rc::new(control));
    field
}

/// How many bytes of a file name come before its ending.
fn stem(name: &str) -> usize {
    // `.config` and `archive.` have no ending.
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() => {
            let packed = name[..at]
                .strip_suffix(".tar")
                .filter(|stem| !stem.is_empty());
            packed.map_or(at, str::len)
        }
        _ => name.len(),
    }
}

/// A field that ends with `Return`, `Esc` or a click elsewhere, whatever buttons the window has.
#[derive(Debug)]
struct InPlace(
    Rc<dyn Control>,
    /// How much wider than its words it is.
    f32,
);

impl PartialEq for InPlace {
    fn eq(&self, other: &InPlace) -> bool {
        self.0.same(&*other.0) && self.1 == other.1
    }
}

impl Control for InPlace {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Key(press) if press.is(Key::Return) => {
                if !press.repeat {
                    cx.tell(What::Submit);
                }
                true
            }
            Input::Key(press) if press.is(Key::Escape) => {
                cx.tell(What::Cancel);
                true
            }
            Input::Blur => {
                self.0.input(input, cx);
                if cx.window_is_active() {
                    cx.tell(What::Submit);
                }
                true
            }
            // The list below it stays where it is.
            Input::Key(press)
                if matches!(press.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) =>
            {
                self.0.input(input, cx);
                true
            }
            _ => self.0.input(input, cx),
        }
    }

    fn lay(&self, view: &View, look: &Look) -> Lay {
        self.0.lay(view, look)
    }

    fn surface(&self, view: &View) -> Option<Part> {
        self.0.surface(view)
    }

    /// As wide as the name, and it grows while one types.
    fn measure(&self, view: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let least = self.0.measure(view, space, cx);
        let name = view.value.as_deref().unwrap_or_default();
        let name = cx.text(&TextSpec::new(name, cx.text_style())).size();
        let width = (name.width + cx.px(self.1)).max(cx.px(LEAST));
        Size::new(
            space.width.limit().map_or(width, |most| width.min(most)),
            least.height,
        )
    }

    fn baseline(&self, view: &View, cx: &mut MeasureCx) -> Option<i32> {
        self.0.baseline(view, cx)
    }

    fn draw(&self, cx: &mut DrawCx) {
        self.0.draw(cx);
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        self.0.draw_over(cx);
    }

    fn focusable(&self) -> bool {
        true
    }

    fn always_shows_focus(&self) -> bool {
        self.0.always_shows_focus()
    }

    /// In a row there is no room for a line around it, and the cursor shows where the keyboard is.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        self.0.cursor()
    }

    fn actions(&self) -> &'static [&'static str] {
        self.0.actions()
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        self.0.act(action, value, cx)
    }

    fn describe(&self, node: &mut accesskit::Node) {
        self.0.describe(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ending_of_a_name_stays() {
        for (name, kept) in [
            ("studio-notes.txt", "studio-notes"),
            ("backup.tar.gz", "backup"),
            ("Projects", "Projects"),
            (".config", ".config"),
            (".tar.gz", ".tar"),
            ("end.", "end."),
            ("v1.2 plan.pdf", "v1.2 plan"),
            ("", ""),
        ] {
            assert_eq!(&name[..stem(name)], kept);
        }
    }
}
