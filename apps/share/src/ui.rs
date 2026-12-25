//! The pieces that the windows of Share and About Doma have in common, drawn as in the design.

use crate::ask::Load;
use crate::chooser::{self, Chooser, What as Choosing};
use crate::words::{place, size};
use doma_toolkit::*;
use std::rc::Rc;

/// A radio button or a check box with its words. Tells the app [`What::Activate`].
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    round: bool,
}

/// One of several choices.
#[track_caller]
pub fn radio(id: impl Into<String>, words: &str, on: bool) -> View {
    View::of(id, Kit::RadioButton, Mark { round: true })
        .name(words)
        .checked(on)
}

/// Something that is on or off by itself.
#[track_caller]
pub fn check(id: impl Into<String>, words: &str, on: bool) -> View {
    View::of(id, Kit::CheckBox, Mark { round: false })
        .name(words)
        .checked(on)
}

impl Control for Mark {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            min_height: Some(Len::Px(look.size.check.row)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let words = cx.text(&TextSpec::new(view.name.as_str(), cx.text_style()));
        let mark = cx.px(cx.look.size.check.size) + cx.px(cx.look.size.check.gap);
        Size::new(mark + words.size().width, words.size().height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let sizes = cx.look.size.check.clone();
        let side = cx.px(sizes.size);
        let (part, on) = match self.round {
            true => (Part::Radio, cx.view().checked == Some(true)),
            false => (Part::Check, cx.view().checked == Some(true)),
        };
        let top = place.y + (place.height - side).div_euclid(2);
        let around = Rect::new(place.x, top, side, side);
        cx.surface(part, around);
        if on {
            let mark = cx.color(if cx.view().disabled {
                Paint::InkOff
            } else {
                Paint::Mark
            });
            if self.round {
                let dot = around.centered(Size::new(cx.px(sizes.dot), cx.px(sizes.dot)));
                cx.fill(dot, mark);
            } else {
                cx.sign("cross", mark, around);
            }
        }
        let left = side + cx.px(sizes.gap);
        let spec = TextSpec::new(cx.view().name.as_str(), cx.text_style())
            .within((place.width - left).max(0));
        let words = cx.lay_out_as(&spec);
        let y = place.y + (place.height - words.size().height).div_euclid(2);
        cx.text(&words, Point::new(place.x + left, y));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// A box around controls that belong together, with its title on the border.
#[track_caller]
pub fn group(title: &str, look: &Look, content: impl IntoIterator<Item = View>) -> View {
    let sizes = &look.size.group;
    let inside = column(content)
        .surface(Part::Group)
        .text(Type::Body)
        .paddings(sizes.top, sizes.side, sizes.bottom, sizes.side)
        .margins(sizes.above, 0.0, 0.0, 0.0);
    let title = View::of("", Kit::Label, OnBorder)
        .name(title)
        .strong()
        .at(sizes.title_left, 0.0);
    stack([inside, title]).rigid()
}

/// Words that hide the line they stand on.
#[derive(Debug, PartialEq)]
struct OnBorder;

impl Control for OnBorder {
    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let words = cx.text(&TextSpec::new(view.name.as_str(), cx.text_style()));
        let side = cx.px(cx.look.size.group.title_padding);
        Size::new(words.size().width + 2 * side, words.size().height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let face = cx.color(Paint::Face);
        cx.fill(place, face);
        let words = cx.lay_out(&cx.view().name.clone());
        let side = cx.px(cx.look.size.group.title_padding);
        cx.text(&words, Point::new(place.x + side, place.y));
    }
}

/// How far something is, from 0 to 100.
#[track_caller]
pub fn progress(id: impl Into<String>, percent: u8, look: &Look) -> View {
    let percent = percent.min(100);
    let bar = View::new()
        .surface(Part::ProgressBar)
        .width(Len::Part(percent as f32 / 100.0))
        .height(Len::Part(1.0));
    let bar = if percent == 0 { View::new() } else { bar };
    row([bar])
        .align(Align::Stretch)
        .id(id)
        .role(Kit::ProgressIndicator)
        .value(percent.to_string())
        .surface(Part::Progress)
        .height(look.size.progress.height)
        .clip()
}

/// A question as in the design: an icon on a strip, words, and buttons in the lower right.
#[track_caller]
pub fn strip(icon_name: &str, look: &Look, body: impl IntoIterator<Item = View>) -> View {
    let sizes = &look.size.alert;
    let side = View::new()
        .surface(Part::AlertStrip)
        .width(sizes.strip)
        .rigid();
    let [top, right, bottom, left] = sizes.body;
    let body = column(body).paddings(top, right, bottom, left).grow();
    let words = row([side, body]).align(Align::Stretch);
    let icon = icon(icon_name, look.size.icon).at(sizes.icon_left, sizes.icon_top);
    stack([words, icon])
}

/// Buttons in the lower right corner, with something before them that takes the room that is left.
#[track_caller]
pub fn foot(look: &Look, before: View, buttons: impl IntoIterator<Item = View>) -> View {
    row(std::iter::once(before.grow()).chain(buttons)).gap(look.size.button.between)
}

/// A few words at the bottom, in the color of what they say.
#[track_caller]
pub fn trouble(id: &str, text: &str) -> View {
    label(id, text).ink(Paint::No).wrapped()
}

/// A list whose rows have different heights. Only the rows that show are made.
pub struct TallList<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// In logical pixels.
    pub heights: Vec<f32>,
    /// The row the keyboard is at.
    pub at: Option<usize>,
}

impl TallList<'_> {
    #[track_caller]
    pub fn show(self, cx: &ViewCx, mut row: impl FnMut(usize) -> View) -> View {
        let mut tops = Vec::with_capacity(self.heights.len() + 1);
        let mut top = 0;
        for height in &self.heights {
            tops.push(top);
            top += cx.px(*height).max(1);
        }
        tops.push(top);
        let visible = cx.visible(self.id);
        // Rows from the first that ends below the top to the last that begins above the bottom.
        let first = tops[1..].partition_point(|end| *end <= visible.start);
        let last = tops.partition_point(|start| *start < visible.end);
        let shown = first..last.min(self.heights.len()).max(first);
        let start = tops.get(shown.start).copied().unwrap_or(0);
        let children: Vec<View> = shown
            .map(|n| {
                let mut view = row(n)
                    .selected(self.at == Some(n))
                    .height(self.heights[n])
                    .rigid();
                if view.surface.is_none() {
                    view.surface = Some(Part::Row);
                }
                if view.role == Role::None {
                    view.role = Kit::ListItem.into();
                }
                view
            })
            .collect();
        let rows = TallRows {
            tops: tops.into(),
            at: self.at,
        };
        let mut view = View::of(self.id, Kit::List, rows)
            .name(self.name)
            .children(children)
            .grow();
        view.scroll = Some(Scroll {
            down: true,
            part: Some(Virtual { start, total: top }),
            ..Scroll::default()
        });
        view
    }
}

#[derive(Debug, Clone, PartialEq)]
struct TallRows {
    /// Where each row begins in physical pixels, and where the last one ends.
    tops: Rc<[i32]>,
    at: Option<usize>,
}

impl TallRows {
    fn count(&self) -> usize {
        self.tops.len() - 1
    }

