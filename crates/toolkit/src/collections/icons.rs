//! Items as icons with their names below, side by side.

use super::{
    items::cells,
    list::{Base, Group, shared},
};
use crate::{
    app::ViewCx,
    controls::{Icon, icon_as, text},
    event::Selection,
    look::Part,
    style::Align,
    view::{View, column},
};

/// Builds an icon view. Works like a [`List`](crate::List), but for the arrow keys, which go in all four directions,
/// and with [`Icons::many`] a frame can be pulled around items.
///
/// ```
/// # use doma_toolkit::*;
/// # struct Files { names: Vec<String>, selection: Selection }
/// # impl Files {
/// fn view(&self, cx: &ViewCx) -> View {
///     Icons::new("files.icons", self.names.len())
///         .selection(&self.selection)
///         .many()
///         .show(cx, |at| {
///             let name = &self.names[at];
///             icon_cell("folder", name, false, cx)
///                 .id(format!("files.item.{name}"))
///                 .role(Role::Folder)
///         })
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct Icons {
    base: Base,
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
        }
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
        let shape = cells(look, cx.visible_width(&self.base.id), |px| cx.px(px));
        let [width, height] = look.size.files.cell;
        self.base.show(
            cx,
            shape,
            None,
            |at, selected| {
                let mut view = item(at).size(width, height).selected(selected);
                // The icon and its name show the selection, not the cell.
                for part in &mut view.children {
                    part.selected = selected;
                }
                if view.role == crate::Role::None {
                    view.role = accesskit::Role::ListItem.into();
                }
                view
            },
            None,
        )
    }
}

/// An icon of the look with a name below it, for [`Icons`].
#[track_caller]
pub fn icon_cell(icon: impl Into<String>, name: &str, temporary: bool, cx: &ViewCx) -> View {
    let picture = icon_as(Icon {
        name: icon.into(),
        size: cx.look().size.icon,
        temporary,
        dims: true,
    });
    picture_cell(picture, name, temporary, cx)
}

/// Like [`icon_cell`], with any picture of the size `cx.look().size.icon`, such as a [`thumbnail`](crate::thumbnail).
#[track_caller]
pub fn picture_cell(picture: View, name: &str, temporary: bool, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.files;
    let label = text(name)
        .cut_middle()
        .surface(if temporary {
            Part::IconLabelTemporary
        } else {
            Part::IconLabel
        })
        .paddings(0.0, sizes.label_padding, 0.0, sizes.label_padding)
        .max_width(sizes.cell[0]);
    column([picture, label])
        .align(Align::Center)
        .gap(sizes.cell_gap)
        .paddings(sizes.cell_top, 0.0, 0.0, 0.0)
        .name(name)
}
