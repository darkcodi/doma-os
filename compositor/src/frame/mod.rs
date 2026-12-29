//! The frame of a window, its title and the three buttons, and everything that a press on them does.
//!
//! ```no_run
//! # fn frames(state: &mut doma_compositor::state::State) -> Result<(), doma_compositor::frame::Missing> {
//! let place = doma_look::LookPlace::find();
//! state.set_decor(Box::new(doma_compositor::frame::Frames::new(&place)?));
//! # Ok(())
//! # }
//! ```
//!
//! - Each window stands alone: an edge, and a title with an icon, the words, and the buttons that minimize, maximize and close.
//!   A dialog can only be closed. A maximized window has a title and no edges.
//! - Colors and sizes come from `crates/look`, letters and pictures from the drawing code of the toolkit.
//! - Edges are painted once for all windows, see `edges`. A title is painted when something in it changes or it gets another
//!   width. Moving a window paints nothing.
//! - Dragging the title moves the window, a double-click on it maximizes, and one on the icon closes. A click on the icon and
//!   a right-click on the title open the menu of the window.
//! - A button does its work when it is let go, unless the pointer has left it.
//! - The title of somebody else's desktop is plum, see [`Dress::preview`].
//! - The controls are `window.<app>.title`, `.icon`, `.minimize`, `.maximize`, `.close` and `.resize`.

mod bar;
mod edges;
mod icons;
pub mod menu;
mod outline;
mod pen;
mod style;
pub mod switch;

use std::{collections::HashMap, sync::Arc};

use doma_look::{Color, LookPlace};
use doma_screens::protocol::Node;
use doma_toolkit::{MissingFont, px};
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    utils::{Point, Rectangle},
};

use self::{
    bar::{Button, Buttons, Title, icon_area},
    edges::{Edges, insets},
    icons::{Icons, News},
    menu::Menu,
    outline::Outline,
    pen::Pen,
    style::Style,
    switch::{Entry, SwitchBox},
};
use crate::{
    decor::{Act, Answer, Decor, Fill, Paint, Pointer, Spot, habits},
    seat::{LEFT, RIGHT},
    wm::{self, Frame, Insets, Part, Rect, Size, WindowId},
};

pub use crate::decor::Dress;

