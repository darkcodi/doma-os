//! A list of rows, of which only those that show exist.

use std::rc::Rc;

use accesskit::Role as Kit;

use super::{
    columns::Columns,
    items::{Drops, Items},
    places::{Around, Places, Shape},
    tree::Branches,
};
use crate::{
    app::ViewCx,
    control::Control,
    draw::DrawCx,
    event::Selection,
    geometry::{Point, Rect},
    look::{Look, Part, State, Type},
    style::{Align, Flow, Lay, Len},
    view::{Role, Scroll, View, Virtual, column, row},
};

/// Builds a list. The app keeps the selection and gets [`What::Select`](crate::What::Select) and
/// [`What::Open`](crate::What::Open) with the list's ID.
///
/// ```
/// # use doma_toolkit::*;
/// # struct Files { names: Vec<String>, selection: Selection }
/// # impl Files {
/// fn view(&self, cx: &ViewCx) -> View {
///     List::new("explorer.list", self.names.len())
///         .selection(&self.selection)
///         .many()
///         .show(cx, |at| {
///             let name = &self.names[at];
///             named("folder", name.as_str(), false)
///                 .id(format!("explorer.item.{name}"))
///                 .role(Role::Folder)
///                 .name(name)
///                 .with_menu()
///         })
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct List {
    pub(super) base: Base,
    row_height: Option<f32>,
    header: Option<View>,
    columns: Option<Columns>,
    part: Option<Part>,
    branches: Option<Branches>,
}

/// What a list and an icon view have in common.
#[derive(Debug, Default)]
pub(super) struct Base {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub selection: Selection,
    pub many: bool,
    pub typing: bool,
    pub wide_menu: bool,
    pub carries: bool,
    pub tells_use: bool,
    pub files: bool,
    pub drops: Vec<String>,
    pub groups: Vec<Group>,
    /// Room above the first row and at the left of all, in logical pixels.
    pub above: f32,
    pub beside: f32,
    /// Rows are at least this wide, whatever shows of them. 0 is as wide as what is in them.
    pub wide: Option<f32>,
    /// Items can be put anywhere, and these were: where they are in their group, in logical pixels.
    pub free: Option<Vec<(usize, (f32, f32))>>,
}

/// The methods that [`List`] and [`Icons`](crate::Icons) share.
macro_rules! shared {
    ($name:ident) => {
        impl $name {
            /// What it is a list of. Read out, not shown.
            pub fn name(mut self, name: impl Into<String>) -> $name {
                self.base.name = name.into();
                self
            }

            pub fn selection(mut self, selection: &Selection) -> $name {
                self.base.selection = selection.clone();
                self
            }

            /// More than one can be selected: with `Shift` and `Ctrl`, and with a frame pulled around them.
            pub fn many(mut self) -> $name {
                self.base.many = true;
                self
            }

            /// Letters typed while it has the keyboard lead to a name that begins like that. The app is told
            /// [`What::Typed`](crate::What::Typed) and finds the item with [`Typed::pick`](crate::Typed::pick).
            pub fn typing(mut self) -> $name {
                self.base.typing = true;
                self
            }

            /// Selected items can be dragged somewhere else. The app is told
            /// [`What::PickUp`](crate::What::PickUp) and answers with [`Cx::carry`](crate::Cx::carry).
            pub fn carries(mut self) -> $name {
                self.base.carries = true;
                self
            }

            /// For a list that sorts itself anew: the app is told when somebody may be about to use it, and nothing in it
            /// should move. That is [`What::Hover`](crate::What::Hover) when the pointer comes and goes, and
            /// [`What::Leave`](crate::What::Leave) when the keyboard goes to another control or window.
            pub fn tells_use(mut self) -> $name {
                self.base.tells_use = true;
                self
            }

            /// Its items are files and folders. If the owner has chosen that in Mouse Properties, one click opens one of them,
            /// and pointing at it selects it. Everything else that is opened needs a double-click.
            pub fn files(mut self) -> $name {
                self.base.files = true;
                self
            }

            /// What is dragged can be dropped here, if it has one of these forms, the best first. Then the app is told
            /// [`What::Drop`](crate::What::Drop). An item that something can be dropped into, such as a folder, says so
            /// with [`View::takes_drops`].
            pub fn accepts(mut self, kinds: &[&str]) -> $name {
                self.base.drops = kinds.iter().map(|kind| kind.to_string()).collect();
                self
            }

            /// Several groups below each other, with headings and grounds of their own. Together they have as many
            /// items as it was made with, and items are still counted from the first one of all.
            pub fn groups(mut self, groups: impl IntoIterator<Item = Group>) -> $name {
                self.base.groups = groups.into_iter().collect();
                debug_assert_eq!(
                    self.base
                        .groups
                        .iter()
                        .map(|group| group.count)
                        .sum::<usize>(),
                    self.base.count,
                    "the groups of \"{}\" have more or fewer items than it has",
                    self.base.id
                );
                self
            }
        }
    };
}
pub(super) use shared;

