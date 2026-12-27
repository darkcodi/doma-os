//! The bars of a window: tools, the address, and the status at the bottom.

use std::rc::Rc;

use accesskit::Role as Kit;

use super::{icon, signs, text};
use crate::{
    app::Menu,
    control::{Control, Input, InputCx, MeasureCx, MenuPlace, Refusal, Space, click},
    draw::DrawCx,
    event::{Key, MouseButton, What},
    geometry::{Point, Rect, Size},
    look::{IconState, Look, Paint, Part, State},
    review::Flaw,
    style::{Align, Lay, Len},
    text::TextSpec,
    text_input::text_field,
    view::{View, Words},
};

/// The tools of a window, below its menu bar, with a line above and a grip at the left. They are one stop for `Tab`:
/// left and right go from one to the next.
///
/// ```
/// use doma_toolkit::{tool, tool_bar, tool_line};
/// tool_bar([
///     tool("explorer.back", "back").words("Back").with_drop(),
///     tool("explorer.up", "up").tip("Up"),
///     tool_line(),
///     tool("explorer.folders", "folders").words("Folders").on(true),
///     tool("explorer.undo", "undo").tip("Undo").disabled(true),
/// ]);
/// ```
#[track_caller]
pub fn tool_bar(tools: impl IntoIterator<Item = View>) -> View {
    let mut bar = crate::row(tools)
        .role(Kit::Toolbar)
        .surface(Part::ToolBar)
        .align(Align::Start);
    bar.control = Some(Rc::new(Band::Tools));
    bar
}

/// One tool: an icon of 16. It tells the app [`What::Activate`]. Give it [`View::words`] or [`View::tip`], because it needs
/// a name.
#[track_caller]
pub fn tool(id: impl Into<String>, icon: impl Into<String>) -> View {
    let tool = Tool {
        icon: icon.into(),
        words: false,
        drop: Drop::None,
    };
    View::of(id, Kit::Button, tool)
}

/// The line between two groups of tools.
#[track_caller]
pub fn tool_line() -> View {
    View {
        control: Some(Rc::new(ToolLine)),
        ..View::new()
    }
}

/// A menu bar with a grip at the left and the logo at the right, as Explorer has it.
///
/// ```
/// use doma_toolkit::{Menu, MenuItem, menu_bar_with_logo};
/// menu_bar_with_logo([
///     Menu::new("explorer.menu.file", "File", [MenuItem::new("explorer.close", "Close").keys("Alt+W")]),
///     Menu::help("explorer"),
/// ]);
/// ```
#[track_caller]
pub fn menu_bar_with_logo(menus: impl IntoIterator<Item = Menu>) -> View {
    let logo = View {
        control: Some(Rc::new(Logo)),
        ..View::new()
    };
    let mut band = crate::row([super::menu_bar(menus).grow(), logo])
        .surface(Part::MenuBar)
        .align(Align::Start);
    band.control = Some(Rc::new(Band::Menus));
    band
}

/// The address row of Explorer: a field with an icon in it, an arrow that opens a list of places, and "Go".
///
/// ```
/// use doma_toolkit::address_bar;
/// address_bar("explorer.address", "home", "/home/ana");
/// ```
///
/// The field has this ID and works as every [`text_field`]: `What::Change` while one types, `What::Submit` for `Return`.
/// `<id>.go` is the tool "Go" ([`What::Activate`]), and for `<id>.drop` the app is asked what is in the menu, with
/// [`App::menu`](crate::App::menu). For `<id>.guess` it is asked while one types, see [`View::guesses`].
#[track_caller]
pub fn address_bar(
    id: impl Into<String>,
    icon: impl Into<String>,
    address: impl Into<Words>,
) -> View {
    let id = id.into();
    let field = text_field(id.as_str(), address)
        .name("Address")
        .click_selects_all()
        .guesses()
        .grow();
    let field = field_box(Some(icon.into()), field, Some(&format!("{id}.drop")));
    let mut bar = crate::row([
        text("Address").height(21.0).rigid(),
        crate::gap(6.0),
        field.grow(),
        tool_line().height(18.0).margins(1.0, 2.0, 0.0, 4.0),
        tool(format!("{id}.go"), "go")
            .words("Go")
            .margins(-1.0, 0.0, 0.0, 0.0)
            // So it is in the design.
            .on_purpose(Flaw::Crooked),
    ])
    .surface(Part::ToolBar)
    .align(Align::Start);
    bar.control = Some(Rc::new(Band::Address));
    bar
}