/// Something that comes with Doma isn't there.
#[derive(Debug, thiserror::Error)]
#[error("Windows can't have frames. {0}")]
pub struct Missing(#[from] MissingFont);

/// So many scales are remembered for each title: those of the displays it can be on, and one for a picture of the window.
const SCALES: usize = 4;

/// The frames of all windows.
pub struct Frames {
    place: LookPlace,
    style: Style,
    pen: Pen,
    /// See [`Frames::with_news`].
    news: Option<News>,
    icons: Icons,
    windows: HashMap<WindowId, Kept>,
    edges: HashMap<u32, Edges>,
    buttons: HashMap<(How, u32), MemoryRenderBuffer>,
    /// The button that is held down, and whether the pointer is still on it.
    held: Option<(WindowId, Button, bool)>,
    /// The box of `Alt+Tab` that was painted last, by scale, and the large icons in it.
    switches: Vec<(SwitchBox, f32, MemoryRenderBuffer)>,
    large: Icons,
    /// Pictures of the menu that was open last, by scale.
    menus: Vec<(Menu, f32, MemoryRenderBuffer)>,
    strips: Vec<(String, String, i32, f32, MemoryRenderBuffer)>,
    /// The outline that was shown last, by scale.
    outlines: Vec<Outline>,
}

/// Everything that a picture of the buttons depends on.
type How = (bool, bool, bool, Option<Button>);

/// What there is for one window.
struct Kept {
    /// Behind the content, so that nothing shines through what an app leaves empty.
    ground: Fill,
    titles: Vec<Painted>,
}

struct Painted {
    title: Title,
    scale: f32,
    picture: MemoryRenderBuffer,
}

fn buttons(dress: &Dress) -> Buttons {
    Buttons {
        dialog: dress.dialog,
        maximized: dress.maximized,
        fixed: !dress.can_maximize,
    }
}

impl Frames {
    /// With the look from this place. Fails if a font of it isn't there.
    pub fn new(place: &LookPlace) -> Result<Frames, Missing> {
        let (look, problem) = place.load();
        if let Some(problem) = problem {
            tracing::warn!("{problem}");
        }
        Ok(Frames {
            icons: Icons::new(place, &look, look.size.icon_small, None),
            large: Icons::new(place, &look, look.size.icon, None),
            news: None,
            pen: Pen::new(place, look.clone())?,
            style: Style::new(look),
            place: place.clone(),
            windows: HashMap::new(),
            edges: HashMap::new(),
            buttons: HashMap::new(),
            held: None,
            menus: Vec::new(),
            strips: Vec::new(),
            outlines: Vec::new(),
            switches: Vec::new(),
        })
    }

    /// Icons are read on another thread, and `news` is called when one comes later than its title. Without this, the first picture
    /// of a title waits for the drive.
    pub fn with_news(mut self, news: News) -> Frames {
        self.icons.news = Some(news.clone());
        self.large.news = Some(news.clone());
        self.news = Some(news);
        self
    }

    /// How many pictures of titles and buttons were painted so far. It stays the same while windows only move.
    pub fn painted(&self) -> u64 {
        self.pen.painted
    }

    /// The title of a window with content of this width.
    fn title_area(&self, width: i32) -> Rect {
        let height = self.style.size.title + self.style.size.below;
        Rect::new(0, -height, width, height)
    }

    fn button_at(&self, dress: &Dress, spot: Spot) -> Option<Button> {
        let title = self.title_area(dress.size.width);
        let at = wm::Point::floor(spot.at.x, spot.at.y).minus(title.origin());
        (spot.part == Part::Title)
            .then(|| buttons(dress).at(title.width, at, &self.style.size))
            .flatten()
    }

    fn on_icon(&self, dress: &Dress, spot: Spot) -> bool {
        let title = self.title_area(dress.size.width);
        let at = wm::Point::floor(spot.at.x, spot.at.y).minus(title.origin());
        spot.part == Part::Title && !dress.dialog && icon_area(&self.style.size).contains(at)
    }

    fn paint_title(&mut self, dress: &Dress, scale: f32) -> Option<MemoryRenderBuffer> {
        let title = Title {
            text: dress.title.clone(),
            icon: (!dress.dialog).then(|| self.icons.of(&dress.app, dress.icon.as_deref(), scale)),
            front: dress.front,
            preview: dress.preview,
            width: dress.size.width,
            buttons: buttons(dress).width(&self.style.size),
        };
        let known = &mut self.windows.get_mut(&dress.window)?.titles;
        let at = known.iter().position(|painted| painted.scale == scale);
        if let Some(at) = at
            && known[at].title == title
        {
            return Some(known[at].picture.clone());
        }
        // Between two pixels, a window can be one pixel wider than elsewhere.
        let width = px(title.width as f32, scale) + 1;
        let size = doma_toolkit::Size::new(width, insets(&self.style.size, true, scale).top);
        let ops = title.draw(width, &self.style, scale, &mut self.pen);
        let picture = self.pen.paint(size, ops);
        if let Some(at) = at {
            known.remove(at);
        } else if known.len() >= SCALES {
            known.remove(0);
        }
        known.push(Painted {
            title,
            scale,
            picture: picture.clone(),
        });
        Some(picture)
    }

    /// The buttons keep to the right end of the title, however its width is rounded.
    fn paint_buttons(&mut self, dress: &Dress, scale: f32) -> Paint {
        let buttons = buttons(dress);
        let pressed = self
            .held
            .filter(|(window, _, over)| *window == dress.window && *over)
            .map(|(_, button, _)| button);
        let how = (buttons.dialog, buttons.maximized, buttons.fixed, pressed);
        let (style, pen) = (&self.style, &mut self.pen);
        let size = &style.size;
        let picture = self
            .buttons
            .entry((how, scale.to_bits()))
            .or_insert_with(|| {
                let (size, ops) = buttons.draw(pressed, style, scale);
                pen.paint(size, ops)
            })
            .clone();
        let title = insets(size, true, scale).top;
        let height = px(size.title as f32, scale);
        let width = (buttons.width(size) as f32 * scale).round() as i32;
        let end = Point::new(dress.size.width, 0);
        Paint::Edge {
            from: end,
            to: end,
            beyond: Insets::new(width, title, 0, height - title),
            picture,
            skip: Point::default(),
        }
    }
}

impl Decor for Frames {
    fn sharing_look(&self) -> &doma_look::Look {
        &self.style.look
    }

    fn paint_sharing(
        &mut self,
        label: &str,
        stop: &str,
        width: i32,
        scale: f64,
    ) -> Option<MemoryRenderBuffer> {
        use doma_look::{Paint as Ink, Part as Surface, State, Type};
        use doma_toolkit::{Op, Point, Rect as Area, TextSpec, surface};
        let scale = scale as f32;
        if let Some((.., picture)) = self
            .strips
            .iter()
            .find(|(a, b, w, s, _)| a == label && b == stop && *w == width && *s == scale)
        {
            return Some(picture.clone());
        }
        let look = &self.style.look;
        let sizes = &look.size.sharing;
        let edge = |n: i32| px(n as f32, scale);
        let size = doma_toolkit::Size::new(edge(width), px(sizes.height, scale));
        let whole = Area::from_size(size);
        let mut ops = vec![Op::Fill {
            rect: whole,
            color: look.color(Ink::Sharing),
        }];
        let button = crate::sharing::stop_rect(
            Rect::new(0, 0, width, sizes.height as i32),
            stop != "Stop sharing",
            sizes,
            look.size.control,
        );
        let button = Area::from_edges(
            edge(button.x),
            edge(button.y),
            edge(button.right()),
            edge(button.bottom()),
        );
        surface(
            look.surface(Surface::Button, State::Rest),
            button,
            scale,
            &mut ops,
        );
        let gap = px(sizes.side, scale);
        let text = self.pen.text(
            &TextSpec::new(label, Type::ControlStrong).within((button.x - 2 * gap).max(0)),
            scale,
        );
        ops.push(Op::Text {
            at: Point::new(gap, (size.height - text.size().height) / 2),
            ink: look.color(Ink::Light),
            text,
            tones: vec![],
        });
        let text = self.pen.text(
            &TextSpec::new(stop, Type::Control).within(button.width),
            scale,
        );
        ops.push(Op::Text {
            at: Point::new(
                button.x + (button.width - text.size().width) / 2,
                (size.height - text.size().height) / 2,
            ),
            ink: look.color(Ink::Ink),
            text,
            tones: vec![],
        });
        let picture = self.pen.paint(size, ops);
        if self.strips.len() >= 32 {
            self.strips.remove(0);
        }
        self.strips
            .push((label.into(), stop.into(), width, scale, picture.clone()));
        Some(picture)
    }
    fn frames(&self) -> wm::Frames {
        let size = &self.style.size;
        let around = insets(size, false, 1.0);
        let frame = |maximized: bool| Frame {
            border: insets(size, maximized, 1.0),
            title: size.title + size.below,
            margin: size.margin,
            corner: size.corner,
            smallest: Size::new(
                size.smallest.0 - around.left - around.right,
                size.smallest.1 - around.top - around.bottom,
            ),
        };
        wm::Frames {
            normal: frame(false),
            maximized: frame(true),
        }
    }

    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let scale = scale as f32;
        let size = dress.size;
        self.windows.entry(dress.window).or_insert_with(|| {
            let icons = [&mut self.icons, &mut self.large];
            if icons
                .map(|icons| icons.look_again(&dress.app))
                .contains(&true)
            {
                self.switches.clear();
            }
            Kept {
                ground: Fill::new(Rectangle::default(), [0.0; 4]),
                titles: Vec::new(),
            }
        });
        let Some(title) = self.paint_title(dress, scale) else {
            return Vec::new();
        };
        let mut paints = vec![self.paint_buttons(dress, scale)];
        paints.push(Paint::Edge {
            from: Point::default(),
            to: Point::new(size.width, 0),
            beyond: Insets::new(0, insets(&self.style.size, true, scale).top, 0, 0),
            picture: title,
            skip: Point::default(),
        });
        if let Some(kept) = self.windows.get_mut(&dress.window) {
            let area = Rectangle::from_size((size.width, size.height).into());
            kept.ground
                .set(area, color(self.style.color(doma_look::Paint::Face)));
            paints.push(Paint::Fill(kept.ground.clone()));
        }
        if !dress.maximized {
            let style = &self.style;
            self.edges
                .entry(scale.to_bits())
                .or_insert_with(|| Edges::new(style, scale))
                .around(size, &mut paints);
        }
        paints
    }

    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        let before = self.held;
        let window = spot.window;
        let at = self.button_at(dress, spot);
        let mut answer = Answer::default();
        match event {
            Pointer::Leave => self.held = None,
            Pointer::Move => {
                if let Some((_, button, over)) = &mut self.held {
                    *over = at == Some(*button);
                } else {
                    answer = habits(spot, event);
                }
            }
            Pointer::Press { button: LEFT, .. } if at.is_some() => {
                let can = at.filter(|button| !buttons(dress).is_off(*button));
                self.held = can.map(|button| (window, button, true));
                answer.acts = vec![Act::Activate(window)];
            }
            Pointer::Press {
                button: LEFT,
                count,
            } if self.on_icon(dress, spot) => {
                answer.acts = vec![Act::Activate(window)];
                answer.acts.push(match count {
                    2 => Act::Close(window),
                    _ => Act::Menu(window),
                });
            }
            Pointer::Press { button, count } => {
                answer = habits(spot, event);
                if spot.part == Part::Title && button == LEFT && count == 2 && dress.can_maximize {
                    answer.acts = vec![Act::Activate(window), Act::Maximize(window)];
                }
            }
            Pointer::Release { button: LEFT } => {
                if let Some((window, button, true)) = self.held.take()
                    && at == Some(button)
                {
                    answer.acts.push(match button {
                        Button::Close => Act::Close(window),
                        Button::Maximize => Act::Maximize(window),
                        Button::Minimize => Act::Minimize(window),
                    });
                }
            }
            Pointer::Release { button: RIGHT } if spot.part == Part::Title => {
                answer.acts.push(Act::Menu(window));
            }
            Pointer::Release { .. } => {}
        }
        answer.repaint |= before != self.held;
        answer
    }

    fn paint_outline(&mut self, size: Size, scale: f64) -> Vec<Paint> {
        let scale = scale as f32;
        self.outlines.retain(|known| known.size == size);
        let known = self.outlines.iter().find(|known| known.scale == scale);
        if let Some(known) = known {
            return known.paint();
        }
        let fresh = Outline::new(&self.style, size, scale);
        let paints = fresh.paint();
        self.outlines.push(fresh);
        paints
    }

    fn controls(&self, dress: &Dress) -> Vec<Node> {
        let named = |what: &str| match &*dress.app {
            "" => format!("window.{what}"),
            app => format!("window.{app}.{what}"),
        };
        let bounds = |area: Rect| doma_screens::protocol::Rect {
            x: f64::from(area.x),
            y: f64::from(area.y),
            width: f64::from(area.width),
            height: f64::from(area.height),
        };
        let click = || vec!["click".to_owned()];
        let area = self.title_area(dress.size.width);
        let mut controls = vec![Node {
            id: named("title"),
            role: "title".into(),
            name: dress.title.to_string(),
            value: Some(dress.label.clone()).filter(|label| !label.is_empty()),
            bounds: bounds(area),
            selected: dress.front,
            actions: click(),
            ..Node::default()
        }];
        let mut button = |id: &str, name: &str, area: Rect, disabled: bool| {
            controls.push(Node {
                id: named(id),
                role: "button".into(),
                name: name.into(),
                bounds: bounds(area),
                disabled,
                actions: if disabled { Vec::new() } else { click() },
                ..Node::default()
            });
        };
        if !dress.dialog {
            let icon = icon_area(&self.style.size).moved(area.origin());
            button("icon", "Window menu", icon, false);
        }
        let row = buttons(dress);
        for (which, _) in row.all(&self.style.size) {
            let (id, name) = match which {
                Button::Minimize => ("minimize", "Minimize"),
                Button::Maximize if row.maximized => ("maximize", "Restore"),
                Button::Maximize => ("maximize", "Maximize"),
                Button::Close => ("close", "Close"),
            };
            if let Some(at) = row.area(which, area.width, &self.style.size) {
                button(id, name, at.moved(area.origin()), row.is_off(which));
            }
        }
        if dress.can_resize && !dress.maximized {
            let (size, side) = (dress.size, self.style.size.frame);
            controls.push(Node {
                id: named("resize"),
                role: "splitter".into(),
                name: "Resize".into(),
                bounds: bounds(Rect::new(size.width, size.height, side, side)),
                ..Node::default()
            });
        }
        controls
    }

    fn menu(
        &mut self,
        dress: &Dress,
        minimized: bool,
        pinned: Option<bool>,
        properties: bool,
    ) -> Option<Menu> {
        Some(Menu::new(
            dress,
            minimized,
            pinned,
            properties,
            &self.style,
            &mut self.pen,
        ))
    }

    fn paint_menu(&mut self, menu: &Menu, scale: f64) -> Option<MemoryRenderBuffer> {
        let scale = scale as f32;
        let known = self.menus.iter().find(|(shown, at, _)| {
            *at == scale && (&shown.lines, shown.hot) == (&menu.lines, menu.hot)
        });
        if let Some((_, _, picture)) = known {
            return Some(picture.clone());
        }
        let (size, ops) = menu.draw(&self.style, scale, &mut self.pen);
        let picture = self.pen.paint(size, ops);
        if self.menus.len() >= SCALES {
            self.menus.remove(0);
        }
        self.menus.push((menu.clone(), scale, picture.clone()));
        Some(picture)
    }

    fn switch_box(&mut self, entries: Vec<Entry>, at: usize) -> Option<SwitchBox> {
        Some(SwitchBox::new(entries, at, &self.style))
    }

    fn paint_switch(&mut self, shown: &SwitchBox, scale: f64) -> Option<MemoryRenderBuffer> {
        let scale = scale as f32;
        let known = self.switches.iter().find(|(before, at, _)| {
            *at == scale && (&before.entries, before.at) == (&shown.entries, shown.at)
        });
        if let Some((_, _, picture)) = known {
            return Some(picture.clone());
        }
        let (size, ops) = shown.draw(&self.style, &mut self.large, scale, &mut self.pen);
        let picture = self.pen.paint(size, ops);
        // Two displays can have two scales.
        if self.switches.len() >= 2 {
            self.switches.remove(0);
        }
        // One of its icons may still come.
        if !self.large.is_waiting() {
            self.switches.push((shown.clone(), scale, picture.clone()));
        }
        Some(picture)
    }

    fn forget(&mut self, window: WindowId) {
        self.windows.remove(&window);
        // Perhaps the pointer was on one of its buttons. Nobody will say that it has left.
        self.held = None;
    }

    fn reload(&mut self) {
        let fresh = self.place.read().map_err(|problem| problem.to_string());
        let fresh = fresh.map(Arc::new).and_then(|look| {
            let pen = Pen::new(&self.place, look.clone()).map_err(|problem| problem.to_string());
            Ok((look, pen?))
        });
        match fresh {
            Ok((look, pen)) => {
                let painted = self.pen.painted;
                self.icons =
                    Icons::new(&self.place, &look, look.size.icon_small, self.news.clone());
                self.large = Icons::new(&self.place, &look, look.size.icon, self.news.clone());
                self.style = Style::new(look);
                self.pen = pen;
                self.pen.painted = painted;
                self.windows
                    .values_mut()
                    .for_each(|kept| kept.titles.clear());
                self.edges.clear();
                self.buttons.clear();
                self.menus.clear();
                self.strips.clear();
                self.outlines.clear();
                self.switches.clear();
            }
            Err(problem) => tracing::warn!("Frames stay as they are. {problem}"),
        }
    }
}

fn color(color: Color) -> [f32; 4] {
    [color.r, color.g, color.b, color.a].map(|part| f32::from(part) / 255.0)
}