    fn place(&self, row: usize) -> Rect {
        Rect::new(0, self.tops[row], 1, self.tops[row + 1] - self.tops[row])
    }

    fn go(&self, row: usize, cx: &mut InputCx) {
        if self.at != Some(row) {
            cx.tell(What::Select(Selection::one(row)));
        }
        cx.reveal(self.place(row));
    }

    fn row_at(&self, at: Point, cx: &InputCx) -> Option<usize> {
        let y = cx.in_content(at)?.y;
        let row = self.tops[1..].partition_point(|end| *end <= y);
        (row < self.count()).then_some(row)
    }
}

impl Control for TallRows {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            justify: Some(Justify::Start),
            min_width: Some(Len::Px(0.0)),
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                count,
            } => {
                match self.row_at(*at, cx) {
                    Some(row) if *count == 2 => cx.tell(What::Open(row)),
                    Some(row) => self.go(row, cx),
                    None => {}
                }
                true
            }
            Input::Key(press) if press.uses() && self.at.is_some() => {
                if let Some(row) = self.at.filter(|_| !press.repeat) {
                    cx.tell(What::Open(row));
                }
                true
            }
            Input::Key(press) if !press.mods.is_command() => {
                // Rows differ, so a page is as many as fit from here with the usual height.
                let page = cx.port().height / cx.px(cx.look().size.row).max(1);
                match step(press, self.at, self.count(), page.max(2) as usize - 1) {
                    Some(row) => {
                        self.go(row, cx);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        // The row at the keyboard is selected.
        self.at.is_none()
    }

    fn place_of(&self, item: usize, _: &mut MeasureCx) -> Option<(i32, i32)> {
        (item < self.count()).then(|| {
            let place = self.place(item);
            (place.y, place.height)
        })
    }

    fn actions(&self) -> &'static [&'static str] {
        &["scroll-into-view"]
    }
}

/// The control IDs of the dialog that chooses files.
pub mod choose {
    pub const LIST: &str = "choose.list";
    pub const UP: &str = "choose.up";
    pub const NAME: &str = "choose.name";
    pub const HIDDEN: &str = "choose.hidden";
    pub const CANCEL: &str = "choose.cancel";
    pub const CONFIRM: &str = "choose.confirm";
}

/// The window of a [`Chooser`], in logical pixels.
pub const CHOOSER: (f32, f32) = (430.0, 340.0);

pub fn chooser_view(chooser: &Chooser, cx: &ViewCx) -> View {
    let look = cx.look();
    let entries = chooser.entries();
    let folder = match chooser.folder.as_str() {
        "" => "Everything on this computer",
        folder => place(folder),
    };
    let top = row([
        icon_button(choose::UP, "", "Up").disabled(!chooser.can_go_up()),
        icon("folder-open", look.size.icon_small),
        label("choose.folder", folder).strong().cut_middle().grow(),
    ])
    .gap(7.0);
    let list = match &entries {
        Load::Ready(entries) if entries.is_empty() => empty("Nothing in here"),
        Load::Ready(entries) => {
            let chosen: Selection = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| chooser.chosen.contains(&e.name))
                .map(|(at, _)| at)
                .collect();
            let many = matches!(chooser.what, Choosing::There { many: true, .. });
            let list = List::new(choose::LIST, entries.len())
                .name(folder)
                .selection(&chosen);
            let list = if many { list.many() } else { list };
            list.show(cx, |at| {
                let entry = entries[at];
                let icon_name = match entry.folder {
                    true => "folder",
                    false => crate::view::file_icon(&entry.name),
                };
                row([
                    icon(icon_name, look.size.icon_small),
                    text(crate::words::plain(&entry.name)).cut_middle().grow(),
                    text(if entry.folder {
                        String::new()
                    } else {
                        size(entry.size)
                    })
                    .soft(),
                ])
                .gap(look.size.list.gap)
                .paddings(
                    0.0,
                    look.size.list.item_padding,
                    0.0,
                    look.size.list.item_padding,
                )
                .id(format!("choose.item.{}", entry.name))
                .role(if entry.folder {
                    Role::Folder
                } else {
                    Role::File
                })
                .name(entry.name.as_str())
            })
        }
        // It takes a moment on a slow drive.
        Load::Loading => empty("Looking"),
        Load::Failed(failure) => empty(&failure.text),
    };
    let mut parts = vec![top, list.surface(Part::Sunk).margins(1.0, 1.0, 1.0, 1.0)];
    if chooser.what == Choosing::New {
        parts.push(
            row([
                text("Name"),
                field(choose::NAME, &chooser.name, "").first_focus().grow(),
            ])
            .gap(8.0),
        );
    }
    let hint = match chooser.trouble() {
        Some(trouble) if !chooser.name.is_empty() => {
            label("choose.trouble", trouble).ink(Paint::No)
        }
        _ => check(choose::HIDDEN, "Hidden files", chooser.hidden),
    };
    parts.push(
        row([
            hint,
            spacer(),
            button(choose::CANCEL, "Cancel").on_escape(),
            button(choose::CONFIRM, chooser.verb.as_str())
                .on_return()
                .enabled(chooser.can_confirm()),
        ])
        .gap(look.size.button.between),
    );
    column(parts).gap(10.0).padding(12.0)
}