/// A field with an icon before its words and, if `drop` is an ID, an arrow behind them that opens a menu:
/// [`App::menu`](crate::App::menu) is asked for that ID. `field` is any field of one line.
///
/// ```
/// use doma_toolkit::{field_box, text_field};
/// field_box(Some("search".into()), text_field("software.find", "").name("Find an app").grow(), None).width(230.0);
/// ```
#[track_caller]
pub fn field_box(picture: Option<String>, field: View, drop: Option<&str>) -> View {
    let field = field
        .surface(Part::Plain)
        .height(17.0)
        .paddings(0.0, 3.0, 0.0, 3.0);
    let picture = picture.map(|name| icon(name, 16.0).margins(1.0, 0.0, 0.0, 2.0));
    let drop = drop.map(|id| View::of(id, Kit::Button, DropButton).name("Show more"));
    let mut whole = crate::row(picture.into_iter().chain([field]).chain(drop))
        .surface(Part::Field)
        .align(Align::Center);
    whole.control = Some(Rc::new(FieldBox));
    whole
}

/// The strip at the bottom of a window. Every part gets a sunken panel of its own: the first takes the room that is left,
/// the others are as wide as they say or need. In the lower right corner is the grip that resizes the window.
///
/// ```
/// use doma_toolkit::{icon, label, row, status_bar, text};
/// status_bar([
///     label("explorer.status", "13 items (4 temporary)"),
///     label("explorer.free", "1.2 TB free").width(104.0),
///     row([icon("computer", 16.0), text("This computer")]).gap(4.0).width(136.0),
/// ]);
/// ```
#[track_caller]
pub fn status_bar(parts: impl IntoIterator<Item = View>) -> View {
    // A gap between parts made sense before each had a panel.
    let is_gap =
        |part: &View| part.control.is_none() && part.children.is_empty() && part.id.is_empty();
    let parts = parts.into_iter().filter(|part| !is_gap(part));
    let parts: Vec<View> = parts.collect();
    let last = parts.len().saturating_sub(1);
    let panels = parts.into_iter().enumerate().map(|(at, mut part)| {
        let (width, min_width) = (part.lay.width.take(), part.lay.min_width.take());
        part.lay.grow = None;
        // A link stands at the top of what it is in, unless told otherwise.
        part.lay.align_self = Some(Align::Center);
        let mut panel = View {
            control: Some(Rc::new(StatusPanel {
                first: at == 0,
                last: at == last,
            })),
            ..View::new()
        }
        .surface(Part::StatusPanel)
        .child(part);
        panel.lay.width = width;
        panel.lay.min_width = min_width;
        panel
    });
    let mut bar = crate::row(panels)
        .role(Kit::Status)
        .surface(Part::StatusBar)
        .align(Align::Stretch);
    bar.control = Some(Rc::new(StatusBar { corner: true }));
    bar
}

impl View {
    /// The words of a [`tool`], beside its icon.
    pub fn words(self, words: impl Into<String>) -> View {
        self.name(words).tool_with(|tool| tool.words = true)
    }

    /// The name of a [`tool`] without words. It shows when the pointer rests on it.
    pub fn tip(self, words: impl Into<String>) -> View {
        let words = words.into();
        self.name(words.as_str()).tooltip(words)
    }

    /// A small arrow beside a [`tool`] opens a menu: [`App::menu`](crate::App::menu) is asked for the ID of the tool. The
    /// rest of the tool does what it always does.
    pub fn with_drop(self) -> View {
        self.tool_with(|tool| tool.drop = Drop::Beside)
    }

    /// The whole [`tool`] opens a menu, such as "Views".
    pub fn only_drop(self) -> View {
        self.tool_with(|tool| tool.drop = Drop::All)
    }

    /// A [`tool`] that stays down while something is on. It tells the app [`What::Activate`], as every tool.
    pub fn on(self, on: bool) -> View {
        self.selected(on).checked(on)
    }

    /// The [`status_bar`] of a window that can't be resized.
    pub fn without_corner(mut self) -> View {
        let is_bar = |control: &Rc<dyn Control>| control.as_any().is::<StatusBar>();
        if self.control.as_ref().is_some_and(is_bar) {
            self.control = Some(Rc::new(StatusBar { corner: false }));
        }
        self
    }