impl List {
    pub fn new(id: impl Into<String>, count: usize) -> List {
        List {
            base: Base {
                id: id.into(),
                count,
                ..Base::default()
            },
            row_height: None,
            header: None,
            columns: None,
            part: None,
            branches: None,
        }
    }

    /// In logical pixels. Otherwise the height of a line in lists.
    pub fn row_height(mut self, height: f32) -> List {
        self.row_height = Some(height);
        self
    }

    /// Stays at the top while the rows scroll. See [`header`]. For columns that sort, see [`List::columns`].
    pub fn header(mut self, header: View) -> List {
        self.header = Some(header);
        self
    }

    /// A right-click anywhere in a row selects it for the menu, not only one on its name. For a list whose menu is about
    /// its rows, while the ground of a folder has a menu of its own.
    pub fn menu_on_rows(mut self) -> List {
        self.base.wide_menu = true;
        self
    }

    /// Names at the top that sort with a click, and lines between them that can be pulled. Make the rows with
    /// [`Columns::row`]. The app is told [`What::Columns`](crate::What::Columns).
    pub fn columns(mut self, columns: &Columns) -> List {
        self.columns = Some(columns.clone());
        self
    }

    /// Another box behind each row than [`Part::Row`], or than [`Part::Item`] if there is an
    /// [`item_name`](crate::item_name) in it.
    pub fn rows_like(mut self, part: Part) -> List {
        self.part = Some(part);
        self
    }

    /// The rows are those of a tree. Each gets its distance from the left and a triangle that opens it. The app is
    /// told [`What::Expand`](crate::What::Expand).
    pub fn tree(mut self, branches: &Branches) -> List {
        self.branches = Some(branches.clone());
        self
    }

    /// Makes the rows that show. The list fills the room it gets.
    #[track_caller]
    pub fn show(mut self, cx: &ViewCx, mut row: impl FnMut(usize) -> View) -> View {
        let logical = self.row_height.unwrap_or(cx.look().size.row);
        let height = cx.px(logical).max(1);
        let part = self.part;
        let header = match &self.columns {
            Some(columns) => Some(columns.header(&self.base.id, cx.look())),
            None => self.header,
        };
        // Below the names of columns and at the top and left of a tree there is a line of ground.
        let line = cx.look().size.list.top;
        self.base.above = if header.is_some() || self.branches.is_some() {
            line
        } else {
            0.0
        };
        self.base.beside = if self.branches.is_some() { line } else { 0.0 };
        self.base.wide = match (&self.columns, &self.branches) {
            (Some(columns), _) => columns.wide(),
            (None, branches) => branches.as_ref().map(|_| 0.0),
        };
        let branches = self.branches;
        let list = self.base.id.clone();
        let lead = self.base.selection.lead;
        let mut view = self.base.show(
            cx,
            Shape::Rows { height },
            header,
            |at, selected| {
                let mut view = row(at).selected(selected).height(logical);
                let named = view.has_name();
                if named {
                    // The name shows the selection, not the row.
                    view.select_names(selected);
                }
                if let Some(branches) = &branches {
                    // Whoever wants to read a long name scrolls to the right.
                    view.each_name(&mut |name| {
                        name.lay.min_width = Some(Len::Auto);
                        name.lay.shrink = Some(0.0);
                    });
                    view = branches.indent(view, at, &list, cx.look());
                }
                if view.surface.is_none() {
                    view.surface = Some(part.unwrap_or(if named { Part::Item } else { Part::Row }));
                }
                if view.role == Role::None {
                    view.role = match branches {
                        Some(_) => Kit::TreeItem,
                        None => Kit::ListItem,
                    }
                    .into();
                }
                if view.lay.flow == Some(Flow::Row) && view.lay.align.is_none() {
                    view.lay.align = Some(Align::Center);
                }
                view
            },
            branches.as_ref().map(|branches| branches.lead(lead)),
        );
        if branches.is_some() {
            view.role = Kit::Tree.into();
        }
        view
    }
}

