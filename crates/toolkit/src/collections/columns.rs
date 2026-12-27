//! The columns of a list: their names at the top, a click that sorts, and lines between them that can be pulled.

use std::rc::Rc;

use accesskit::Role as Kit;
use serde_json::{Map, Value, json};

use crate::{
    app::ViewCx,
    control::{Control, Cursor, Input, InputCx},
    controls::signs,
    draw::DrawCx,
    event::{Key, KeyPress, Mods, MouseButton, What},
    geometry::{Point, Rect},
    look::{Look, Part},
    style::{Align, Lay, Len},
    text::TextSpec,
    view::{View, row},
};

/// How wide the strip on each side of a line between two columns is where it can be taken.
const GRIP: f32 = 4.0;
/// `Alt` and an arrow key move the line at the right of a column by this much.
const STEP: f32 = 8.0;

/// One column of a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// Tells it apart: `size`. The control at its top is `<list>.column.size`.
    pub id: String,
    pub title: String,
    /// In logical pixels. A column that grows has none of its own.
    pub width: f32,
    /// It never gets narrower than this.
    pub least: f32,
    /// Takes the room that is left.
    pub grows: bool,
    /// In a list that is too narrow, it gets narrower before another column has to go.
    pub gives: bool,
    /// Its words sit at the right, as numbers do.
    pub right: bool,
    /// A click on its name sorts by it.
    pub sorts: bool,
    /// There is no room for it at the moment.
    pub hidden: bool,
}

impl Column {
    /// A column of this width in logical pixels.
    pub fn new(id: impl Into<String>, title: impl Into<String>, width: f32) -> Column {
        Column {
            id: id.into(),
            title: title.into(),
            width,
            least: width.min(40.0),
            grows: false,
            gives: false,
            right: false,
            sorts: true,
            hidden: false,
        }
    }

    /// A column that takes the room that is left, but at least this much.
    pub fn growing(id: impl Into<String>, title: impl Into<String>, least: f32) -> Column {
        Column {
            least,
            grows: true,
            ..Column::new(id, title, least)
        }
    }

    /// A column of a fixed width that gets narrower, down to `least`, before [`Columns::fit`] leaves out another one or the
    /// list scrolls to the right.
    pub fn gives(mut self, least: f32) -> Column {
        self.gives = true;
        self.least = least;
        self
    }

    /// Its words sit at the right, as numbers do.
    pub fn right(mut self) -> Column {
        self.right = true;
        self
    }

    /// A click on its name does nothing.
    pub fn unsorted(mut self) -> Column {
        self.sorts = false;
        self
    }

    pub fn least(mut self, width: f32) -> Column {
        self.least = width;
        self
    }
}

/// The columns of a list, their widths, and which one it is sorted by.
///
/// The app keeps them. When the person sorts or pulls a line, [`What::Columns`] brings the new ones, with the ID of
/// the list. Put them into your state, and sort your rows if [`Columns::sort`] is different.
///
/// ```
/// # use doma_toolkit::*;
/// let columns = Columns::new([
///     Column::growing("name", "Name", 130.0),
///     Column::new("size", "Size", 78.0).right(),
///     Column::new("changed", "Changed", 98.0),
/// ])
/// .sorted_by("name");
/// assert_eq!(columns.sort(), Some(("name", false)));
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Columns {
    list: Vec<Column>,
    /// The number of the column, and whether it is the other way round.
    sort: Option<(usize, bool)>,
    /// As it was in the beginning, which needs not be saved.
    usual: Option<(usize, bool)>,
    /// The widths in the beginning.
    widths: Vec<f32>,
    /// How wide the list is, if that is known. Then a column can't push others out of it.
    room: Option<f32>,
    /// A right-click on the names opens a menu.
    menu: bool,
}