    fn tool_with(mut self, change: impl FnOnce(&mut Tool)) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Tool>());
        if let Some(own) = own {
            let mut tool = own.clone();
            change(&mut tool);
            self.control = Some(Rc::new(tool));
        }
        self
    }
}

/// A bar with a grip.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Band {
    Menus,
    Tools,
    Address,
}

impl Control for Band {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.tool;
        let px = |length: f32| Some(Len::Px(length));
        let (height, above, below) = match self {
            Band::Menus => (look.size.menu.bar, 0.0, 0.0),
            Band::Tools => (sizes.bar, sizes.line + sizes.top, 0.0),
            Band::Address => (sizes.address, sizes.line + sizes.top, 2.0),
        };
        Lay {
            height: px(height),
            padding: [px(above), None, None, px(sizes.grip_room)],
            margin: [None, None, px(below), None],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.tool;
        let rect = cx.rect();
        let line = match self {
            Band::Menus => 0,
            _ => cx.px(sizes.line),
        };
        let inset = cx.px(sizes.grip_inset);
        let grip = Rect::from_edges(
            rect.x + cx.px(sizes.grip_left),
            rect.y + line + inset,
            rect.x + cx.px(sizes.grip_left) + cx.px(sizes.grip),
            rect.bottom() - inset,
        );
        cx.surface_as(Part::Grip, State::Rest, grip);
    }

    fn focusable(&self) -> bool {
        false
    }
}

#[derive(Debug, PartialEq)]
struct Logo;

impl Control for Logo {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [width, height] = look.size.menu.emblem;
        Lay {
            width: Some(Len::Px(width)),
            height: Some(Len::Px(height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Emblem)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let size = cx.look.size.icon_small;
        let place = cx.inner();
        let place = Rect::new(place.x + cx.px(11.0), place.y, cx.px(size), place.height);
        cx.icon("doma", size, IconState::default(), place);
    }
}

#[derive(Debug, PartialEq)]
struct ToolLine;

impl Control for ToolLine {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.tool;
        let side = Some(Len::Px(sizes.separator_side));
        Lay {
            width: Some(Len::Px(2.0)),
            height: Some(Len::Px(sizes.separator)),
            margin: [Some(Len::Px(1.0)), side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::SeparatorDown)
    }
}

/// Whether there is an arrow beside a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drop {
    None,
    /// The arrow opens a menu, and the rest is a button.
    Beside,
    All,
}

/// Made with [`tool`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    icon: String,
    words: bool,
    drop: Drop,
}

impl Tool {
    /// How wide the arrow is with its margins.
    fn arrow(&self, look: &Look) -> f32 {
        let sizes = &look.size.tool;
        if self.drop == Drop::None {
            0.0
        } else {
            sizes.drop_left + sizes.drop + sizes.drop_right
        }
    }

    fn opens_at(&self, at: Point, cx: &InputCx) -> bool {
        match self.drop {
            Drop::None => false,
            Drop::All => true,
            Drop::Beside => {
                let look = cx.look();
                at.x >= cx.rect().width - cx.px(self.arrow(look) + look.size.tool.padding)
            }
        }
    }

    fn open(cx: &mut InputCx) {
        let size = cx.rect().size();
        cx.open_own_menu(MenuPlace::Below(Rect::from_size(size)));
    }
}

