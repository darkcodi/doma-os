//! Group boxes, and labels that line up with their controls.

use accesskit::Role as Kit;

use crate::{
    control::Control,
    controls::text,
    draw::DrawCx,
    geometry::{Point, Rect},
    look::{Look, Paint, Part, State, Type},
    style::{Align, Flow, Lay, Len, Track},
    text::TextSpec,
    view::View,
};

/// The box of a [`group`]. Its title sits on the border.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupBox;

/// A box around controls that belong together.
///
/// ```
/// use doma_toolkit::{group, switch};
/// group("settings.night-light", "Night light", [
///     switch("settings.night-light.on", "On from sunset to sunrise", true),
/// ]);
/// ```
#[track_caller]
pub fn group(
    id: impl Into<String>,
    title: impl Into<String>,
    children: impl IntoIterator<Item = View>,
) -> View {
    View::of(id, Kit::Group, GroupBox)
        .name(title)
        .children(children)
}

impl Control for GroupBox {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        let sizes = &look.size.group;
        let side = |px: f32| Some(Len::Px(px));
        let titled = !view.name.is_empty();
        Lay {
            flow: Some(Flow::Column),
            padding: [
                side(if titled { sizes.top } else { sizes.bottom }),
                side(sizes.side),
                side(sizes.bottom),
                side(sizes.side),
            ],
            margin: [titled.then_some(Len::Px(sizes.above)), None, None, None],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        cx.surface_as(Part::Group, State::Rest, rect);
        let name = cx.view().name.clone();
        if name.is_empty() {
            return;
        }
        let look = cx.look;
        let sizes = &look.size.group;
        let line = cx.px(1.0);
        let left = rect.x + cx.px(sizes.title_left);
        let padding = cx.px(sizes.title_padding);
        let style = look.surface(Part::Group, State::Rest).text;
        let most = rect.right() - line - left - 2 * padding;
        let words = cx.lay_out_as(&TextSpec::new(name, style).within(most.max(0)));
        let size = words.size();
        let ground = Rect::new(
            left,
            rect.y - cx.px(sizes.above),
            size.width + 2 * padding,
            size.height,
        );
        // The border stops at both ends of the title.
        cx.fill(ground, cx.color(Paint::Face));
        cx.text(&words, Point::new(left + padding, ground.y));
    }
}

/// The columns of a [`form`].
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    /// How wide the labels are. `None` is the width that all pages of Control Panel have in common.
    pub labels: Option<Track>,
}

/// A line of a [`form`]: what it is, and the control for it. The control gets the words as its name, if it has none.
/// Longer controls such as a field should [`grow`](View::grow).
#[track_caller]
pub fn line(words: impl Into<View>, control: impl Into<View>) -> [View; 2] {
    let words = words.into();
    let mut control = control.into();
    name(&mut control, &words.name);
    [words, crate::row([control]).gap(8.0)]
}

/// Gives the first control without a name this one.
fn name(view: &mut View, words: &str) -> bool {
    if view.control.is_some() && view.role != crate::Role::Is(Kit::Label) {
        if view.name.is_empty() {
            view.name = words.trim_end_matches(':').to_string();
        }
        return true;
    }
    view.children.iter_mut().any(|child| name(child, words))
}

/// Labels and, beside them, their controls, so that all of them line up.
///
/// ```
/// use doma_toolkit::{drop_down, form, line, row, text};
/// form([
///     line("Resolution", row([
///         drop_down("displays.resolution", Some(0), ["2560 × 1440", "1920 × 1080"]),
///         text("at").soft(),
///         drop_down("displays.rate", Some(1), ["60 Hz", "144 Hz"]),
///     ]).gap(8.0)),
///     line("Scale", drop_down("displays.scale", Some(0), ["100%", "125%"])),
///     line(text("Address").soft(), "192.168.1.24"),
/// ]);
/// ```
#[track_caller]
pub fn form(lines: impl IntoIterator<Item = [View; 2]>) -> View {
    View {
        control: Some(std::rc::Rc::new(Form { labels: None })),
        ..View::new().children(lines.into_iter().flatten())
    }
}

/// What is known about something, line by line: a word and what it is.
///
/// ```
/// use doma_toolkit::facts;
/// facts([("Type:", "Folder"), ("Location:", "/home/ana"), ("Contains:", "126 files, 1 folder")]);
/// ```
#[track_caller]
pub fn facts<'a>(lines: impl IntoIterator<Item = (&'a str, &'a str)>) -> View {
    let cells = lines
        .into_iter()
        .flat_map(|(what, value)| [text(what), text(value).cut_middle()]);
    View {
        control: Some(std::rc::Rc::new(Form { labels: None })),
        ..View::new().children(cells)
    }
    .gap(0.0)
    .line_gap(2.0)
}

impl View {
    /// How wide the column of labels in a [`form`] is: a width, or [`Track::Fit`] for as wide as the longest one.
    pub fn label_width(mut self, labels: Track) -> View {
        let is_form = self
            .control
            .as_ref()
            .is_some_and(|control| control.as_any().is::<Form>());
        if is_form {
            self.control = Some(std::rc::Rc::new(Form {
                labels: Some(labels),
            }));
        }
        self
    }
}

impl Control for Form {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.settings;
        let [across, down] = sizes.label_gap;
        Lay {
            flow: Some(Flow::Grid),
            columns: vec![
                self.labels.unwrap_or(Track::Is(Len::Px(sizes.label))),
                Track::Share(1.0, Len::Px(0.0)),
            ],
            align: Some(Align::Center),
            gap: Some(Len::Px(across)),
            line_gap: Some(Len::Px(down)),
            ..Lay::default()
        }
    }
}

/// A title above a part of a page, where a group box would be too much.
#[track_caller]
pub fn heading(words: impl Into<String>) -> View {
    text(words).text(Type::Strong).role(Kit::Heading)
}
