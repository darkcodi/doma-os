//! Menu bars, the lines of a menu, and small pictures of keys.

use accesskit::Role as Kit;

use crate::{
    app::{Menu, MenuItem, MenuKind},
    control::{Control, Input, InputCx, MeasureCx, MenuPlace, Space},
    controls::image::whole_in,
    draw::DrawCx,
    event::{Key, MouseButton},
    geometry::{Point, Rect, Size},
    look::{IconState, Look, Paint, Part, State, Type},
    style::{Align, Flow, Lay, Len},
    text::TextSpec,
    view::{Scroll, View},
};

/// A menu bar. The shortcuts of its items work while the menus are closed.
///
/// ```
/// use doma_toolkit::{Menu, MenuItem, menu_bar};
/// menu_bar([Menu::new("files.menu.file", "File", [
///     MenuItem::new("files.new-folder", "New folder").keys("Alt+N"),
///     MenuItem::line(),
///     MenuItem::new("files.close", "Close").keys("Alt+W"),
/// ])]);
/// ```
#[track_caller]
pub fn menu_bar(menus: impl IntoIterator<Item = Menu>) -> View {
    let menus: Vec<Menu> = menus.into_iter().collect();
    let order: Vec<String> = menus.iter().map(|menu| menu.id.clone()).collect();
    let titles = menus.into_iter().map(|menu| {
        let title = menu.title.clone();
        View::of(
            menu.id.clone(),
            Kit::MenuItem,
            MenuTitle {
                menu,
                order: order.clone(),
            },
        )
        .name(title)
    });
    let mut bar = crate::row(titles)
        .role(Kit::MenuBar)
        .surface(Part::MenuBar)
        .align(Align::Start);
    bar.control = Some(std::rc::Rc::new(MenuBar));
    bar
}

#[derive(Debug, PartialEq)]
struct MenuBar;

impl Control for MenuBar {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.menu;
        let side = Some(Len::Px(sizes.bar_padding));
        Lay {
            height: Some(Len::Px(sizes.bar)),
            padding: [None, side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }
}

/// One title in a menu bar, with its menu.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuTitle {
    pub menu: Menu,
    /// The IDs of all titles in the bar.
    pub order: Vec<String>,
}

impl MenuTitle {
    fn open(&self, cx: &mut InputCx) {
        let size = cx.rect().size();
        cx.open_menu(
            self.menu.items.clone(),
            MenuPlace::Below(Rect::from_size(size)),
        );
    }

    fn neighbor(&self, by: isize) -> Option<&String> {
        let own = self.order.iter().position(|id| *id == self.menu.id)?;
        let count = self.order.len() as isize;
        self.order
            .get((own as isize + by).rem_euclid(count) as usize)
    }
}

impl Control for MenuTitle {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.menu;
        let side = Some(Len::Px(sizes.title_padding));
        Lay {
            height: Some(Len::Px(sizes.title)),
            padding: [Some(Len::Px(sizes.title_top)), side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::MenuTitle)
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let style = cx.text_style();
        cx.text(&TextSpec::new(view.name.as_str(), style)).size()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let name = cx.lay_out(&self.menu.title);
        cx.text(&name, cx.inner().origin());
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let open = cx.menu_open_at().map(str::to_string);
        let own = open.as_deref() == Some(cx.id());
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => {
                if own {
                    cx.close_menus();
                } else {
                    self.open(cx);
                }
                true
            }
            // Pressing a title, pulling down to an item and letting go is one movement.
            Input::Release { .. } => true,
            // With one menu open, the others open when the pointer gets to their titles.
            Input::Move { .. } => {
                if !own && open.is_some_and(|open| self.order.contains(&open)) {
                    self.open(cx);
                }
                true
            }
            Input::Key(press) if own && press.mods.is_none() => {
                let by = match press.key {
                    Key::Left => -1,
                    Key::Right => 1,
                    _ => return false,
                };
                if let Some(next) = self.neighbor(by) {
                    cx.open_menu_of(next.clone());
                }
                true
            }
            _ => false,
        }
    }

    fn interactive(&self) -> bool {
        true
    }

    fn menu(&self) -> Option<&Menu> {
        Some(&self.menu)
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_has_popup(accesskit::HasPopup::Menu);
    }
}