shared!(List);

impl Base {
    /// Makes the items that show, and everything around them.
    #[track_caller]
    pub fn show(
        self,
        cx: &ViewCx,
        shape: Shape,
        header: Option<View>,
        mut item: impl FnMut(usize, bool) -> View,
        branch: Option<super::items::Lead>,
    ) -> View {
        let edge = match shape {
            Shape::Rows { .. } => 0,
            Shape::Columns { .. } => cx.px(cx.look().size.cells.small_padding[0]),
            Shape::Cells { cell, .. } => {
                let sizes = &cx.look().size.cells;
                let is_large = cell.height > cx.px(sizes.cell[1]) / 2;
                cx.px(if is_large {
                    sizes.padding[0]
                } else {
                    sizes.small_padding[0]
                })
            }
        };
        let in_columns = matches!(shape, Shape::Columns { .. });
        let plain = self.groups.is_empty() || in_columns;
        let groups = if plain {
            vec![Group::new(self.count)]
        } else {
            self.groups
        };
        let around: Vec<Around> = groups
            .iter()
            .enumerate()
            .map(|(at, group)| Around {
                count: group.count,
                above: cx.px(group.head_height(cx.look()))
                    + edge
                    + if at == 0 { cx.px(self.above) } else { 0 },
                below: cx.px(group.below) + edge,
            })
            .collect();
        let free = self.free.is_some().then_some(edge);
        let put = self.free.into_iter().flatten();
        let put = put.map(|(item, (x, y))| (item, Point::new(cx.px(x), cx.px(y))));
        let places = Places::with(shape, &around, edge, put.collect());
        let visible = match in_columns {
            true => cx.visible_across(&self.id),
            false => cx.visible(&self.id),
        };
        // An icon may be further right than the window is wide now.
        let width = places.width();
        let across = width > 0 && width > cx.visible_width(&self.id);
        let wide = if across {
            Some(logical(width, cx))
        } else {
            self.wide.map(Len::Px)
        };
        // What the selection is asked for once per item, never more often than there are items to see.
        let selected = |at: usize| self.selection.contains(at);
        let lead = self.selection.lead;
        let mut into = Vec::new();
        let mut children: Vec<View> = header.map(View::sticky).into_iter().collect();
        let mut start = 0;
        let rows = matches!(shape, Shape::Rows { .. });
        let drops = !self.drops.is_empty();
        let mut make = |at: usize| {
            let view = item(at, selected(at)).into_item(at, lead == Some(at));
            if drops && view.drop_target {
                into.push(at);
            }
            view
        };
        if plain && rows {
            // Without a ground there is only what shows, and the numbers say what is above and below.
            let shows = places.between(&places.spans[0], visible.start, visible.end);
            start = places.of(shows.start).map_or(0, |place| place.y);
            children.extend(shows.map(|at| {
                let mut row = make(at);
                row.lay.margin[3] = Some(Len::Px(self.beside));
                row
            }));
        } else {
            let last = groups.len() - 1;
            for (at, (group, span)) in groups.into_iter().zip(places.spans.clone()).enumerate() {
                let shows = places.seen(at, visible.start, visible.end);
                let items = shows.into_iter().filter_map(|item| {
                    let place = places.of(item)?;
                    let top = logical(place.y - span.top, cx);
                    let view = make(item);
                    Some(if rows {
                        view.pinned(0.0, top, 0.0, Len::Auto)
                    } else {
                        view.at(logical(place.x, cx), top)
                    })
                });
                let id = format!("{}.group.{at}", self.id);
                let ground = group.ground(id, cx.look()).children(items);
                let mut ground = if at == last {
                    ground.share(1.0)
                } else {
                    ground
                };
                ground.lay.min_height = Some(logical(span.bottom - span.top, cx));
                ground.lay.shrink = Some(0.0);
                if wide.is_some() {
                    ground.lay.min_width = wide;
                }
                if plain {
                    ground.id.clear();
                    ground.role = Role::None;
                }
                children.push(ground);
            }
        }
        let grounds = groups_that_take(&places, plain);
        let control = Items {
            selection: self.selection,
            many: self.many,
            typing: self.typing,
            wide_menu: self.wide_menu,
            carries: self.carries,
            tells_use: self.tells_use,
            files: self.files,
            drops: Drops {
                kinds: self.drops,
                into,
                groups: grounds,
            },
            free,
            branch,
            places,
        };
        let total = control.places.height();
        let mut view = View::of(self.id, Kit::List, control)
            .name(self.name)
            .children(children)
            .grow();
        view.scroll = Some(Scroll {
            across: across || in_columns || wide.is_some(),
            down: !in_columns,
            part: (plain && rows).then_some(Virtual { start, total }),
            ..Scroll::default()
        });
        view
    }
}