impl Control for Tool {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.tool;
        let side = Some(Len::Px(sizes.padding));
        Lay {
            height: Some(Len::Px(sizes.height)),
            padding: [None, side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Tool)
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let sizes = &cx.look.size.tool;
        let mut width = cx.px(cx.look.size.icon_small) + cx.px(self.arrow(cx.look));
        if self.words {
            let words = cx.text(&TextSpec::new(view.name.as_str(), cx.text_style()));
            width += cx.px(sizes.gap) + words.size().width + cx.px(sizes.words_right);
        }
        Size::new(width, cx.px(cx.look.size.icon_small))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.tool;
        let (rect, small) = (cx.rect(), cx.look.size.icon_small);
        let mut x = cx.inner().x;
        let place = Rect::new(x, rect.y, cx.px(small), rect.height);
        cx.icon(&self.icon, small, IconState::default(), place);
        x += cx.px(small);
        if self.words {
            let name = cx.view().name.clone();
            let words = cx.lay_out(&name);
            let y = cx.middle(rect, &words);
            cx.text(&words, Point::new(x + cx.px(sizes.gap), y));
        }
        if self.drop != Drop::None {
            let at = Point::new(
                cx.inner().right() - cx.px(sizes.drop + sizes.drop_right),
                rect.y + cx.px(10.0),
            );
            if cx.mood().disabled {
                let (line, light) = (cx.px(1.0), cx.color(Paint::Light));
                cx.pixels(signs::DROP, at.offset(line, line), light);
            }
            let ink = cx.ink();
            cx.pixels(signs::DROP, at, ink);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } if self.opens_at(*at, cx) => {
                if cx.menu_open_at() == Some(cx.id()) {
                    cx.close_menus();
                } else {
                    Tool::open(cx);
                }
                true
            }
            Input::Release { at, .. } if self.opens_at(*at, cx) => true,
            Input::Key(press) if self.drop != Drop::None && press.is(Key::Down) => {
                Tool::open(cx);
                true
            }
            Input::Key(press) if self.drop == Drop::All && press.uses() => {
                Tool::open(cx);
                true
            }
            _ => click(input, cx, |cx| cx.tell(What::Activate)),
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    /// The keyboard stays in what the tools work on.
    fn focus_by_click(&self) -> bool {
        false
    }

    fn describe(&self, node: &mut accesskit::Node) {
        if self.drop != Drop::None {
            node.set_has_popup(accesskit::HasPopup::Menu);
        }
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.drop == Drop::None {
            &[]
        } else {
            &["show-menu"]
        }
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "show-menu" || self.drop == Drop::None {
            return Err(Refusal::unsupported(action));
        }
        Tool::open(cx);
        Ok(())
    }
}

/// The box of a [`field_box`].
#[derive(Debug, PartialEq)]
struct FieldBox;

impl Control for FieldBox {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.field.height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }
}

/// The arrow at the end of a field.
#[derive(Debug, PartialEq)]
pub(crate) struct DropButton;

impl Control for DropButton {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [width, height] = look.size.field.drop;
        Lay {
            width: Some(Len::Px(width)),
            height: Some(Len::Px(height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::DropButton)
    }

    fn draw(&self, cx: &mut DrawCx) {
        draw_drop(cx.rect(), cx);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => {
                if cx.menu_open_at() == Some(cx.id()) {
                    cx.close_menus();
                } else {
                    Tool::open(cx);
                }
                true
            }
            Input::Release { .. } => true,
            _ => click(input, cx, Tool::open),
        }
    }

    fn interactive(&self) -> bool {
        true
    }
}

/// The triangle on the button of a drop-down that fills this place.
pub(crate) fn draw_drop(place: Rect, cx: &mut DrawCx) {
    let ink = cx.ink();
    let at = Point::new(place.x + cx.px(4.0), place.y + cx.px(7.0));
    cx.pixels(signs::DOWN, at, ink);
}

#[derive(Debug, PartialEq)]
struct StatusBar {
    corner: bool,
}

impl Control for StatusBar {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.list;
        Lay {
            height: Some(Len::Px(sizes.status)),
            padding: [Some(Len::Px(sizes.status_top)), None, None, None],
            gap: Some(Len::Px(sizes.status_gap)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if !self.corner || cx.mood().maximized {
            return;
        }
        let (width, height) = signs::size(signs::CORNER);
        let rect = cx.rect();
        let at = Point::new(rect.right() - cx.px(width), rect.bottom() - cx.px(height));
        let ink = cx.ink();
        cx.pixels(signs::CORNER, at, ink);
    }
}

#[derive(Debug, PartialEq)]
struct StatusPanel {
    first: bool,
    /// Its words end before the grip.
    last: bool,
}

impl Control for StatusPanel {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        let sizes = &look.size.list;
        let side = Some(Len::Px(sizes.status_padding));
        Lay {
            flow: Some(crate::Flow::Row),
            align: Some(Align::Center),
            min_width: Some(Len::Px(if self.first { 0.0 } else { sizes.status_min })),
            padding: [
                None,
                if self.last {
                    Some(Len::Px(sizes.status_corner))
                } else {
                    side
                },
                None,
                side,
            ],
            grow: self.first.then_some(1.0),
            shrink: Some(if self.first || view.lay.width.is_none() {
                1.0
            } else {
                0.0
            }),
            ..Lay::default()
        }
    }
}
