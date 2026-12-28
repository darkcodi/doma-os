//! Questions: an icon, words beside it, and buttons below.

use accesskit::Role as Kit;

use crate::{
    app::WindowSpec,
    control::Control,
    controls::{RichText, paragraph, rich},
    look::{Look, Type},
    style::{Align, Flow, Justify, Lay, Len},
    view::View,
};

use super::progress;

/// The content of a window that asks something: an icon, whatever belongs to the question, and buttons at the right.
///
/// ```
/// use doma_toolkit::{button, check_box, column, dialog, text};
/// dialog("blender", [
///     text("On which computers?").strong(),
///     column([
///         check_box("install.computer.desktop", "desktop", true),
///         check_box("install.computer.thinkpad", "thinkpad", false),
///     ]).margins(8.0, 0.0, 0.0, 0.0),
/// ], [
///     button("install.cancel", "Cancel").on_escape(),
///     button("install.confirm", "Install").on_return(),
/// ]);
/// ```
///
/// The button for `Return` comes last, at the right. Mark the one for `Esc` too: that key then uses it, and without one
/// the app gets `What::Cancel`. The window is a [`WindowSpec::dialog`] or [`WindowSpec::alert`].
///
/// With the picture of a question, a warning or a mistake, its window has a sound when it opens.
#[track_caller]
pub fn dialog(
    icon: impl Into<String>,
    content: impl IntoIterator<Item = View>,
    foot: impl IntoIterator<Item = View>,
) -> View {
    let sizes = &Look::built_in().size.message;
    let [top, right, bottom, left] = sizes.padding;
    let icon = icon.into();
    let sound = match icon.as_str() {
        "question" => Some("question"),
        "warn" | "warning" => Some("warning"),
        "error" => Some("wrong"),
        _ => None,
    };
    let picture = crate::controls::icon(icon, 32.0).align_self(Align::Start);
    let words = crate::column(content).grow();
    let above = crate::row([picture, words.paddings(2.0, 0.0, 0.0, 0.0)])
        .align(Align::Stretch)
        .gap(sizes.icon_gap)
        .paddings(top, right, 0.0, left)
        .grow();
    let view = crate::column([above, buttons(foot).paddings(0.0, right, bottom, left)])
        .gap(look_gap())
        .min_height(sizes.height)
        .grow();
    View { sound, ..view }
}

/// Puts the buttons of a [`dialog`] into the middle of the window, as in every message box.
pub fn in_the_middle(mut dialog: View) -> View {
    if let Some(foot) = dialog.children.last_mut() {
        foot.lay.justify = Some(Justify::Center);
        // The sides of a dialog differ, and the middle is that of the window.
        foot.lay.padding[1] = foot.lay.padding[3];
    }
    dialog
}

/// Between the words of a question and its buttons.
fn look_gap() -> f32 {
    Look::built_in().size.unit * 3.0
}

/// Buttons in the lower right corner of a window or group box, with the distance the design has between them.
#[track_caller]
pub fn buttons(buttons: impl IntoIterator<Item = View>) -> View {
    View {
        control: Some(std::rc::Rc::new(Buttons)),
        ..View::new().children(buttons)
    }
}

/// A message box, for a question that needs nothing but words: what happens, what that means below it, and buttons in the
/// middle.
///
/// ```
/// use doma_toolkit::{alert, button};
/// alert("files.delete", "warn", "Delete “notes.txt” for good?", "No copy of it is left.", [
///     button("files.delete.cancel", "Cancel").on_escape(),
///     button("files.delete.confirm", "Delete").on_return(),
/// ]);
/// ```
///
/// The words are the labels `<id>.question` and `<id>.more`. An empty `more` is left out.
#[track_caller]
pub fn alert(
    id: impl Into<String>,
    icon: impl Into<String>,
    question: impl Into<String>,
    more: impl Into<RichText>,
    foot: impl IntoIterator<Item = View>,
) -> View {
    let id = id.into();
    let question = question.into();
    let sizes = &Look::built_in().size.message;
    let more = rich(format!("{id}.more"), more.into()).wrapped();
    let more = (!more.name.is_empty()).then(|| more.margins(sizes.second, 0.0, 0.0, 0.0));
    let words = paragraph(question.as_str()).id(format!("{id}.question"));
    let foot = foot.into_iter().map(|mut button| {
        button.lay.min_width.get_or_insert(Len::Px(sizes.buttons));
        button
    });
    let foot: Vec<View> = foot.collect();
    // With another picture, such as that of what it is about, it is a question if there is something to choose.
    let asks = (foot.len() > 1).then_some("question");
    let mut view = in_the_middle(dialog(icon, std::iter::once(words).chain(more), foot));
    view.sound = view.sound.or(asks);
    view.id(id).name(question).role(Kit::AlertDialog)
}

