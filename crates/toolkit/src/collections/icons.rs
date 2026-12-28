//! Items as icons with their names below, side by side.

use super::names::item_name;
use super::{
    items::{cells, columns},
    list::{Base, Group, shared},
};
use crate::{
    app::ViewCx,
    controls::{Icon, icon_as, paragraph},
    event::Selection,
    look::Part,
    style::Align,
    view::{View, column, row},
};

/// Builds an icon view. Works like a [`List`](crate::List), but for the arrow keys, which go in all four directions,
/// and with [`Icons::many`] a frame can be pulled around items.
///
/// ```
/// # use doma_toolkit::*;
/// # struct Files { names: Vec<String>, selection: Selection }
/// # impl Files {
/// fn view(&self, cx: &ViewCx) -> View {
///     Icons::new("explorer.icons", self.names.len())
///         .selection(&self.selection)
///         .many()
///         .show(cx, |at| {
///             let name = &self.names[at];
///             icon_cell("folder", name, false, cx)
///                 .id(format!("explorer.item.{name}"))
///                 .role(Role::Folder)
///         })
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct Icons {
    base: Base,
    view: IconView,
}

/// The ways to show items without columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconView {
    /// Icons of 32 with their names below. Make the items with [`icon_cell`].
    #[default]
    Large,
    /// Pictures of up to 96 in frames, with their names below. Make the items with [`thumbnail_cell`](crate::thumbnail_cell).
    Thumbnails,
    /// Icons of 16 with their names beside, row by row. Make the items with [`named`](crate::named).
    Small,
    /// The same column by column, scrolling to the right. Without groups.
    List,
    /// Icons of 32 with their names and more beside them, row by row. Make the items with [`tile`].
    Tiles,
}

shared!(Icons);

impl Icons {
    pub fn new(id: impl Into<String>, count: usize) -> Icons {
        Icons {
            base: Base {
                id: id.into(),
                count,
                ..Base::default()
            },
            view: IconView::Large,
        }
    }

    /// Large icons, small icons, or a list.
    ///
    /// ```
    /// # use doma_toolkit::*;
    /// # fn view(names: &[String], cx: &ViewCx) -> View {
    /// Icons::new("explorer.items", names.len())
    ///     .view(IconView::Small)
    ///     .show(cx, |at| named("folder", names[at].as_str(), false).id(format!("explorer.item.{at}")))
    /// # }
    /// ```
    pub fn view(mut self, view: IconView) -> Icons {
        self.view = view;
        self
    }

    /// Icons can be put anywhere in their group, as in a folder where everything has its place. Those that nobody moved
    /// fill the places of the grid that are left.
    ///
    /// The app is told [`What::Placed`](crate::What::Placed), keeps that with the names of the items, and gives it back
    /// here. To tidy up, it forgets the places. Icons are dragged for this, so it also has to answer
    /// [`What::PickUp`](crate::What::PickUp).
    pub fn free(mut self, places: impl IntoIterator<Item = (usize, (f32, f32))>) -> Icons {
        self.base.free = Some(places.into_iter().collect());
        self.carries()
    }

    /// Makes the items that show. See [`icon_cell`].
    #[track_caller]
    pub fn show(self, cx: &ViewCx, mut item: impl FnMut(usize) -> View) -> View {
        let look = cx.look();
        let [width, height] = match self.view {
            IconView::Large => look.size.cells.cell,
            IconView::Thumbnails => look.size.cells.mounted,
            IconView::Small | IconView::List => [look.size.cells.small, look.size.row],
            IconView::Tiles => look.size.cells.tile,
        };
        let (size, id) = ([width, height], &self.base.id);
        let shape = match self.view {
            IconView::List => columns(size, self.base.count, cx, cx.room(id)),
            _ => cells(size, look, cx.visible_width(id), |px| cx.px(px)),
        };
        self.base.show(
            cx,
            shape,
            None,
            |at, selected| {
                let mut view = item(at).size(width, height).selected(selected);
                // The icon and its name show the selection, not the cell.
                view.select_names(selected);
                if view.role == crate::Role::None {
                    view.role = accesskit::Role::ListItem.into();
                }
                view
            },
            None,
        )
    }
}

/// An icon of 32 with a name below it in up to two lines, for [`Icons`]. `temporary` puts the clock on it.
#[track_caller]
pub fn icon_cell(icon: impl Into<String>, name: &str, temporary: bool, cx: &ViewCx) -> View {
    let picture = icon_as(Icon {
        name: icon.into(),
        size: cx.look().size.icon,
        temporary,
        dims: true,
    });
    picture_cell(picture, name, cx)
}

/// Like [`icon_cell`], with any picture of the size `cx.look().size.icon`, such as a [`thumbnail`](crate::thumbnail).
#[track_caller]
pub fn picture_cell(picture: View, name: &str, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.cells;
    let label = paragraph(name)
        .in_two_lines()
        .role(crate::Role::None)
        .text_center()
        .surface(Part::IconLabel)
        .paddings(0.0, 3.0, 1.0, 3.0)
        .max_width(sizes.label)
        // In the middle, and if that is between two pixels, further right.
        .margins(0.0, 0.0, 0.0, 1.0);
    column([picture, label])
        .align(Align::Center)
        .gap(sizes.icon_gap)
        .paddings(sizes.top, 0.0, 0.0, 0.0)
        .name(name)
}

/// An item of [`IconView::Tiles`]: a picture of the size `cx.look().size.icon`, and beside it the name with whatever belongs
/// below it, such as a line of text or a bar.
#[track_caller]
pub fn tile(picture: View, name: &str, below: impl IntoIterator<Item = View>, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.cells;
    let [top, right, bottom, left] = sizes.tile_padding;
    // Its words begin where those below do, and only the ground of a selected one goes further.
    let name_ = item_name(name).margins(0.0, 0.0, 0.0, -3.0);
    let words = column(std::iter::once(name_).chain(below)).grow();
    let mut tile = row([picture.rigid(), words])
        .align(Align::Start)
        .gap(sizes.tile_gap)
        .paddings(top, right, bottom, left)
        .name(name);
    tile.whole = true;
    tile
}

/// A cell while its name is changed: a [`rename_field`](crate::rename_field) stands where the name was.
#[track_caller]
pub fn renamed_cell(picture: View, field: View, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.cells;
    let field = super::rename::in_middle(field).max_width(sizes.cell[0]);
    column([picture, field])
        .align(Align::Center)
        .gap(sizes.icon_gap)
        .paddings(sizes.top, 0.0, 0.0, 0.0)
}