fn groups_that_take(places: &Places, plain: bool) -> Vec<bool> {
    if plain {
        Vec::new()
    } else {
        vec![true; places.spans.len()]
    }
}

/// Lengths that were worked out in whole pixels, for the layout.
fn logical(px: i32, cx: &ViewCx) -> Len {
    Len::Px(px as f32 / cx.scale())
}

/// Some items of a list or an icon view that belong together.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub(super) count: usize,
    head: Head,
    below: f32,
    name: String,
}

#[derive(Debug, Clone, Default)]
enum Head {
    #[default]
    None,
    Title,
}

impl Group {
    /// This many items, without a heading.
    pub fn new(count: usize) -> Group {
        Group {
            count,
            ..Group::default()
        }
    }

    /// With this heading in small strong letters.
    pub fn titled(title: impl Into<String>, count: usize) -> Group {
        Group {
            head: Head::Title,
            name: title.into(),
            ..Group::new(count)
        }
    }

    /// Room below the last item in logical pixels.
    pub fn below(mut self, room: f32) -> Group {
        self.below = room;
        self
    }

    /// What it is called for tests and screen readers. A title does that too.
    pub fn name(mut self, name: impl Into<String>) -> Group {
        self.name = name.into();
        self
    }

    fn head_height(&self, look: &Look) -> f32 {
        match &self.head {
            Head::None => 0.0,
            Head::Title => look.size.row + 2.0,
        }
    }

    /// The box around its items, with the heading.
    fn ground(self, id: String, look: &Look) -> View {
        let height = self.head_height(look);
        let head = match self.head {
            Head::None => None,
            Head::Title => Some(
                row([crate::text(self.name.as_str()).text(Type::Strong)])
                    .align(Align::End)
                    .paddings(0.0, look.size.list.padding, 2.0, look.size.list.padding),
            ),
        };
        column(head.map(|head| head.height(height).rigid()))
            .id(id)
            .role(Kit::Group)
            .name(self.name)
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
    header.control = Some(Rc::new(PlainHeader));
    header
}

/// Behind the last name the header goes on with a cell without one, also above a scroll bar.
pub(super) fn draw_rest(from: i32, cx: &mut DrawCx) {
    let whole = cx.rect();
    let place = Rect::from_edges(from, whole.y, whole.right(), whole.bottom());
    if !place.is_empty() {
        cx.surface_as(Part::HeaderCell, State::Rest, place);
    }
}

#[derive(Debug, PartialEq)]
struct PlainHeader;

impl Control for PlainHeader {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.list.header)),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        draw_rest(cx.inner().right(), cx);
    }
}