/// An open menu as a view.
pub(crate) fn menu_view(items: &[MenuItem], hot: Option<usize>, look: &Look) -> View {
    let sizes = &look.size.menu;
    // A menu where everything has an icon shows large ones and needs no room for check marks.
    let icons = items.iter().any(MenuItem::has_icon)
        && items
            .iter()
            .all(|item| item.checked.is_none() && (item.kind != MenuKind::Item || item.has_icon()));
    let lines = items.iter().enumerate().map(|(at, item)| {
        let role = match (item.kind, item.checked) {
            (MenuKind::Item, None) => Kit::MenuItem.into(),
            (MenuKind::Item, Some(_)) => Kit::MenuItemCheckBox.into(),
            (MenuKind::Heading, _) => Kit::Label.into(),
            (MenuKind::Line | MenuKind::OtherWindows, _) => crate::view::Role::None,
        };
        let mut view = View::of(
            item.id.clone(),
            role,
            MenuLine {
                item: MenuItem {
                    children: Vec::new(),
                    ..item.clone()
                },
                opens: !item.children.is_empty(),
                icons,
            },
        )
        .name(item.text.clone())
        .disabled(item.disabled)
        .selected(hot == Some(at));
        view.checked = item.checked;
        view.profile_key = item.profile_key.clone();
        view.expanded = (!item.children.is_empty()).then_some(false);
        view
    });
    let mut menu = crate::column(lines)
        .role(Kit::Menu)
        .surface(Part::Menu)
        .padding(sizes.padding)
        .min_width(sizes.min_width);
    // Only while it is longer than the display.
    menu.scroll = Some(Scroll {
        down: true,
        when_needed: true,
        ..Scroll::default()
    });
    menu.source = None;
    menu
}

/// One line of an open menu.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MenuLine {
    pub item: MenuItem,
    /// It opens another menu.
    pub opens: bool,
    pub icons: bool,
}

impl MenuLine {
    fn left(&self, look: &Look) -> f32 {
        if self.icons {
            look.size.menu.item_left_icons
        } else {
            look.size.menu.item_left + look.size.menu.mark
        }
    }

    fn icon_size(&self, look: &Look) -> f32 {
        if self.icons {
            look.size.icon_medium
        } else {
            look.size.icon_small
        }
    }
}

impl Control for MenuLine {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.menu;
        let (height, margin) = match self.item.kind {
            MenuKind::Line => (Some(sizes.separator), sizes.separator_side),
            MenuKind::OtherWindows => (Some(0.0), 0.0),
            MenuKind::Heading => (None, 0.0),
            MenuKind::Item if self.icons => (Some(sizes.item_icons), 0.0),
            MenuKind::Item => (Some(sizes.item), 0.0),
        };
        let side = Some(Len::Px(margin));
        let mut lay = Lay {
            height: height.map(Len::Px),
            margin: [None, side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        };
        if self.item.kind == MenuKind::Heading {
            let [down, across] = sizes.heading;
            lay.padding = [down, across, down, across].map(|px| Some(Len::Px(px)));
        }
        lay
    }

