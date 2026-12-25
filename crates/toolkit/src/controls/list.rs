//! A list of rows, of which only those that show exist.

use accesskit::Role as Kit;

use crate::{
    app::ViewCx,
    control::{Control, Input, InputCx, MeasureCx, px, step},
    event::{Key, KeyPress, Mods, MouseButton, Selection, What},
    geometry::Rect,
    look::{Look, Part},
    style::{Align, Flow, Justify, Lay, Len},
    view::{Role, Scroll, View, Virtual},
};

/// Builds a list. The app keeps the selection and gets [`What::Select`] and [`What::Open`] with the list's ID.
///
/// ```
/// # use doma_toolkit::*;
/// # struct Files { names: Vec<String>, selection: Selection }
/// # impl Files {
/// fn view(&self, cx: &ViewCx) -> View {
///     List::new("files.list", self.names.len())
///         .selection(&self.selection)
///         .many()
///         .show(cx, |at| {
///             let name = &self.names[at];
///             row([icon("folder", 16.0), text(name).grow()])
///                 .id(format!("files.item.{name}"))
///                 .role(Role::Folder)
///                 .name(name)
///                 .with_menu()
///         })
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct List {
    id: String,
    name: String,
    count: usize,
    row_height: Option<f32>,
    selection: Selection,
    many: bool,
    header: Option<View>,
    grip: bool,
    part: Option<Part>,
}

impl List {
    pub fn new(id: impl Into<String>, count: usize) -> List {
        List {
            id: id.into(),
            name: String::new(),
            count,
            row_height: None,
            selection: Selection::none(),
            many: false,
            header: None,
            grip: false,
            part: None,
        }
    }

    /// What it is a list of. Read out, not shown.
    pub fn name(mut self, name: impl Into<String>) -> List {
        self.name = name.into();
        self
    }

    pub fn selection(mut self, selection: &Selection) -> List {
        self.selection = selection.clone();
        self
    }

    /// More than one row can be selected, with `Shift` and `Ctrl`.
    pub fn many(mut self) -> List {
        self.many = true;
        self
    }

    /// In logical pixels. Otherwise the height of a line in lists.
    pub fn row_height(mut self, height: f32) -> List {
        self.row_height = Some(height);
        self
    }

    /// Stays at the top while the rows scroll. See [`header`].
    pub fn header(mut self, header: View) -> List {
        self.header = Some(header);
        self
    }

    /// Leaves room below the scroll bar for the corner that resizes the window, if the list reaches into it.
    pub fn grip(mut self) -> List {
        self.grip = true;
        self
    }

    /// Another box behind each row than [`Part::Row`].
    pub fn rows_like(mut self, part: Part) -> List {
        self.part = Some(part);
        self
    }

    /// Makes the rows that show. The list fills the room it gets.
    #[track_caller]
    pub fn show(self, cx: &ViewCx, mut row: impl FnMut(usize) -> View) -> View {
        let logical = self.row_height.unwrap_or(cx.look().size.row);
        let height = cx.px(logical).max(1);
        let visible = cx.visible(&self.id);
        let from = (visible.start / height) as usize;
        let to = (visible.end.max(0) as usize).div_ceil(height as usize);
        let rows = from.min(self.count)..to.min(self.count);
        let start = rows.start as i32 * height;
        let part = self.part.unwrap_or(Part::Row);
        let control = ListRows {
            count: self.count,
            row_height: logical,
            selection: self.selection,
            many: self.many,
        };
        let mut children: Vec<View> = self.header.map(View::sticky).into_iter().collect();
        for at in rows {
            let mut view = row(at)
                .selected(control.selection.contains(at))
                .height(logical);
            if view.surface.is_none() {
                view.surface = Some(part);
            }
            if view.role == Role::None {
                view.role = Kit::ListItem.into();
            }
            if view.lay.flow == Some(Flow::Row) && view.lay.align.is_none() {
                view.lay.align = Some(Align::Center);
            }
            children.push(view);
        }
        let mut view = View::of(self.id, Kit::List, control)
            .name(self.name)
            .children(children)
            .grow();
        view.scroll = Some(Scroll {
            across: false,
            down: true,
            grip: self.grip,
            part: Some(Virtual {
                start,
                total: self.count as i32 * height,
            }),
        });
        view
    }
}

