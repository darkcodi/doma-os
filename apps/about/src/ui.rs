//! The pieces that the windows of System Properties have in common.

use crate::ask::Load;
use crate::chooser::{self, Chooser, What as Choosing};
use crate::words::{place, size};
use doma_toolkit::*;
use std::rc::Rc;

/// A few words at the bottom, in the color of what they say.
#[track_caller]
pub fn trouble(id: &str, text: &str) -> View {
    label(id, text).ink(Paint::No).wrapped()
}

/// A row that needs a look: a sign, what it is about, line by line, and sometimes a button that does something about it.
#[track_caller]
pub fn remark(
    sign: &str,
    lines: impl IntoIterator<Item = View>,
    help: impl Into<Option<View>>,
) -> View {
    let sign = icon(sign, 16.0)
        .align_self(Align::Start)
        .margins(3.0, 0.0, 0.0, 0.0);
    row([sign.rigid(), column(lines).grow()])
        .children(help.into())
        .align(Align::Center)
        .gap(5.0)
        .paddings(0.0, 5.0, 0.0, 2.0)
}

/// How high a [`remark`] with so many lines is. It has room for a button.
pub fn remark_height(lines: usize) -> f32 {
    6.0 + 16.0 * lines.max(2) as f32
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
                let selected = self.at == Some(n);
                let mut view = row(n).selected(selected).height(self.heights[n]).rigid();
                let named = view.has_name();
                if named {
                    // The name shows the selection, not the row.
                    view.select_names(selected);
                }
                if view.surface.is_none() {
                    view.surface = Some(if named { Part::Item } else { Part::Row });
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

/// The window of a [`Chooser`]. Without a parent it is a window of its own.
pub fn chooser_window(key: &str, chooser: &Chooser, parent: Option<&str>) -> WindowSpec {
    let (width, height) = (430.0, 300.0);
    let title = chooser.title.as_str();
    let mut spec = match parent {
        Some(parent) => WindowSpec::dialog(key, title, parent, width),
        None => WindowSpec::new(key, title, width, height),
    };
    spec.size = Extent::Fixed(width, height);
    spec.resizable = true;
    spec.min_size(330.0, 220.0)
}

pub fn chooser_view(chooser: &Chooser, cx: &ViewCx) -> View {
    let entries = chooser.entries();
    let is_new = chooser.what == Choosing::New;
    let folder = match chooser.folder.as_str() {
        "" => "Everything on this computer",
        folder => place(folder),
    };
    // As high as the field, so that the words of both stand on one line.
    let high = cx.look().size.field.height;
    let words = |words: &str| text(words).size(LABELS, high).rigid();
    let top = row([
        words(if is_new { "Save in:" } else { "Look in:" }),
        field_box(
            Some("folder-open".into()),
            label("choose.folder", folder).cut_middle().grow(),
            None,
        )
        .grow(),
        tool(choose::UP, "up")
            .tip("Up")
            .disabled(!chooser.can_go_up()),
    ])
    .gap(6.0);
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
                    false => file_icon(&entry.name),
                };
                let detail = match entry.folder {
                    true => String::new(),
                    false => size(entry.size),
                };
                row([
                    named(icon_name, crate::words::plain(&entry.name), false).grow(),
                    text(detail).rigid(),
                ])
                .gap(8.0)
                .paddings(0.0, 5.0, 0.0, 2.0)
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
    let confirm = button(choose::CONFIRM, chooser.verb.as_str())
        .on_return()
        .enabled(chooser.can_confirm());
    let cancel = button(choose::CANCEL, "Cancel").on_escape();
    let hint = match chooser.trouble() {
        Some(trouble) if !chooser.name.is_empty() => {
            label("choose.trouble", trouble).ink(Paint::No)
        }
        _ => check_box(choose::HIDDEN, "Hidden files", chooser.hidden),
    };
    let mut parts = vec![top, list.surface(Part::Sunk)];
    if is_new {
        let name = text_field(choose::NAME, chooser.name.as_str())
            .name("Name")
            .first_focus()
            .grow();
        parts.push(row([words("Name:"), name, confirm]).gap(6.0));
        parts.push(
            row([hint.margins(0.0, 0.0, 0.0, LABELS + 6.0).grow(), cancel])
                .gap(6.0)
                .margins(-2.0, 0.0, 0.0, 0.0),
        );
    } else {
        parts.push(row([hint.grow(), confirm, cancel]).gap(6.0));
    }
    column(parts).gap(8.0).padding(10.0)
}

/// How wide the words before the fields are.
const LABELS: f32 = 50.0;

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
    let words = paragraph(words).text_center();
    column([spacer().share(2.0), words, spacer().share(3.0)])
        .align(Align::Center)
        .padding(16.0)
        .grow()
}
/// The icon of an app, by its name in nixpkgs. The look has some of the well-known ones.
pub fn app_icon(name: &str) -> &str {
    const DRAWN: [&str; 21] = [
        "firefox",
        "blender",
        "gimp",
        "inkscape",
        "libreoffice",
        "thunderbird",
        "vlc",
        "audacity",
        "obs",
        "signal",
        "steam",
        "chromium",
        "krita",
        "kdenlive",
        "vscodium",
        "godot",
        "freecad",
        "keepassxc",
        "telegram",
        "mpv",
        "calibre",
    ];
    // `obs-studio` and `signal-desktop` are two of them, too, and so is `kdePackages.kdenlive`.
    let name = name.rsplit('.').next().unwrap_or(name);
    let short = name.split(['-', '_']).next().unwrap_or(name);
    DRAWN
        .iter()
        .find(|n| **n == short)
        .copied()
        .unwrap_or("app")
}

/// The icon for a file, by its name.
fn file_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    match name.rsplit_once('.').map_or("", |(_, ending)| ending) {
        "txt" | "md" | "log" | "rs" | "json" => "text",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => "image",
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" => "archive",
        "pdf" => "pdf",
        "toml" => "toml",
        _ => "file",
    }
}