/// Seconds that run out. The app keeps it, and calls [`tick`](Countdown::tick) every second.
///
/// ```
/// # use doma_toolkit::*;
/// # use std::time::Duration;
/// # enum Msg { Tick }
/// # struct Displays { trial: Option<Countdown> }
/// # impl Displays {
/// fn try_layout(&mut self, cx: &mut Cx<Msg>) {
///     self.trial = Some(Countdown::new(15));
///     cx.after(Duration::from_secs(1), Msg::Tick);
/// }
/// fn tick(&mut self, cx: &mut Cx<Msg>) {
///     if self.trial.as_mut().is_some_and(Countdown::tick) {
///         cx.after(Duration::from_secs(1), Msg::Tick);
///     } else {
///         self.trial = None;      // over: put the old layout back
///     }
/// }
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Countdown {
    whole: u32,
    left: u32,
}

impl Countdown {
    pub fn new(seconds: u32) -> Countdown {
        Countdown {
            whole: seconds,
            left: seconds,
        }
    }

    /// One second less. False when the time is over.
    pub fn tick(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.left > 0
    }

    /// For a clock that somebody else keeps.
    pub fn set_left(&mut self, seconds: u32) {
        self.left = seconds.min(self.whole);
    }

    pub fn left(self) -> u32 {
        self.left
    }

    /// What is left, from 1 to 0.
    pub fn part(self) -> f64 {
        f64::from(self.left) / f64::from(self.whole.max(1))
    }

    /// `15 seconds`, `1 second`.
    pub fn words(self) -> String {
        match self.left {
            1 => "1 second".into(),
            left => format!("{left} seconds"),
        }
    }
}

/// A question that answers itself when the time is over: keep this layout?
///
/// ```
/// use doma_toolkit::{Countdown, button, countdown};
/// let left = Countdown::new(15);
/// countdown(
///     "settings.displays.trial",
///     "display",
///     "Keep this layout?",
///     format!("The previous one returns in {}.", left.words()),
///     left,
///     [
///         button("settings.displays.revert", "Go back").on_escape(),
///         button("settings.displays.confirm", "Keep this layout").on_return(),
///     ],
/// );
/// ```
#[track_caller]
pub fn countdown(
    id: impl Into<String>,
    icon: impl Into<String>,
    question: impl Into<String>,
    words: impl Into<String>,
    left: Countdown,
    foot: impl IntoIterator<Item = View>,
) -> View {
    let id = id.into();
    let question = question.into();
    let words = words.into();
    let content = [
        paragraph(question.as_str()).id(format!("{id}.question")),
        paragraph(words.as_str())
            .id(format!("{id}.more"))
            .text(Type::Number)
            .margins(6.0, 0.0, 9.0, 0.0),
        progress(format!("{id}.left"), words, left.part()).value(left.left().to_string()),
    ];
    dialog(icon, content, foot)
        .id(id)
        .name(question)
        .role(Kit::AlertDialog)
}

impl WindowSpec {
    /// A dialog in the size questions have in the design.
    pub fn alert(
        key: impl Into<String>,
        title: impl Into<String>,
        parent: impl Into<String>,
    ) -> WindowSpec {
        let look = Look::built_in();
        let width = look.size.message.width;
        WindowSpec::dialog(key, title, parent, width)
    }
}

#[derive(Debug, PartialEq)]
struct Buttons;

impl Control for Buttons {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            justify: Some(Justify::End),
            gap: Some(Len::Px(look.size.button.between)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }
}
