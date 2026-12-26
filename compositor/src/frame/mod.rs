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
//! - Each window stands alone: an edge of 4 pixels, a title of 18 with a line below it, an icon, the words, and the buttons
//!   that minimize, maximize and close. A dialog can only be closed. A maximized window has a title and no edges.
//! - Colors come from `crates/look`, letters and pictures from the drawing code of the toolkit.
//! - Edges are painted once for all windows, see `edges`. A title is painted when something in it changes or it gets another
//!   width. Moving a window paints nothing.
//! - Dragging the title moves the window, a double-click on it maximizes, and one on the icon closes. A click on the icon and
//!   a right-click on the title open the menu of the window.
//! - A button does its work when it is let go, unless the pointer has left it.
//! - [`Dress::style`] knows one word: `preview` is somebody else's desktop, and its title is plum.
//! - The controls are `window.<app>.title`, `.icon`, `.minimize`, `.maximize`, `.close` and `.resize`.

mod bar;
mod edges;
mod icons;
mod pen;
mod signs;

use std::{collections::HashMap, sync::Arc};

use doma_look::{Color, Look, LookPlace, Type};
use doma_screens::protocol::Node;
use doma_toolkit::{MissingFont, Op, px};
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    utils::{Point, Rectangle},
};

use self::{
    bar::{BELOW, Button, Buttons, TITLE, Title, icon_area},
    edges::{Edges, FRAME, insets},
    icons::Icons,
    pen::Pen,
};
use crate::{
    decor::{Act, Answer, Decor, Dress, Fill, Paint, Pointer, Spot, habits},
    seat::{LEFT, RIGHT},
    wm::{self, Frame, Insets, Part, Rect, Size, StackId, WindowId},
};

