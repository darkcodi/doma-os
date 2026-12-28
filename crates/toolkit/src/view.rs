//! What a window shows, as plain data. An app makes it anew from its state each time, and the toolkit finds out
//! what became different.

use std::{panic::Location, rc::Rc, sync::Arc};

use crate::{
    control::Control,
    event::Shortcut,
    geometry::Rect,
    look::{Paint, Part, Type},
    style::{Align, Flow, Justify, Lay, Len, Track},
};

/// What a control is. The names are AccessKit's, and Doma has two of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Role {
    /// Only there to arrange others.
    #[default]
    None,
    Folder,
    File,
    Is(accesskit::Role),
}

impl From<accesskit::Role> for Role {
    fn from(role: accesskit::Role) -> Role {
        Role::Is(role)
    }
}

impl Role {
    /// As `doma screen` knows it: `menu-item`, `text-input`, `folder`.
    pub fn name(self) -> String {
        let role = match self {
            Role::None => return String::new(),
            Role::Folder => return "folder".into(),
            Role::File => return "file".into(),
            Role::Is(role) => format!("{role:?}"),
        };
        let mut name = String::with_capacity(role.len() + 4);
        for letter in role.chars() {
            if letter.is_uppercase() && !name.is_empty() {
                name.push('-');
            }
            name.extend(letter.to_lowercase());
        }
        name
    }
}

/// Scrolls what doesn't fit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scroll {
    pub across: bool,
    pub down: bool,
    /// The bar is only there while something doesn't fit.
    pub when_needed: bool,
    /// Only a part of the content exists: see [`Virtual`].
    pub part: Option<Virtual>,
    /// Where it is from now on, in physical pixels from the top. For content that moves by itself, such as lines that are
    /// written while somebody reads the ones before. People scroll it all the same: [`ViewCx::scroll_place`] says where to.
    ///
    /// [`ViewCx::scroll_place`]: crate::ViewCx::scroll_place
    pub to: Option<i32>,
    /// The same from the left.
    pub to_across: Option<i32>,
    /// How high a line is, in physical pixels, for content that should begin with a whole one after each step of the wheel
    /// or the arrows.
    pub line: Option<i32>,
}

/// Says that the children are only the part of a long content that shows. Physical pixels, because thousands of
/// rows with rounded heights have to add up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Virtual {
    /// Where the first child begins in the whole content.
    pub start: i32,
    /// How high the whole content is.
    pub total: i32,
}

/// One control, or a box that arranges others.
///
/// Everything is optional but the ID of what a person can use. Make one with the functions of this crate, such as
/// [`row`], [`label`](crate::label) or [`button`](crate::button), and change it with the methods here.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Stable and unique in its window, beginning with the app: `explorer.keep-after-restart`. Tests use it, and what a
    /// control remembers hangs on it.
    pub id: String,
    pub role: Role,
    /// What it is called. For labels and buttons, the text that shows.
    pub name: String,
    /// What a test waits for, such as `persistent`.
    pub value: Option<String>,
    pub disabled: bool,
    pub selected: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub busy: bool,
    /// The profile key it shows or changes, such as `appearance.wallpaper`.
    pub profile_key: Option<String>,
    /// Shows after the pointer rested on it for a moment.
    pub tooltip: Option<String>,
    /// The part of the content that the tooltip is about, in pixels. All of the control if there is none.
    pub tooltip_of: Option<Rect>,
    /// It has a menu: [`App::menu`](crate::App::menu) is asked for it on a right click and for the `Menu` key.
    pub has_menu: bool,
    /// Uses the control from anywhere in the window.
    pub shortcut: Option<Shortcut>,
    /// `Return` uses it when nothing else in the window wants the key.
    pub is_default: bool,
    /// `Esc` uses it.
    pub is_cancel: bool,
    /// Has the keyboard when the window opens.
    pub first_focus: bool,
    pub lay: Lay,
    /// The box behind it, by name. Also sets the color and style of text in it.
    pub surface: Option<Part>,
    /// The color of text in it.
    pub ink: Option<Paint>,
    /// The style of text in it.
    pub text: Option<Type>,
    pub scroll: Option<Scroll>,
    /// Stays at the top of the scroll view it is in. Has to come before what scrolls.
    pub sticky: bool,
    /// Something can be dropped into it. See [`View::takes_drops`].
    pub drop_target: bool,
    /// Which item of a list or an icon view it is.
    pub item: Option<usize>,
    /// It is an item whose icon and name are all of it that can be clicked. The rest belongs to the list.
    pub by_name: bool,
    /// All of this item can be clicked, although only its name shows the selection. For [`tile`](crate::tile).
    pub whole: bool,
    /// For what shows that an item is selected: whether the keyboard is at this item. That one has a dotted line.
    pub lead: Option<bool>,
    pub control: Option<Rc<dyn Control>>,
    pub children: Vec<View>,
    /// The sound of a message, when its window opens. See [`Cx::sound`](crate::Cx::sound).
    pub sound: Option<&'static str>,
    /// What only looks like a mistake, as bits of [`Flaw`](crate::Flaw). See [`View::on_purpose`].
    pub on_purpose: u8,
    /// Where in the source it was made. Only in development builds.
    pub source: Option<&'static Location<'static>>,
}

