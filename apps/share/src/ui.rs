//! The pieces that the windows of Share and About Doma have in common, drawn as in the design.

use crate::ask::Load;
use crate::chooser::{self, Chooser, What as Choosing};
use crate::words::{place, size};
use doma_toolkit::*;
use std::rc::Rc;

/// Buttons in the lower right corner, with something before them that takes the room that is left.
#[track_caller]
pub fn foot(look: &Look, before: View, last: impl IntoIterator<Item = View>) -> View {
    row([before.grow(), buttons(last)]).gap(look.size.button.between)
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
        button(choose::UP, "Up").disabled(!chooser.can_go_up()),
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
                text_field(choose::NAME, chooser.name.as_str())
                    .name("Name")
                    .first_focus()
                    .grow(),
            ])
            .gap(8.0),
        );
    }
    let hint = match chooser.trouble() {
        Some(trouble) if !chooser.name.is_empty() => {
            label("choose.trouble", trouble).ink(Paint::No)
        }
        _ => check_box(choose::HIDDEN, "Hidden files", chooser.hidden),
    };
    parts.push(row([
        hint.grow(),
        buttons([
            button(choose::CANCEL, "Cancel").on_escape(),
            button(choose::CONFIRM, chooser.verb.as_str())
                .on_return()
                .enabled(chooser.can_confirm()),
        ]),
    ]));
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
        (choose::HIDDEN, What::Change(Value::Bool(on))) => chooser::Act::Hidden(*on),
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
    let words = paragraph(words).soft().text_center();
    column([spacer().share(2.0), words, spacer().share(3.0)])
        .align(Align::Center)
        .padding(16.0)
        .grow()
}