/// Something that comes with Doma isn't there.
#[derive(Debug, thiserror::Error)]
#[error("Windows can't have frames. {0}")]
pub struct Missing(#[from] MissingFont);

/// So many scales are remembered for each title: those of the displays it can be on, and one for a picture of the window.
const SCALES: usize = 4;

/// How far from a corner an edge still takes both sides along.
const CORNER: i32 = 18;

/// Nobody can make the content of a window smaller than this. One that is smaller by itself stays as it is.
const SMALLEST: Size = Size::new(112, 24);

/// The colors of frames.
struct Inks {
    face: Color,
    light: Color,
    shadow: Color,
    sign: Color,
    /// The outer line and the one inside it, each at the top left and at the bottom right.
    window: [(Color, Color); 2],
    dark: Color,
    front: (Color, Color, Color),
    idle: (Color, Color, Color),
    preview: (Color, Color),
}

impl Inks {
    fn new(_look: &Look) -> Inks {
        let rgb =
            |value: u32| Color::new((value >> 16) as u8, (value >> 8) as u8, value as u8, 255);
        let [face, light, shadow, dark] = [0xD4D0C8, 0xFFFFFF, 0x808080, 0x404040].map(rgb);
        Inks {
            face,
            light,
            shadow,
            dark,
            sign: rgb(0),
            window: [(face, dark), (light, shadow)],
            front: (rgb(0x0A246A), rgb(0xA6CAF0), light),
            idle: (rgb(0x808080), rgb(0xC0C0C0), face),
            preview: (rgb(0x5E1A43), rgb(0xC983AE)),
        }
    }

    /// The ground of a title and its words.
    fn title(&self, front: bool, preview: bool) -> (doma_look::Fill, Color) {
        let (from, to, ink) = if front { self.front } else { self.idle };
        let (from, to) = if preview && front {
            self.preview
        } else {
            (from, to)
        };
        (doma_look::Fill::Right(vec![(from, 0.0), (to, 1.0)]), ink)
    }

    fn words(&self, front: bool) -> Type {
        if front { Type::Strong } else { Type::Body }
    }

    /// The box of a button. Pressed, it is a single line.
    fn button(&self, area: doma_toolkit::Rect, line: i32, pressed: bool, ops: &mut Vec<Op>) {
        let mut fill = |rect, color| ops.push(Op::Fill { rect, color });
        if pressed {
            fill(area, self.shadow);
            fill(area.inset(line), self.face);
        } else {
            fill(area, self.dark);
            fill(area.inset_by(0, 0, line, line), self.light);
            fill(area.inset_by(line, line, line, line), self.shadow);
            fill(area.inset_by(line, line, 2 * line, 2 * line), self.face);
        }
    }
}

/// The frames of all windows.
pub struct Frames {
    place: LookPlace,
    inks: Inks,
    pen: Pen,
    icons: Icons,
    windows: HashMap<StackId, Kept>,
    edges: HashMap<u32, Edges>,
    buttons: HashMap<(Look3, u32), MemoryRenderBuffer>,
    /// The button that is held down, and whether the pointer is still on it.
    held: Option<(WindowId, Button, bool)>,
}

/// Everything that a picture of the buttons depends on.
type Look3 = (bool, bool, bool, Option<Button>);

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

const PREVIEW: &str = "preview";

fn buttons(dress: &Dress) -> Buttons {
    Buttons {
        dialog: dress.dialog,
        maximized: dress.stack.zoomed,
        fixed: !dress.stack.resizable,
    }
}

/// The title of a window with content of this width.
fn title_area(width: i32) -> Rect {
    Rect::new(0, -(TITLE + BELOW), width, TITLE + BELOW)
}

impl Frames {
    /// With the look from this place. Fails if a font of it isn't there.
    pub fn new(place: &LookPlace) -> Result<Frames, Missing> {
        let (look, problem) = place.load();
        if let Some(problem) = problem {
            tracing::warn!("{problem}");
        }
        Ok(Frames {
            inks: Inks::new(&look),
            icons: Icons::new(place, &look),
            pen: Pen::new(place, look)?,
            place: place.clone(),
            windows: HashMap::new(),
            edges: HashMap::new(),
            buttons: HashMap::new(),
            held: None,
        })
    }

    /// How many pictures of titles and buttons were painted so far. It stays the same while windows only move.
    pub fn painted(&self) -> u64 {
        self.pen.painted
    }

    fn button_at(&self, dress: &Dress, spot: Spot) -> Option<Button> {
        let title = title_area(dress.stack.size.width);
        let at = wm::Point::floor(spot.at.x, spot.at.y).minus(title.origin());
        (spot.part == Part::Tab)
            .then(|| buttons(dress).at(title.width, at))
            .flatten()
    }

    fn on_icon(&self, dress: &Dress, spot: Spot) -> bool {
        let title = title_area(dress.stack.size.width);
        let at = wm::Point::floor(spot.at.x, spot.at.y).minus(title.origin());
        spot.part == Part::Tab && !dress.dialog && icon_area().contains(at)
    }

    fn paint_title(&mut self, dress: &Dress, scale: f32) -> Option<MemoryRenderBuffer> {
        let front = dress
            .stack
            .tabs
            .iter()
            .position(|tab| tab.window == dress.stack.front)?;
        let app = dress.apps.get(front).map_or("", String::as_str);
        let title = Title {
            text: dress.stack.tabs[front].title.clone(),
            icon: (!dress.dialog).then(|| self.icons.of(app, dress.icon.as_deref(), scale)),
            front: dress.stack.active,
            preview: dress.style == PREVIEW,
            width: dress.stack.size.width,
            buttons: buttons(dress).width(),
        };
        let known = &mut self.windows.get_mut(&dress.stack.id)?.titles;
        let at = known.iter().position(|painted| painted.scale == scale);
        if let Some(at) = at
            && known[at].title == title
        {
            return Some(known[at].picture.clone());
        }
        // Between two pixels, a window can be one pixel wider than elsewhere.
        let width = px(title.width as f32, scale) + 1;
        let size = doma_toolkit::Size::new(width, insets(true, scale).top);
        let ops = title.draw(width, &self.inks, scale, &mut self.pen);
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
            .filter(|(window, _, over)| *window == dress.stack.front && *over)
            .map(|(_, button, _)| button);
        let how = (buttons.dialog, buttons.maximized, buttons.fixed, pressed);
        let (inks, pen) = (&self.inks, &mut self.pen);
        let picture = self
            .buttons
            .entry((how, scale.to_bits()))
            .or_insert_with(|| {
                let (size, ops) = buttons.draw(pressed, inks, scale);
                pen.paint(size, ops)
            })
            .clone();
        let title = insets(true, scale).top;
        let height = px(TITLE as f32, scale);
        let width = (buttons.width() as f32 * scale).round() as i32;
        let end = Point::new(dress.stack.size.width, 0);
        Paint::Edge {
            from: end,
            to: end,
            beyond: Insets::new(width, title, 0, height - title),
            picture,
            skip: Point::default(),
        }
    }

    fn frame(&self, maximized: bool, resizable: bool) -> Frame {
        let can = resizable && !maximized;
        Frame {
            border: insets(maximized, 1.0),
            corner: if can { CORNER } else { 0 },
            ..Frame::default()
        }
    }
}

impl Decor for Frames {
    fn usual(&self) -> (Frame, Rect) {
        (self.frame(false, true), title_area(SMALLEST.width))
    }

    fn layout(&mut self, dress: &Dress) -> Frame {
        let mut frame = self.frame(dress.stack.zoomed, dress.stack.resizable);
        let size = dress.stack.size;
        frame.tabs = vec![(dress.stack.front, title_area(size.width))];
        frame.smallest = SMALLEST.min(size);
        self.windows.entry(dress.stack.id).or_insert_with(|| Kept {
            ground: Fill::new(Rectangle::default(), [0.0; 4]),
            titles: Vec::new(),
        });
        frame
    }

    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let scale = scale as f32;
        let size = dress.stack.size;
        let Some(title) = self.paint_title(dress, scale) else {
            return Vec::new();
        };
        let mut paints = vec![self.paint_buttons(dress, scale)];
        paints.push(Paint::Edge {
            from: Point::default(),
            to: Point::new(size.width, 0),
            beyond: Insets::new(0, insets(true, scale).top, 0, 0),
            picture: title,
            skip: Point::default(),
        });
        if let Some(kept) = self.windows.get_mut(&dress.stack.id) {
            let area = Rectangle::from_size((size.width, size.height).into());
            kept.ground.set(area, color(self.inks.face));
            paints.push(Paint::Fill(kept.ground.clone()));
        }
        if !dress.stack.zoomed {
            let inks = &self.inks;
            self.edges
                .entry(scale.to_bits())
                .or_insert_with(|| Edges::new(inks, scale))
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
                if spot.part == Part::Tab
                    && button == LEFT
                    && count == 2
                    && dress.stack.resizable
                    && !dress.dialog
                {
                    answer.acts = vec![Act::Activate(window), Act::Zoom(window)];
                }
            }
            Pointer::Release { button: LEFT } => {
                if let Some((window, button, true)) = self.held.take()
                    && at == Some(button)
                {
                    answer.acts.push(match button {
                        Button::Close => Act::Close(window),
                        Button::Maximize => Act::Zoom(window),
                        Button::Minimize => Act::Minimize(window),
                    });
                }
            }
            Pointer::Release { button: RIGHT } if spot.part == Part::Tab => {
                answer.acts.push(Act::Menu(window));
            }
            Pointer::Release { .. } => {}
        }
        answer.repaint |= before != self.held;
        answer
    }

    fn controls(&self, dress: &Dress) -> Vec<Node> {
        let window = dress.stack.front;
        let Some(at) = dress.stack.tabs.iter().position(|tab| tab.window == window) else {
            return Vec::new();
        };
        let named = |what: &str| match dress.apps.get(at).filter(|app| !app.is_empty()) {
            Some(app) => format!("window.{app}.{what}"),
            None => format!("window.{what}"),
        };
        let bounds = |area: Rect| doma_screens::protocol::Rect {
            x: f64::from(area.x),
            y: f64::from(area.y),
            width: f64::from(area.width),
            height: f64::from(area.height),
        };
        let click = || vec!["click".to_owned()];
        let area = title_area(dress.stack.size.width);
        let mut controls = vec![Node {
            id: named("title"),
            role: "title".into(),
            name: dress.stack.tabs[at].title.to_string(),
            value: Some(dress.label.clone()).filter(|label| !label.is_empty()),
            bounds: bounds(area),
            selected: dress.stack.active,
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
            let icon = icon_area().moved(area.origin());
            button("icon", "Window menu", icon, false);
        }
        let row = buttons(dress);
        for (which, _) in row.all() {
            let (id, name) = match which {
                Button::Minimize => ("minimize", "Minimize"),
                Button::Maximize if row.maximized => ("maximize", "Restore"),
                Button::Maximize => ("maximize", "Maximize"),
                Button::Close => ("close", "Close"),
            };
            if let Some(at) = row.area(*which, area.width) {
                button(id, name, at.moved(area.origin()), row.is_off(*which));
            }
        }
        if dress.stack.resizable && !dress.stack.zoomed {
            let size = dress.stack.size;
            controls.push(Node {
                id: named("resize"),
                role: "splitter".into(),
                name: "Resize".into(),
                bounds: bounds(Rect::new(size.width, size.height, FRAME, FRAME)),
                ..Node::default()
            });
        }
        controls
    }

    fn forget(&mut self, stack: StackId) {
        self.windows.remove(&stack);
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
                self.inks = Inks::new(&look);
                self.icons = Icons::new(&self.place, &look);
                self.pen = pen;
                self.pen.painted = painted;
                self.windows
                    .values_mut()
                    .for_each(|kept| kept.titles.clear());
                self.edges.clear();
                self.buttons.clear();
            }
            Err(problem) => tracing::warn!("Frames stay as they are. {problem}"),
        }
    }
}

fn color(color: Color) -> [f32; 4] {
    [color.r, color.g, color.b, color.a].map(|part| f32::from(part) / 255.0)
}