/// The names of columns, at the top of a list. Give the cells the same widths as in the rows.
#[track_caller]
pub fn header(cells: impl IntoIterator<Item = View>) -> View {
    let mut header = crate::row(cells.into_iter().map(|cell| {
        // The lines between the cells reach from top to bottom.
        cell.surface(Part::HeaderCell).align_self(Align::Stretch)
    }))
    .surface(Part::Header)
    .role(Kit::Row);
    header.control = Some(std::rc::Rc::new(HeaderRow));
    header
}

#[derive(Debug, PartialEq)]
struct HeaderRow;

impl Control for HeaderRow {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.list.header)),
            ..Lay::default()
        }
    }
}

/// What a list does with input.
#[derive(Debug, Clone, PartialEq)]
pub struct ListRows {
    pub count: usize,
    /// In logical pixels.
    pub row_height: f32,
    pub selection: Selection,
    pub many: bool,
}

/// The row to select alone when the button is let go, because the press was on one of several selected rows.
#[derive(Default)]
struct Later(Option<usize>);

impl ListRows {
    fn select(&self, row: usize, mods: Mods, cx: &mut InputCx) {
        let next = if self.many && mods.shift {
            self.selection.extended(row)
        } else if self.many && mods.ctrl {
            self.selection.toggled(row)
        } else {
            Selection::one(row)
        };
        if next != self.selection {
            cx.tell(What::Select(next));
        }
        self.reveal(row, cx);
    }

    fn reveal(&self, row: usize, cx: &mut InputCx) {
        let height = cx.px(self.row_height);
        cx.reveal(Rect::new(0, row as i32 * height, 1, height));
    }

    fn row_at(&self, at: crate::geometry::Point, cx: &InputCx) -> Option<usize> {
        let place = cx.in_content(at)?;
        let row = (place.y / cx.px(self.row_height).max(1)) as usize;
        (row < self.count).then_some(row)
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let lead = self.selection.lead.filter(|row| *row < self.count);
        if press.key == Key::Char('a') && press.mods == Mods::CTRL && self.many {
            cx.tell(What::Select(Selection::all(self.count)));
            return true;
        }
        if press.is(Key::Return) {
            // Otherwise the default button of the window gets it.
            return match lead.filter(|_| !press.repeat && !self.selection.is_empty()) {
                Some(row) => {
                    cx.tell(What::Open(row));
                    true
                }
                None => false,
            };
        }
        if press.mods.alt || press.mods.logo {
            return false;
        }
        let page = (cx.port().height / cx.px(self.row_height).max(1) - 1).max(1) as usize;
        match step(press, lead, self.count, page) {
            Some(row) => {
                self.select(row, press.mods, cx);
                true
            }
            None => false,
        }
    }
}

impl Control for ListRows {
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
            Input::Press { button, at, count } => {
                let mods = cx.mods();
                cx.state::<Later>().0 = None;
                let Some(row) = self.row_at(*at, cx) else {
                    // Beside the rows: nothing is selected any more.
                    if self.many && !self.selection.is_empty() && mods.is_none() {
                        cx.tell(What::Select(Selection::none()));
                    }
                    return true;
                };
                if *button == MouseButton::Left && *count == 2 && mods.is_none() {
                    cx.tell(What::Open(row));
                } else if *button == MouseButton::Right
                    || (*button == MouseButton::Left && mods.is_none())
                {
                    if self.selection.contains(row) {
                        if *button == MouseButton::Left && self.selection.len() > 1 {
                            cx.state::<Later>().0 = Some(row);
                        }
                    } else {
                        self.select(row, Mods::NONE, cx);
                    }
                } else if *button == MouseButton::Left {
                    self.select(row, mods, cx);
                }
                true
            }
            Input::Release { .. } => {
                if let Some(row) = cx.state::<Later>().0.take() {
                    self.select(row, Mods::NONE, cx);
                }
                true
            }
            Input::Key(press) => self.key(press, cx),
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [&'static str] {
        &["scroll-into-view"]
    }

    fn place_of(&self, item: usize, cx: &mut MeasureCx) -> Option<(i32, i32)> {
        let height = px(self.row_height, cx.scale());
        (item < self.count).then_some((item as i32 * height, height))
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_size_of_set(self.count);
        if self.many {
            node.set_multiselectable();
        }
    }
}