impl Columns {
    pub fn new(columns: impl IntoIterator<Item = Column>) -> Columns {
        let list: Vec<Column> = columns.into_iter().collect();
        Columns {
            widths: list.iter().map(|column| column.width).collect(),
            list,
            ..Columns::default()
        }
    }

    /// A right-click on the names opens a menu of their own, to choose which of them show. [`App::menu`](crate::App::menu) says
    /// what is in it, for the ID `<list>.columns`.
    pub fn with_names_menu(mut self) -> Columns {
        self.menu = true;
        self
    }

    /// The order a list has in the beginning. A sign beside the name of the column shows it.
    pub fn sorted_by(mut self, id: &str) -> Columns {
        self.sort = self.at(id).map(|at| (at, false));
        self.usual = self.sort;
        self
    }

    /// The same, but the largest or latest comes first.
    pub fn sorted_backwards_by(mut self, id: &str) -> Columns {
        self.sort = self.at(id).map(|at| (at, true));
        self.usual = self.sort;
        self
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|column| column.id == id)
    }

    /// The ID of the column the list is sorted by, and whether it goes backwards.
    pub fn sort(&self) -> Option<(&str, bool)> {
        self.sort
            .map(|(at, backwards)| (self.list[at].id.as_str(), backwards))
    }

    pub fn get(&self, id: &str) -> Option<&Column> {
        self.list.iter().find(|column| column.id == id)
    }

    /// Those that show, from the left.
    pub fn shown(&self) -> impl Iterator<Item = &Column> {
        self.list.iter().filter(|column| !column.hidden)
    }

    /// How wide all of them are together, if none takes the room that is left. Then the list scrolls to the right.
    pub(super) fn wide(&self) -> Option<f32> {
        let mut shown = self.shown();
        let grows = self.shown().any(|column| column.grows);
        (!grows && shown.next().is_some()).then(|| self.shown().map(|column| column.width).sum())
    }

    /// The columns there is room for in the list with this ID. In a narrow window they go from the right, if one of
    /// them grows. Otherwise all stay, and the list scrolls to the right. Use the result for [`List::columns`](crate::List::columns) and for the rows.
    pub fn fit(&self, cx: &ViewCx, list: &str) -> Columns {
        self.fitting(cx.visible_width(list) as f32 / cx.scale())
    }

    /// Leaves out columns from the right until the others fit into this many logical pixels. The first one stays.
    pub fn fitting(&self, width: f32) -> Columns {
        let mut columns = self.clone();
        columns.room = Some(width);
        let wide = |column: &Column| {
            if column.grows {
                column.least
            } else {
                column.width
            }
        };
        let mut short = columns.list.iter().map(wide).sum::<f32>() - width;
        for column in columns.list.iter_mut().filter(|column| column.gives) {
            let gives = short.clamp(0.0, (column.width - column.least).max(0.0));
            column.width -= gives;
            short -= gives;
        }
        if self.wide().is_some() {
            return columns;
        }
        let mut left = width;
        let mut full = false;
        for (at, column) in columns.list.iter_mut().enumerate() {
            left -= wide(column);
            full |= left < 0.0;
            column.hidden = full && at > 0;
        }
        columns
    }

    /// Puts the cells of one row side by side, as wide as the columns. Give one for each column, in their order.
    #[track_caller]
    pub fn row(&self, cx: &ViewCx, cells: impl IntoIterator<Item = View>) -> View {
        let pad = cx.look().size.list.padding;
        let mut row = row(self
            .list
            .iter()
            .zip(cells)
            .filter(|(column, _)| !column.hidden)
            .map(|(column, cell)| {
                let cell = cell.when(column.right, View::text_right);
                sized(column, cell, pad)
            }));
        row.lay.min_width = self.wide().map(Len::Px);
        row
    }

    /// Widths and order, to be saved in [`App::save`](crate::App::save).
    pub fn saved(&self) -> Value {
        let widths: Map<String, Value> = self
            .list
            .iter()
            .zip(&self.widths)
            .filter(|(column, usual)| !column.grows && column.width != **usual)
            .map(|(column, _)| (column.id.clone(), json!(column.width)))
            .collect();
        let mut saved = json!({ "widths": widths });
        if self.sort != self.usual
            && let Some((id, backwards)) = self.sort()
        {
            saved["sort"] = json!(id);
            saved["backwards"] = json!(backwards);
        }
        saved
    }

    /// Takes over what [`Columns::saved`] returned. What doesn't fit any more is left out.
    pub fn restored(mut self, saved: &Value) -> Columns {
        for column in &mut self.list {
            let width = saved["widths"][&column.id].as_f64().map(|px| px as f32);
            if let Some(width) = width.filter(|px| px.is_finite() && *px < 4000.0) {
                column.width = width.max(column.least);
            }
        }
        if let Some(at) = saved["sort"].as_str().and_then(|id| self.at(id)) {
            self.sort = Some((at, saved["backwards"].as_bool().unwrap_or(false)));
        }
        self
    }

    /// After a click on the name of a column: sorted by it, or the other way round if it was already.
    fn clicked(&self, at: usize) -> Columns {
        let mut next = self.clone();
        next.sort = Some(match self.sort {
            Some((now, backwards)) if now == at => (at, !backwards),
            _ => (at, false),
        });
        next
    }

    /// The columns on both sides of the line at the right of this one.
    fn neighbors(&self, at: usize) -> Option<(usize, usize)> {
        let right = (at + 1..self.list.len()).find(|right| !self.list[*right].hidden)?;
        Some((at, right))
    }

    /// Moves the line at the right of a column, and with it those behind it. If one of the columns takes what is left,
    /// one side gets what the other one gives instead, so the others stay where they are.
    fn pulled(&self, at: usize, by: f32) -> Columns {
        let mut next = self.clone();
        if self.wide().is_some() {
            let own = &mut next.list[at];
            own.width = (own.width + by).max(own.least);
            return next;
        }
        let Some((left, right)) = self.neighbors(at) else {
            return next;
        };
        // How far a column can give. One that grows has what the others leave.
        let room = |at: usize| {
            let column = &self.list[at];
            if column.grows {
                let others: f32 = self
                    .shown()
                    .map(|column| {
                        if column.grows {
                            column.least
                        } else {
                            column.width
                        }
                    })
                    .sum();
                self.room
                    .map_or(f32::INFINITY, |all| (all - others).max(0.0))
            } else {
                (column.width - column.least).max(0.0)
            }
        };
        let by = by.clamp(-room(left), room(right));
        if !next.list[left].grows {
            next.list[left].width += by;
        }
        if !next.list[right].grows {
            next.list[right].width -= by;
        }
        next
    }

    /// The column before a line is as wide as in the beginning, or both beside it if they share the room.
    fn reset(&self, at: usize) -> Columns {
        let mut next = self.clone();
        if self.wide().is_some() {
            next.list[at].width = self.widths[at];
        } else if let Some((left, right)) = self.neighbors(at) {
            for at in [left, right] {
                next.list[at].width = self.widths[at];
            }
        }
        next
    }

    /// The names at the top of the list with this ID.
    pub(super) fn header(&self, list: &str, look: &Look) -> View {
        let columns = Rc::new(self.clone());
        let shown: Vec<usize> = (0..self.list.len())
            .filter(|at| !self.list[*at].hidden)
            .collect();
        let pad = look.size.list.padding;
        let grows = shown.iter().any(|at| self.list[*at].grows);
        let cells = shown.iter().enumerate().map(|(place, at)| {
            let column = &self.list[*at];
            let backwards = self
                .sort
                .filter(|(sorted, _)| sorted == at)
                .map(|(_, backwards)| backwards);
            let divider = |edge: usize, left: bool| {
                let divider = Divider {
                    list: list.to_string(),
                    columns: columns.clone(),
                    edge,
                };
                let view = View::of("", crate::Role::None, divider).width(GRIP);
                // Over the lines of the cell too.
                if left {
                    view.pinned(-1.0, 0.0, Len::Auto, 0.0)
                } else {
                    view.pinned(Len::Auto, 0.0, -1.0, 0.0)
                }
            };
            let before = place
                .checked_sub(1)
                .map(|place| divider(shown[place], true));
            // The last one has a line too, unless the names end there. What is left beside it is drawn by the row.
            let after = (place + 1 < shown.len() || !grows).then(|| divider(*at, false));
            let cell = View::of(
                format!("{list}.column.{}", column.id),
                Kit::ColumnHeader,
                HeaderCell {
                    list: list.to_string(),
                    columns: columns.clone(),
                    at: *at,
                    backwards,
                },
            )
            .name(column.title.as_str())
            .children(before)
            .children(after)
            .surface(Part::HeaderCell)
            .align_self(Align::Stretch);
            let cell = match backwards {
                Some(true) => cell.value("descending"),
                Some(false) => cell.value("ascending"),
                None => cell,
            };
            sized(column, cell, pad)
        });
        let mut header = row(cells).surface(Part::Header).role(Kit::Row);
        header.id = format!("{list}.columns");
        header.name = "Columns".into();
        header.has_menu = self.menu;
        header.lay.min_width = self.wide().map(Len::Px);
        // The strips where lines are taken reach beyond their cells. That is no reason to scroll.
        header.lay.clip = true;
        header.control = Some(Rc::new(HeaderRow {
            list: list.to_string(),
            columns,
        }));
        header
    }
}