impl PartialEq for View {
    fn eq(&self, other: &View) -> bool {
        self.same_without_children(other) && self.children == other.children
    }
}

impl View {
    pub(crate) fn same_without_children(&self, other: &View) -> bool {
        self.id == other.id
            && self.role == other.role
            && self.name == other.name
            && self.value == other.value
            && self.disabled == other.disabled
            && self.selected == other.selected
            && self.checked == other.checked
            && self.expanded == other.expanded
            && self.busy == other.busy
            && self.profile_key == other.profile_key
            && self.tooltip == other.tooltip
            && self.has_menu == other.has_menu
            && self.shortcut == other.shortcut
            && self.is_default == other.is_default
            && self.is_cancel == other.is_cancel
            && self.first_focus == other.first_focus
            && self.lay == other.lay
            && self.surface == other.surface
            && self.ink == other.ink
            && self.text == other.text
            && self.scroll == other.scroll
            && self.sticky == other.sticky
            && self.drop_target == other.drop_target
            && (self.item, self.by_name, self.lead) == (other.item, other.by_name, other.lead)
            && self.whole == other.whole
            && match (&self.control, &other.control) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.same(&**b),
                _ => false,
            }
    }

    /// A box without any look.
    #[track_caller]
    pub fn new() -> View {
        View {
            // Not as a function value: then the caller would be the standard library.
            source: if cfg!(debug_assertions) {
                Some(Location::caller())
            } else {
                None
            },
            ..View::default()
        }
    }

    /// A control of any kind, also one of your own.
    #[track_caller]
    pub fn of(id: impl Into<String>, role: impl Into<Role>, control: impl Control) -> View {
        View {
            id: id.into(),
            role: role.into(),
            control: Some(Rc::new(control)),
            ..View::new()
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> View {
        self.id = id.into();
        self
    }

    pub fn role(mut self, role: impl Into<Role>) -> View {
        self.role = role.into();
        self
    }

    pub fn name(mut self, name: impl Into<String>) -> View {
        self.name = name.into();
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> View {
        self.value = Some(value.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> View {
        self.disabled = disabled;
        self
    }

    /// The opposite of [`disabled`](View::disabled), for conditions that read better this way round.
    pub fn enabled(self, enabled: bool) -> View {
        self.disabled(!enabled)
    }

    pub fn selected(mut self, selected: bool) -> View {
        self.selected = selected;
        self
    }

    pub fn checked(mut self, checked: bool) -> View {
        self.checked = Some(checked);
        self
    }

    pub fn expanded(mut self, expanded: bool) -> View {
        self.expanded = Some(expanded);
        self
    }

    pub fn busy(mut self, busy: bool) -> View {
        self.busy = busy;
        self
    }

    pub fn profile_key(mut self, key: impl Into<String>) -> View {
        self.profile_key = Some(key.into());
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> View {
        self.tooltip = Some(text.into());
        self
    }

    /// The tooltip is only about this part of the content, such as one word of a long text. It shows below that, and begins
    /// anew if the words or the part are others.
    pub fn tooltip_of(mut self, part: Rect, text: impl Into<String>) -> View {
        self.tooltip_of = Some(part);
        self.tooltip(text)
    }

    /// It has a menu, see [`App::menu`](crate::App::menu).
    pub fn with_menu(mut self) -> View {
        self.has_menu = true;
        self
    }

    /// Uses the control from anywhere in the window. Written like `Alt+F`.
    ///
    /// # Panics
    /// In development builds, if it isn't written like that. Keys that a person chose don't come this way.
    #[track_caller]
    pub fn shortcut(mut self, keys: &str) -> View {
        self.shortcut = parse(keys);
        self
    }

    /// `Return` uses it when nothing else in the window wants the key. A button then looks like it.
    pub fn on_return(mut self) -> View {
        self.is_default = true;
        self
    }

    /// `Esc` uses it.
    pub fn on_escape(mut self) -> View {
        self.is_cancel = true;
        self
    }

    /// Has the keyboard when the window opens.
    pub fn first_focus(mut self) -> View {
        self.first_focus = true;
        self
    }

    pub fn surface(mut self, part: Part) -> View {
        self.surface = Some(part);
        self
    }

    pub fn ink(mut self, paint: Paint) -> View {
        self.ink = Some(paint);
        self
    }

    /// Words that matter less.
    pub fn soft(self) -> View {
        self.ink(Paint::InkSoft)
    }

    pub fn text(mut self, style: Type) -> View {
        self.text = Some(style);
        self
    }

    pub fn strong(self) -> View {
        self.text(Type::Strong)
    }

    pub fn child(mut self, child: impl Into<View>) -> View {
        self.children.push(child.into());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = View>) -> View {
        self.children.extend(children);
        self
    }

    pub fn width(mut self, width: impl Into<Len>) -> View {
        self.lay.width = Some(width.into());
        self
    }

    pub fn height(mut self, height: impl Into<Len>) -> View {
        self.lay.height = Some(height.into());
        self
    }

    pub fn size(self, width: impl Into<Len>, height: impl Into<Len>) -> View {
        self.width(width).height(height)
    }

    pub fn min_width(mut self, width: impl Into<Len>) -> View {
        self.lay.min_width = Some(width.into());
        self
    }

    pub fn min_height(mut self, height: impl Into<Len>) -> View {
        self.lay.min_height = Some(height.into());
        self
    }

    pub fn max_width(mut self, width: impl Into<Len>) -> View {
        self.lay.max_width = Some(width.into());
        self
    }

    pub fn max_height(mut self, height: impl Into<Len>) -> View {
        self.lay.max_height = Some(height.into());
        self
    }

    /// Takes the room that is left, and can become smaller than its content.
    pub fn grow(self) -> View {
        self.share(1.0)
    }

    /// Takes this share of the room that is left.
    pub fn share(mut self, share: f32) -> View {
        self.lay.grow = Some(share);
        self.lay.shrink = Some(1.0);
        self
    }

    /// Stays as large as its content even if there isn't enough room.
    pub fn rigid(mut self) -> View {
        self.lay.shrink = Some(0.0);
        self
    }

    pub fn padding(self, all: impl Into<Len>) -> View {
        let all = all.into();
        self.paddings(all, all, all, all)
    }

    /// Top, right, bottom, left, as in CSS.
    pub fn paddings(
        mut self,
        top: impl Into<Len>,
        right: impl Into<Len>,
        bottom: impl Into<Len>,
        left: impl Into<Len>,
    ) -> View {
        self.lay.padding = [
            Some(top.into()),
            Some(right.into()),
            Some(bottom.into()),
            Some(left.into()),
        ];
        self
    }

    /// Top, right, bottom, left, as in CSS.
    pub fn margins(
        mut self,
        top: impl Into<Len>,
        right: impl Into<Len>,
        bottom: impl Into<Len>,
        left: impl Into<Len>,
    ) -> View {
        self.lay.margin = [
            Some(top.into()),
            Some(right.into()),
            Some(bottom.into()),
            Some(left.into()),
        ];
        self
    }

    pub fn gap(mut self, gap: impl Into<Len>) -> View {
        self.lay.gap = Some(gap.into());
        self
    }

    pub fn line_gap(mut self, gap: impl Into<Len>) -> View {
        self.lay.line_gap = Some(gap.into());
        self
    }

    pub fn align(mut self, align: Align) -> View {
        self.lay.align = Some(align);
        self
    }

    pub fn justify(mut self, justify: Justify) -> View {
        self.lay.justify = Some(justify);
        self
    }

    pub fn align_self(mut self, align: Align) -> View {
        self.lay.align_self = Some(align);
        self
    }

    pub fn wrap(mut self) -> View {
        self.lay.wrap = Some(true);
        self
    }

    /// At this place in its parent, outside the flow.
    pub fn at(mut self, left: impl Into<Len>, top: impl Into<Len>) -> View {
        self.lay.place = Some([left.into(), top.into(), Len::Auto, Len::Auto]);
        self
    }

    /// Held at these sides of its parent, outside the flow: left, top, right, bottom. `Len::Auto` leaves one free.
    pub fn pinned(
        mut self,
        left: impl Into<Len>,
        top: impl Into<Len>,
        right: impl Into<Len>,
        bottom: impl Into<Len>,
    ) -> View {
        self.lay.place = Some([left.into(), top.into(), right.into(), bottom.into()]);
        self
    }

    /// Cuts off what doesn't fit.
    pub fn clip(mut self) -> View {
        self.lay.clip = true;
        self
    }

    /// Stays at the top of the scroll view it is in.
    pub fn sticky(mut self) -> View {
        self.sticky = true;
        self
    }

    /// For a list or a scroll view: the bar, and the room for it, is only there while something doesn't fit. Without this,
    /// an idle bar stays.
    pub fn bar_when_needed(mut self) -> View {
        if let Some(scroll) = &mut self.scroll {
            scroll.when_needed = true;
        }
        self
    }

    /// Something can be dropped into this item of a list or an icon view, such as a folder. The list says in which
    /// forms, with [`List::accepts`](crate::List::accepts).
    pub fn takes_drops(mut self) -> View {
        self.drop_target = true;
        self
    }

    /// This only looks like a mistake in the layout, here and in everything inside. Say why in a comment.
    ///
    /// ```
    /// use doma_toolkit::{Flaw, icon, row};
    /// // The badge hangs over the corner of the icon.
    /// row([icon("folder", 32.0), icon("badge-clock", 16.0).margins(16.0, 0.0, 0.0, -16.0)]).on_purpose(Flaw::Covered);
    /// ```
    pub fn on_purpose(mut self, flaw: crate::Flaw) -> View {
        self.on_purpose |= flaw.bit();
        self
    }

    /// Changes it only if the condition holds, without breaking the chain.
    pub fn when(self, condition: bool, change: impl FnOnce(View) -> View) -> View {
        if condition { change(self) } else { self }
    }

    /// Finds a control in the tree by its ID. For tests of an app's view.
    pub fn find(&self, id: &str) -> Option<&View> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }
}

#[track_caller]
pub(crate) fn parse(keys: &str) -> Option<Shortcut> {
    match keys.parse() {
        Ok(shortcut) => Some(shortcut),
        Err(wrong) => {
            debug_assert!(false, "{wrong}");
            tracing::error!("{wrong}");
            None
        }
    }
}

impl From<&str> for View {
    /// Plain words, as a label without an ID.
    #[track_caller]
    fn from(text: &str) -> View {
        crate::text(text)
    }
}

/// Children side by side, in the middle of the row's height.
#[track_caller]
pub fn row(children: impl IntoIterator<Item = View>) -> View {
    boxed(Flow::Row, children).align(Align::Center)
}

/// Children below each other, as wide as the column.
#[track_caller]
pub fn column(children: impl IntoIterator<Item = View>) -> View {
    boxed(Flow::Column, children)
}

/// Children row by row into these columns.
#[track_caller]
pub fn grid(columns: impl Into<Vec<Track>>, children: impl IntoIterator<Item = View>) -> View {
    let mut view = boxed(Flow::Grid, children).align(Align::Center);
    view.lay.columns = columns.into();
    view
}

/// Children on top of each other, the last one in front.
#[track_caller]
pub fn stack(children: impl IntoIterator<Item = View>) -> View {
    boxed(Flow::Stack, children)
}

/// Takes the room that is left in a row or column.
#[track_caller]
pub fn spacer() -> View {
    View::new().grow()
}

/// A gap of this many logical pixels, in both directions.
#[track_caller]
pub fn gap(size: impl Into<Len>) -> View {
    let size = size.into();
    View::new().size(size, size).rigid()
}

#[track_caller]
fn boxed(flow: Flow, children: impl IntoIterator<Item = View>) -> View {
    let mut view = View::new().children(children);
    view.lay.flow = Some(flow);
    view
}

/// Text that is cheap to share.
pub type Words = Arc<str>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_are_called_as_the_docs_call_them() {
        use accesskit::Role as Kit;
        assert_eq!(Role::from(Kit::MenuItem).name(), "menu-item");
        assert_eq!(
            Role::from(Kit::MenuItemCheckBox).name(),
            "menu-item-check-box"
        );
        assert_eq!(Role::from(Kit::TextInput).name(), "text-input");
        assert_eq!(Role::Folder.name(), "folder");
    }

    #[test]
    fn views_are_equal_if_they_show_the_same() {
        let view = |name: &str| row([crate::label("a.b", name), crate::button("a.c", "Go")]);
        assert_eq!(view("One"), view("One"));
        assert_ne!(view("One"), view("Two"));
        assert_ne!(view("One"), view("One").gap(3.0));
    }
}