/// What a person did in the dialog that chooses files.
pub fn chooser_event(chooser: &Chooser, id: &str, what: &What) -> Option<chooser::Act> {
    let name_of = |row: usize| {
        let entries = chooser.entries();
        Some(entries.ready()?.get(row)?.name.clone())
    };
    Some(match (id, what) {
        (choose::UP, What::Activate) => chooser::Act::Up,
        (choose::CANCEL, What::Activate) | ("", What::Close) => chooser::Act::Cancel,
        (choose::CONFIRM, What::Activate) => chooser::Act::Confirm,
        (choose::HIDDEN, What::Activate) => chooser::Act::Hidden(!chooser.hidden),
        (choose::NAME, What::Change(Value::Text(text))) => chooser::Act::Name(text.clone()),
        (choose::LIST, What::Open(row)) => chooser::Act::Open(name_of(*row)?),
        (choose::LIST, What::Select(selection)) => {
            chooser::Act::Choose(selection.rows().filter_map(name_of).collect())
        }
        _ => return None,
    })
}

/// Words in the middle of a list that has nothing to show.
#[track_caller]
pub fn empty(words: &str) -> View {
    column([label("", words).soft().wrapped().text_center()])
        .justify(Justify::Center)
        .padding(16.0)
        .grow()
}

/// Until the toolkit has text fields.
#[track_caller]
pub fn field(id: &str, value: &str, hint: &str) -> View {
    row([text(if value.is_empty() { hint } else { value })])
        .id(id)
        .role(Kit::TextInput)
        .surface(Part::Field)
        .height(22.0)
        .paddings(0.0, 6.0, 0.0, 6.0)
}

#[track_caller]
pub fn password(id: &str, value: &str) -> View {
    field(id, &"•".repeat(value.chars().count()), "")
}