/// A cell as wide as its column. Padding of its own wins.
fn sized(column: &Column, cell: View, pad: f32) -> View {
    let cell = if cell.lay.padding.iter().all(Option::is_none) {
        cell.paddings(0.0, pad, 0.0, pad)
    } else {
        cell
    };
    if column.grows {
        cell.min_width(column.least).grow()
    } else {
        // What is longer than the column doesn't make the list wider.
        let named = cell.has_name();
        cell.width(column.width).rigid().when(!named, View::clip)
    }
}

/// All names together. They are one stop for `Tab`: left and right go from one to the next, `Return` and `Space` sort,
/// `Alt` with left and right moves the line beside it.
#[derive(Debug, Clone, PartialEq)]
struct HeaderRow {
    list: String,
    columns: Rc<Columns>,
}

/// The column the keyboard is at, counted among those that show.
#[derive(Default)]
struct Hot(usize);

impl HeaderRow {
    fn shown(&self) -> Vec<usize> {
        let list = &self.columns.list;
        (0..list.len()).filter(|at| !list[*at].hidden).collect()
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let shown = self.shown();
        let last = shown.len().saturating_sub(1);
        let hot = cx.state::<Hot>().0.min(last);
        let Some(at) = shown.get(hot).copied() else {
            return false;
        };
        let by = match press.key {
            Key::Left => -1,
            Key::Right => 1,
            _ if press.uses() && self.columns.list[at].sorts => {
                if !press.repeat {
                    let next = self.columns.clicked(at);
                    cx.tell_for(self.list.as_str(), What::Columns(next));
                }
                return true;
            }
            _ => return false,
        };
        if press.mods == Mods::ALT {
            let next = self.columns.pulled(at, STEP * by as f32);
            cx.tell_for(self.list.as_str(), What::Columns(next));
            return true;
        }
        if press.mods.is_none() {
            cx.state::<Hot>().0 = hot.saturating_add_signed(by).min(last);
            return true;
        }
        false
    }
}