    fn surface(&self, _: &View) -> Option<Part> {
        (self.item.kind == MenuKind::Item).then_some(Part::MenuItem)
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let look = cx.look;
        let style = match self.item.kind {
            MenuKind::Line | MenuKind::OtherWindows => return Size::ZERO,
            MenuKind::Heading => {
                return cx
                    .text(&TextSpec::new(view.name.as_str(), Type::Small))
                    .size();
            }
            MenuKind::Item => cx.text_style(),
        };
        let words = cx.text(&TextSpec::new(view.name.as_str(), style)).size();
        let mut width = cx.px(self.left(look)) + words.width + cx.px(look.size.menu.item_right);
        if self.item.has_icon() {
            width += cx.px(self.icon_size(look)) + cx.px(look.size.menu.icon_gap);
        }
        if let Some(keys) = &self.item.keys {
            width += cx.px(look.size.menu.keys_gap) + keys_width(&keys.names(), cx);
        } else if self.opens {
            width += cx.px(look.size.menu.keys_gap) + cx.px(5.0);
        }
        Size::new(width, words.height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let rect = cx.rect();
        match self.item.kind {
            MenuKind::Line => {
                let line = cx.px(1.0);
                let y = rect.y + cx.px(look.size.menu.separator_line);
                let (dark, light) = (cx.color(Paint::Shade), cx.color(Paint::Light));
                cx.fill(Rect::new(rect.x, y, rect.width, line), dark);
                cx.fill(Rect::new(rect.x, y + line, rect.width, line), light);
                return;
            }
            MenuKind::Heading => {
                let words = cx.lay_out_as(&TextSpec::new(self.item.text.as_str(), Type::Small));
                let soft = cx.color(Paint::InkSoft);
                cx.text_in(&words, cx.inner().origin(), soft);
                return;
            }
            MenuKind::OtherWindows => return,
            MenuKind::Item => {}
        }
        let left = cx.px(look.size.menu.item_left);
        if self.item.checked == Some(true) {
            let mark = cx.px(look.size.menu.mark);
            let color = if cx.mood().on_selection {
                cx.ink()
            } else {
                cx.color(Paint::Mark)
            };
            let place = Rect::new(rect.x + left, rect.y, mark, rect.height);
            cx.glyph("check", 13.0, color, place);
        }
        let mut x = rect.x + cx.px(self.left(look));
        if self.item.has_icon() {
            let size = self.icon_size(look);
            let place = Rect::new(x, rect.y, cx.px(size), rect.height);
            if let Some(picture) = &self.item.picture {
                let place = place.centered(Size::new(place.width, place.width));
                cx.picture(picture.clone(), whole_in(picture, place));
            } else if let Some(name) = &self.item.icon {
                cx.icon(name, size, IconState::default(), place);
            }
            x += cx.px(size) + cx.px(look.size.menu.icon_gap);
        }
        let words = cx.lay_out(&self.item.text);
        let y = rect.y + (rect.height - words.size().height).div_euclid(2);
        cx.text(&words, Point::new(x, y));
        let right = rect.right() - cx.px(look.size.menu.item_right);
        if let Some(keys) = &self.item.keys {
            let names = keys.names();
            let width = keys_width(&names, &mut cx.measure());
            let place = Rect::new(right - width, rect.y, width, rect.height);
            let state = if cx.mood().on_selection {
                State::Selected
            } else {
                State::Rest
            };
            draw_keys(&names, place, state, cx);
        } else if self.opens {
            let width = cx.px(5.0);
            let ink = cx.ink();
            cx.sign(
                "right",
                ink,
                Rect::new(right - width, rect.y, width, rect.height),
            );
        }
    }

    fn interactive(&self) -> bool {
        self.item.kind == MenuKind::Item
    }
}

fn keys_width(names: &[String], cx: &mut MeasureCx) -> i32 {
    let gap = cx.px(cx.look.size.key.gap);
    let caps: i32 = names.iter().map(|name| cap_size(name, cx).width).sum();
    caps + gap * (names.len() as i32 - 1).max(0)
}

fn cap_size(name: &str, cx: &mut MeasureCx) -> Size {
    let sizes = &cx.look.size.key;
    let (least, padding, height) = (sizes.min_width, sizes.padding, sizes.height);
    let words = cx.text(&TextSpec::new(name, Type::Key)).size().width;
    let border = cx.px(1.0) * 2;
    Size::new(
        (words + cx.px(padding) * 2 + border).max(cx.px(least)),
        cx.px(height),
    )
}

fn draw_keys(names: &[String], place: Rect, state: State, cx: &mut DrawCx) {
    let gap = cx.px(cx.look.size.key.gap);
    let mut x = place.x;
    for name in names {
        let size = cap_size(name, &mut cx.measure());
        let rect = Rect::new(
            x,
            place.y + (place.height - size.height).div_euclid(2),
            size.width,
            size.height,
        );
        draw_cap(name, rect, state, cx);
        x += size.width + gap;
    }
}

fn draw_cap(name: &str, rect: Rect, state: State, cx: &mut DrawCx) {
    cx.surface_as(Part::Key, state, rect);
    let words = cx.lay_out_as(&TextSpec::new(name, Type::Key));
    let ink = cx.look.surface(Part::Key, state).ink;
    let line = cx.px(1.0);
    let x = rect.centered(words.size()).x;
    cx.text_in(&words, Point::new(x, rect.y + line), ink);
}

/// The picture of one key.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyCap;

impl Control for KeyCap {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        cap_size(&view.name, cx)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let state = if cx.mood().on_selection {
            State::Selected
        } else {
            State::Rest
        };
        let name = cx.view().name.clone();
        draw_cap(&name, cx.inner(), state, cx);
    }
}

/// Keys as small pictures, as in menus and Settings: `key_caps("Super+B")`. `between` stands between them, such as `+`.
#[track_caller]
pub fn key_caps(keys: &str, between: &str) -> View {
    let mut caps: Vec<View> = Vec::new();
    for name in keys.split('+') {
        if !caps.is_empty() && !between.is_empty() {
            caps.push(crate::text(between));
        }
        caps.push(View::of("", Kit::Label, KeyCap).name(name.trim()));
    }
    let mut view = crate::row(caps)
        .gap(if between.is_empty() { 2.0 } else { 4.0 })
        .name(keys);
    view.lay.flow = Some(Flow::Row);
    view
}
