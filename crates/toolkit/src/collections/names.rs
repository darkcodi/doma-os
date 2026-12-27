//! The name of an item, which alone shows that the item is selected.

use crate::{
    controls::{Icon, icon_as, text},
    look::{Paint, Part},
    style::Align,
    view::View,
};

/// The name of an item in a row. Only it turns navy when the item is selected, and grey in a window without the keyboard.
/// A row with one in it, however deep, is never drawn over its whole width.
///
/// ```
/// use doma_toolkit::{item_name, row, text};
/// row([item_name("harbor.jpg").width(176.0), text("1.2 MB")]);
/// ```
#[track_caller]
pub fn item_name(name: impl Into<String>) -> View {
    let name = text(name)
        .role(crate::Role::None)
        .cut_middle()
        .surface(Part::ItemName)
        .paddings(0.0, 3.0, 0.0, 3.0)
        .height(16.0);
    // As wide as the name in a column that is wider, and no wider than one that isn't.
    crate::row([name]).min_width(0.0).clip()
}

/// An icon of 16 and the name of an item, as they stand in the first column of every list, in small icons and in trees.
/// `temporary` puts the clock on the icon.
///
/// ```
/// use doma_toolkit::{named, text, Column, Columns, ViewCx, View};
/// # fn row(columns: &Columns, cx: &ViewCx) -> View {
/// columns.row(cx, [named("folder", "Scratch", true), text(""), text("Folder")])
/// # }
/// ```
#[track_caller]
pub fn named(icon: impl Into<String>, name: impl Into<String>, temporary: bool) -> View {
    let icon = icon_as(Icon {
        name: icon.into(),
        size: 16.0,
        temporary,
        dims: true,
    });
    named_with(icon, name)
}

/// The same with any view of 16 by 16 instead of the icon, or with several, such as a check box before it.
#[track_caller]
pub fn named_with(icon: View, name: impl Into<String>) -> View {
    crate::row([icon, item_name(name)])
        .align(Align::Center)
        .gap(2.0)
        .paddings(0.0, 0.0, 0.0, 2.0)
}

/// The same while the name is changed: a [`rename_field`](crate::rename_field) stands where the name was.
///
/// ```
/// use doma_toolkit::{icon, rename_field, renamed, View, ViewCx};
/// # fn first(cx: &ViewCx) -> View {
/// renamed(icon("folder", 16.0), rename_field("explorer.rename", "Scratch", cx))
/// # }
/// ```
#[track_caller]
pub fn renamed(icon: View, field: View) -> View {
    crate::row([icon, field])
        .align(Align::Center)
        .gap(2.0)
        .paddings(0.0, 0.0, 0.0, 2.0)
}

impl View {
    /// The name of an encrypted item is green, in [`named`], [`item_name`] and [`icon_cell`](crate::icon_cell).
    pub fn encrypted(mut self, encrypted: bool) -> View {
        if encrypted {
            self.each_name(&mut |name| name.ink = Some(Paint::Encrypted));
        }
        self
    }

    /// Calls this for every name of an item in here.
    pub(crate) fn each_name(&mut self, change: &mut impl FnMut(&mut View)) {
        if self.is_name() && self.surface.is_some_and(|part| part != Part::Naming) {
            change(self);
        }
        for child in &mut self.children {
            child.each_name(change);
        }
    }

    /// It is the icon or the name of an item, or the field in which the name is changed.
    pub(crate) fn is_name(&self) -> bool {
        self.dims()
            || matches!(
                self.surface,
                Some(Part::ItemName | Part::IconLabel | Part::DeskLabel | Part::Naming)
            )
    }

    /// An icon that shows whether its item is selected.
    fn dims(&self) -> bool {
        self.control.as_ref().is_some_and(|control| {
            let icon = control.as_any().downcast_ref::<Icon>();
            icon.is_some_and(|icon| icon.dims) || control.as_any().is::<super::Mount>()
        })
    }

    /// Whether there is an [`item_name`] in it, however deep. A row with one gets [`Part::Item`] behind it.
    pub fn has_name(&self) -> bool {
        self.surface.is_some() && self.is_name() || self.children.iter().any(View::has_name)
    }

    /// Makes it an item of a list or an icon view. `lead` says that the keyboard is at it.
    pub(super) fn into_item(mut self, at: usize, lead: bool) -> View {
        self.item = Some(at);
        self.by_name = self.has_name();
        if self.by_name {
            self.each_name(&mut |name| name.lead = Some(lead));
        } else {
            self.lead = Some(lead);
        }
        self
    }

    /// The names and icons in it show that the item is selected. The lists do this by themselves. It is for a control of
    /// your own that shows items.
    pub fn select_names(&mut self, selected: bool) {
        if self.is_name() && self.surface != Some(Part::Naming) {
            self.selected = selected;
        }
        for child in &mut self.children {
            child.select_names(selected);
        }
    }
}