impl Control for HeaderRow {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.list.header)),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Key(press) if cx.is_focused() => self.key(press, cx),
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_by_click(&self) -> bool {
        // Whoever sorts with the pointer goes on in the list with the keyboard.
        false
    }

    fn interactive(&self) -> bool {
        false
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (mut end, whole) = (cx.inner().right(), cx.rect());
        if self.columns.wide().is_some() {
            let widths = self.columns.shown().map(|column| cx.px(column.width));
            end = whole.x + widths.sum::<i32>();
        }
        super::list::draw_rest(end, cx);
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if !cx.mood().shows_focus {
            return;
        }
        let shown = self.shown();
        let hot = cx.state::<Hot>().0.min(shown.len().saturating_sub(1));
        let (whole, list) = (cx.rect(), &self.columns.list);
        let width = |at: &usize| cx.px(list[*at].width);
        let fixed: i32 = shown.iter().filter(|at| !list[**at].grows).map(width).sum();
        let growing = shown.iter().filter(|at| list[**at].grows).count() as i32;
        let share = (whole.width - fixed) / growing.max(1);
        let width = |at: &usize| if list[*at].grows { share } else { width(at) };
        let left: i32 = shown[..hot].iter().map(width).sum();
        let place = Rect::new(
            whole.x + left,
            whole.y,
            shown.get(hot).map_or(0, width),
            whole.height,
        );
        cx.focus_ring(Part::Focus, place.inset(cx.px(1.0)));
    }
}

