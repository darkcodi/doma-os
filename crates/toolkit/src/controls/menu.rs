//! Menu bars, the lines of a menu, and small pictures of keys.

use accesskit::Role as Kit;

use crate::{
    app::{Menu, MenuItem, MenuKind},
    control::{Control, Input, InputCx, MeasureCx, MenuPlace, Space},
    controls::{image::whole_in, signs},
    draw::DrawCx,
    event::{Key, MouseButton},
    geometry::{Point, Rect, Size},
    look::{IconState, Light, Look, Paint, Part, Type},
    style::{Align, Lay, Len},
    text::TextSpec,
    view::{Scroll, View},
};

/// A menu bar. The shortcuts of its items work while the menus are closed.
///
/// ```
/// use doma_toolkit::{Menu, MenuItem, menu_bar};
/// menu_bar([
///     Menu::new("explorer.menu.file", "File", [
///         MenuItem::new("explorer.new-folder", "New folder").keys("Alt+N"),
///         MenuItem::line(),
///         MenuItem::new("explorer.close", "Close").keys("Alt+W"),
///     ]),
///     Menu::help("explorer"),
/// ]);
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
        Lay {
            height: Some(Len::Px(sizes.bar)),
            padding: [Some(Len::Px(sizes.bar_top)), None, None, None],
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
            padding: [None, side, None, side],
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
        let (rect, inner) = (cx.rect(), cx.inner());
        let y = cx.middle(rect, &name);
        cx.text(&name, Point::new(inner.x, y));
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

/// An open menu as a view. `list` is the one below a drop-down.
pub(crate) fn menu_view(items: &[MenuItem], hot: Option<usize>, list: bool, look: &Look) -> View {
    let sizes = &look.size.menu;
    // In a menu where everything has an icon, such as the apps, the lines are a little higher.
    let icons = items.iter().any(MenuItem::has_icon)
        && items.iter().all(|item| {
            (list || item.checked.is_none()) && (item.kind != MenuKind::Item || item.has_icon())
        });
    let lines = items.iter().enumerate().map(|(at, item)| {
        let role = match (item.kind, item.checked) {
            (MenuKind::Item, None) => Kit::MenuItem.into(),
            (MenuKind::Item, Some(_)) if item.dot => Kit::MenuItemRadio.into(),
            (MenuKind::Item, Some(_)) => Kit::MenuItemCheckBox.into(),
            (MenuKind::Heading | MenuKind::Stripe, _) => Kit::Label.into(),
            (MenuKind::Line, _) => crate::view::Role::None,
        };
        let stripe = item.kind == MenuKind::Stripe;
        let opens = !item.children.is_empty() && !stripe;
        let mut view = View::of(
            item.id.clone(),
            role,
            MenuLine {
                item: MenuItem {
                    children: if stripe {
                        item.children.clone()
                    } else {
                        Vec::new()
                    },
                    ..item.clone()
                },
                opens,
                icons,
                list,
            },
        )
        .name(item.text.clone())
        .disabled(item.disabled)
        .selected(hot == Some(at));
        view.checked = item.checked;
        view.value = item.value.clone();
        view.profile_key = item.profile_key.clone();
        view.expanded = opens.then_some(false);
        view
    });
    let padding = sizes.padding;
    let left = if items.iter().any(|item| item.kind == MenuKind::Stripe) {
        padding + sizes.stripe + sizes.stripe_gap
    } else {
        padding
    };
    let mut menu = crate::column(lines).role(Kit::Menu);
    menu = if list {
        let most = look.size.field.rows * look.size.field.row + 2.0;
        menu.surface(Part::DropList).padding(1.0).max_height(most)
    } else {
        menu.surface(Part::Menu)
            .paddings(padding, padding, padding, left)
            .min_width(sizes.min_width)
    };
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
    /// One of the choices of a drop-down.
    pub list: bool,
}

impl MenuLine {
    /// The room for a tick or an icon, and where in it the icon begins.
    fn mark(&self, look: &Look) -> (f32, f32) {
        let sizes = &look.size.menu;
        if self.list {
            let side = look.size.field.row_padding;
            let icon = look.size.icon_small + look.size.field.icon_gap;
            (side + if self.icons { icon } else { 0.0 }, side)
        } else if self.item.big {
            (sizes.big_mark, sizes.big_icon_left)
        } else if self.icons {
            (sizes.app_mark, sizes.app_icon_left)
        } else {
            (sizes.mark, sizes.icon_left)
        }
    }

    fn style(&self, plain: Type) -> Type {
        if self.item.bold {
            Type::ControlStrong
        } else {
            plain
        }
    }
}

impl Control for MenuLine {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.menu;
        let px = |length: f32| Some(Len::Px(length));
        let mut lay = Lay {
            shrink: Some(0.0),
            ..Lay::default()
        };
        match self.item.kind {
            MenuKind::Line => {
                lay.height = px(sizes.separator);
                let side = px(sizes.separator_side);
                lay.margin = [None, side, None, side];
            }
            MenuKind::Heading => {
                let [down, across] = sizes.heading;
                lay.padding = [down, across, down, across].map(px);
            }
            MenuKind::Stripe => {
                lay.width = px(sizes.stripe);
                // Counted from the inside of the edge.
                let edge = Len::Px(sizes.padding - 2.0);
                lay.place = Some([edge, edge, Len::Auto, edge]);
            }
            MenuKind::Item if self.item.big => {
                lay.height = px(sizes.big_item);
                lay.min_width = px(sizes.big_width);
            }
            MenuKind::Item if self.list && self.icons => lay.height = px(look.size.row),
            MenuKind::Item if self.list => lay.height = px(look.size.field.row),
            MenuKind::Item if self.icons => lay.height = px(sizes.app_item),
            MenuKind::Item => lay.height = px(sizes.item),
        }
        lay
    }

    fn surface(&self, _: &View) -> Option<Part> {
        match self.item.kind {
            MenuKind::Item => Some(Part::MenuItem),
            MenuKind::Stripe => Some(Part::MenuStripe),
            _ => None,
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let sizes = &cx.look.size.menu;
        let style = match self.item.kind {
            MenuKind::Line | MenuKind::Stripe => return Size::ZERO,
            MenuKind::Heading => {
                return cx
                    .text(&TextSpec::new(view.name.as_str(), Type::Body))
                    .size();
            }
            MenuKind::Item => self.style(cx.text_style()),
        };
        let words = cx.text(&TextSpec::new(view.name.as_str(), style)).size();
        let mut width = cx.px(self.mark(cx.look).0) + words.width;
        if self.list {
            // A line of text is higher than the row, but nothing of it is there to scroll to.
            return Size::new(width + cx.px(cx.look.size.field.row_padding), 0);
        }
        if !self.item.signs.is_empty() {
            let signs = self.item.signs.len() as f32 * sizes.sign;
            width += cx.px(sizes.keys_gap) + cx.px(signs) + cx.px(sizes.sign_right);
            return Size::new(width, words.height);
        }
        if let Some(keys) = &self.item.keys {
            let keys = keys_text(&keys.names());
            let keys = cx.text(&TextSpec::new(keys.as_str(), cx.text_style()));
            width += cx.px(sizes.keys_gap) + keys.size().width + cx.px(sizes.keys_right);
        } else if !self.opens && !self.item.big {
            width += cx.px(sizes.keys_gap) + cx.px(sizes.keys_right);
        } else if self.opens && self.icons {
            // The name of a folder doesn't touch its arrow.
            width += cx.px(sizes.arrow);
        }
        width += cx.px(sizes.arrow) + cx.px(sizes.right);
        Size::new(width, words.height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let sizes = &look.size.menu;
        let rect = cx.rect();
        match self.item.kind {
            MenuKind::Line => {
                let line = cx.px(1.0);
                let y = rect.y + cx.px(sizes.separator_line);
                let (dark, light) = (cx.color(Paint::Shadow), cx.color(Paint::Light));
                cx.fill(Rect::new(rect.x, y, rect.width, line), dark);
                cx.fill(Rect::new(rect.x, y + line, rect.width, line), light);
                return;
            }
            MenuKind::Heading => {
                let words = cx.lay_out_as(&TextSpec::new(self.item.text.as_str(), Type::Body));
                let soft = cx.color(Paint::InkSoft);
                cx.text_in(&words, cx.inner().origin(), soft);
                return;
            }
            MenuKind::Stripe => {
                let version = self.item.children.first().map(|item| item.text.as_str());
                cx.upwards(&self.item.text, version.unwrap_or_default());
                return;
            }
            MenuKind::Item => {}
        }
        let ink = cx.ink();
        let (mark, icon_left) = self.mark(look);
        if self.item.has_icon() {
            let size = if self.item.big {
                look.size.icon
            } else {
                look.size.icon_small
            };
            let place = Rect::new(rect.x + cx.px(icon_left), rect.y, cx.px(size), rect.height);
            if let Some(picture) = &self.item.picture {
                let place = place.centered(Size::new(place.width, place.width));
                cx.picture(picture.clone(), whole_in(picture, place));
            } else if let Some(name) = &self.item.icon {
                cx.icon(name, size, IconState::default(), place);
            }
        } else if self.item.checked == Some(true) && !self.list {
            let sign = if self.item.dot {
                signs::DOT
            } else {
                signs::TICK
            };
            let at = Point::new(
                rect.x + cx.px(sizes.mark_left),
                rect.y + cx.px(sizes.mark_top),
            );
            cx.pixels(sign, at, ink);
        }
        let style = self.style(cx.text_style());
        let words = cx.lay_out_as(&TextSpec::new(self.item.text.as_str(), style));
        let y = cx.middle(rect, &words);
        cx.text(&words, Point::new(rect.x + cx.px(mark), y));
        for (at, sign) in self.item.signs.iter().rev().enumerate() {
            let right = rect.right() - cx.px(sizes.sign_right) - cx.px(at as f32 * sizes.sign);
            let place = Rect::new(
                right - cx.px(sizes.sign),
                rect.y,
                cx.px(sizes.sign),
                rect.height,
            );
            if let Some(sign) = sign {
                let light = if cx.mood().selected {
                    Light::OnSelection
                } else {
                    Light::Normal
                };
                let state = IconState {
                    light,
                    ..IconState::default()
                };
                cx.icon(sign, look.size.icon_small, state, place);
            }
        }
        let arrow = rect.right() - cx.px(sizes.right) - cx.px(sizes.arrow);
        if let Some(keys) = &self.item.keys {
            // They stand below each other, so their room begins where the widest of the menu begins. That is only known
            // to the menu, and right-aligned they look the same in most.
            let keys = cx.lay_out(&keys_text(&keys.names()));
            let x = arrow - cx.px(sizes.keys_right) - keys.size().width;
            cx.text(&keys, Point::new(x, y));
        }
        if self.opens {
            let (_, high) = signs::size(signs::RIGHT);
            let at = Point::new(
                arrow + cx.px(sizes.arrow_left),
                rect.y + (rect.height - cx.px(high) + i32::from(self.item.big)).div_euclid(2),
            );
            cx.pixels(signs::RIGHT, at, ink);
        }
    }

    fn interactive(&self) -> bool {
        self.item.kind == MenuKind::Item
    }
}

/// Keys as a menu writes them: `Alt+F4`.
fn keys_text(names: &[String]) -> String {
    names.join("+")
}

/// Keys as words, as in menus and Control Panel: `key_caps("Super+B")`. `between` stands between them, such as ` + `.
#[track_caller]
pub fn key_caps(keys: &str, between: &str) -> View {
    let between = if between.is_empty() { "+" } else { between };
    let names: Vec<&str> = keys.split('+').map(str::trim).collect();
    crate::text(names.join(between)).name(keys)
}