/// The name of one column.
#[derive(Debug, Clone, PartialEq)]
struct HeaderCell {
    list: String,
    columns: Rc<Columns>,
    at: usize,
    /// Whether the list is sorted by this column, and the other way round.
    backwards: Option<bool>,
}

impl HeaderCell {
    fn sorts(&self) -> bool {
        self.columns.list[self.at].sorts
    }
}

impl Control for HeaderCell {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(crate::style::Flow::Row),
            align: Some(Align::Center),
            clip: true,
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => self.sorts(),
            Input::Release { inside, .. } => {
                if *inside {
                    let next = self.columns.clicked(self.at);
                    cx.tell_for(self.list.as_str(), What::Columns(next));
                }
                true
            }
            _ => false,
        }
    }

    fn interactive(&self) -> bool {
        self.sorts()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let pad = cx.px(cx.look.size.list.padding);
        // What is held down goes one pixel further.
        let down = if cx.mood().pressed { cx.px(1.0) } else { 0 };
        let rect = cx.rect().translate(down, down);
        let place = rect.inset_by(pad, 0, pad, 0);
        let name = TextSpec::new(self.columns.list[self.at].title.as_str(), cx.text_style());
        let words = cx.lay_out_as(&name.within(place.width));
        let size = words.size();
        // The sign stands behind the name, also where that is at the right.
        let sign = self.backwards.map_or(0, |_| cx.px(8.0 + 8.0));
        let x = if self.columns.list[self.at].right {
            (place.right() - size.width - sign).max(place.x)
        } else {
            place.x
        };
        cx.text(&words, Point::new(x, cx.middle(rect, &words)));
        if let Some(backwards) = self.backwards {
            let sign = if backwards {
                signs::SORT_DOWN
            } else {
                signs::SORT_UP
            };
            let x = x + size.width + cx.px(8.0);
            let ink = cx.ink();
            cx.pixels(sign, Point::new(x, rect.y + cx.px(6.0)), ink);
        }
    }
}

/// The line between two columns.
#[derive(Debug, Clone, PartialEq)]
struct Divider {
    list: String,
    columns: Rc<Columns>,
    /// The column at its left.
    edge: usize,
}

/// Where the pointer took the line, in pixels of the window, and how the columns were then.
#[derive(Default)]
struct Pull(Option<(i32, Columns)>);

impl Control for Divider {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let left = cx.rect().x;
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                count,
            } => {
                cx.state::<Pull>().0 = Some((left + at.x, (*self.columns).clone()));
                if *count == 2 {
                    let next = self.columns.reset(self.edge);
                    cx.tell_for(self.list.as_str(), What::Columns(next));
                }
                true
            }
            Input::Move { at } => {
                let scale = cx.scale();
                let Some((from, columns)) = &cx.state::<Pull>().0 else {
                    return false;
                };
                let by = (left + at.x - from) as f32 / scale;
                let next = columns.pulled(self.edge, by.round());
                if next != *self.columns && by.abs() >= 1.0 {
                    cx.tell_for(self.list.as_str(), What::Columns(next));
                }
                true
            }
            Input::Release { .. } => {
                cx.state::<Pull>().0 = None;
                true
            }
            Input::Lost => {
                if let Some((_, before)) = cx.state::<Pull>().0.take() {
                    cx.tell_for(self.list.as_str(), What::Columns(before));
                }
                true
            }
            _ => false,
        }
    }

    fn cursor(&self) -> Cursor {
        Cursor::ResizeColumn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Columns {
        Columns::new([
            Column::growing("name", "Name", 130.0),
            Column::new("kept", "After restart", 140.0),
            Column::new("size", "Size", 78.0).right(),
            Column::new("changed", "Changed", 98.0),
        ])
        .sorted_by("name")
    }

    fn widths(columns: &Columns) -> Vec<f32> {
        columns.shown().map(|column| column.width).collect()
    }

    #[test]
    fn a_second_click_turns_the_order_round() {
        let once = columns().clicked(2);
        assert_eq!(once.sort(), Some(("size", false)));
        assert_eq!(once.clicked(2).sort(), Some(("size", true)));
        assert_eq!(once.clicked(2).clicked(0).sort(), Some(("name", false)));
    }

    #[test]
    fn a_line_takes_from_one_side_what_it_gives_the_other() {
        let next = columns().pulled(1, 20.0);
        assert_eq!(widths(&next), [130.0, 160.0, 58.0, 98.0]);
        // Never narrower than the least, and the other side gets no more than that.
        assert_eq!(
            widths(&columns().pulled(1, 900.0)),
            [130.0, 178.0, 40.0, 98.0]
        );
        assert_eq!(
            widths(&columns().pulled(1, -900.0)),
            [130.0, 40.0, 178.0, 98.0]
        );
        // Beside the one that grows, only the other one has a width.
        assert_eq!(
            widths(&columns().pulled(0, 30.0)),
            [130.0, 110.0, 78.0, 98.0]
        );
        let fitting = columns().fitting(500.0);
        assert_eq!(
            widths(&fitting.pulled(0, -90.0)),
            [130.0, 194.0, 78.0, 98.0]
        );
        // There is no line at the right of the last one.
        assert_eq!(columns().pulled(3, 30.0), columns());
        assert_eq!(next.reset(1), columns());
    }

    #[test]
    fn in_a_narrow_window_columns_go_from_the_right() {
        let ids = |width: f32| -> Vec<String> {
            let fitting = columns().fitting(width);
            fitting.shown().map(|column| column.id.clone()).collect()
        };
        assert_eq!(ids(446.0).len(), 4);
        assert_eq!(ids(445.0), ["name", "kept", "size"]);
        assert_eq!(ids(200.0), ["name"]);
        assert_eq!(ids(0.0), ["name"]);
    }

    #[test]
    fn what_was_saved_comes_back() {
        let changed = columns().pulled(2, 10.0).clicked(3).clicked(3);
        assert_eq!(columns().restored(&changed.saved()), changed);
        assert_eq!(columns().saved(), json!({ "widths": {} }));
    }

    #[test]
    fn nonsense_that_was_saved_is_left_out() {
        for saved in [
            json!(null),
            json!([1]),
            json!({"widths": 3, "sort": 7}),
            json!({"widths": {"size": "wide", "gone": 4}, "sort": "gone"}),
        ] {
            assert_eq!(columns().restored(&saved), columns());
        }
        let narrow = columns().restored(&json!({"widths": {"size": -50}}));
        assert_eq!(narrow.get("size").unwrap().width, 40.0);
    }
}
